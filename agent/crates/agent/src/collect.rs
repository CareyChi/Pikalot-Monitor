use std::{
    collections::{BTreeMap, HashSet},
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

use pikalot_protocol::{HostInfo, Metrics};
use sysinfo::{Components, CpuRefreshKind, MemoryRefreshKind, System};
use tokio::time::Instant;

use crate::AgentError;
use pikalot_protocol::NodeConfig;

#[cfg(target_os = "linux")]
#[path = "collect/linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "collect/windows.rs"]
mod platform;

const EXCLUDED_NICS: &[&str] = &[
    "lo",
    "tun",
    "docker",
    "veth",
    "br-",
    "vmbr",
    "vnet",
    "kube",
    "Meta",
    "tailscale",
    "fw",
    "tap",
];
const FILE_SYSTEMS: &[&str] = &[
    "apfs",
    "ext4",
    "ext3",
    "ext2",
    "f2fs",
    "reiserfs",
    "jfs",
    "bcachefs",
    "btrfs",
    "fuseblk",
    "zfs",
    "simfs",
    "ntfs",
    "fat32",
    "exfat",
    "xfs",
    "fuse.rclone",
];
static BOOT_TIME: OnceLock<u64> = OnceLock::new();

pub(crate) struct Options {
    disks: Vec<String>,
    nics: BTreeMap<String, bool>,
    temperature: bool,
    skip_connection_count: bool,
    skip_process_count: bool,
}

impl From<&NodeConfig> for Options {
    fn from(config: &NodeConfig) -> Self {
        Self {
            disks: config.disk_allowlist.clone(),
            nics: config
                .nic_allowlist
                .iter()
                .map(|(name, enabled)| (name.clone(), *enabled))
                .collect(),
            temperature: config.temperature,
            skip_connection_count: config.skip_connection_count,
            skip_process_count: config.skip_process_count,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Bytes {
    up: u64,
    down: u64,
}

fn nic_selected(name: &str, loopback: bool, allowlist: &BTreeMap<String, bool>) -> bool {
    if allowlist.is_empty() {
        !loopback && !EXCLUDED_NICS.iter().any(|excluded| name.contains(excluded))
    } else {
        allowlist.get(name) == Some(&true)
    }
}

fn nic_totals(
    interfaces: impl IntoIterator<Item = (impl AsRef<str>, bool, Bytes)>,
    allowlist: &BTreeMap<String, bool>,
) -> Bytes {
    let mut total = Bytes::default();
    for (name, loopback, bytes) in interfaces {
        if nic_selected(name.as_ref(), loopback, allowlist) {
            total.up += bytes.up;
            total.down += bytes.down;
        }
    }
    total
}

fn rates(previous: Bytes, current: Bytes, seconds: f64) -> (f64, f64) {
    // 网卡撤下或计数器重置时，下降的一侧没有可计算的正增量。
    (
        current.up.saturating_sub(previous.up) as f64 / seconds,
        current.down.saturating_sub(previous.down) as f64 / seconds,
    )
}

struct Partition {
    device: OsString,
    mount: PathBuf,
    fs: OsString,
}

fn disk_totals(
    partitions: impl IntoIterator<Item = Partition>,
    allowlist: &[String],
    mut space: impl FnMut(&Path) -> Option<(u64, u64)>,
    root: Option<&Path>,
) -> (u64, u64) {
    let mut seen = HashSet::new();
    let mut total = 0;
    let mut used = 0;
    for partition in partitions {
        let selected = if allowlist.is_empty() {
            !partition
                .mount
                .as_os_str()
                .to_string_lossy()
                .contains("/var/lib/kubelet")
                && FILE_SYSTEMS
                    .iter()
                    .any(|fs| partition.fs.eq_ignore_ascii_case(OsStr::new(fs)))
                && seen.insert(partition.device)
        } else {
            allowlist
                .iter()
                .any(|mount| partition.mount.as_os_str() == OsStr::new(mount))
        };
        if selected {
            if let Some((capacity, consumed)) = space(&partition.mount) {
                total += capacity;
                used += consumed;
            }
        }
    }
    if total == 0 && allowlist.is_empty() {
        if let Some(root_space) = root.and_then(space) {
            return root_space;
        }
    }
    (total, used)
}

#[derive(Default)]
struct OptionalMetrics {
    load: Option<[f64; 3]>,
    connections: (Option<u64>, Option<u64>),
    process_count: Option<u64>,
    temperature: Option<f64>,
}

impl OptionalMetrics {
    fn into_message(self) -> Metrics {
        let [load1, load5, load15] = self.load.map_or([None; 3], |load| load.map(Some));
        Metrics {
            load1,
            load5,
            load15,
            tcp_count: self.connections.0,
            udp_count: self.connections.1,
            process_count: self.process_count,
            temperature: self.temperature,
            ..Default::default()
        }
    }
}

pub(crate) struct Collector {
    options: Options,
    system: System,
    baseline: Option<(Instant, Bytes)>,
    boot_time: u64,
}

impl Collector {
    pub(crate) fn new(options: Options) -> Result<Self, AgentError> {
        let boot_time = match BOOT_TIME.get() {
            Some(&time) => time,
            None => {
                let time = platform::boot_time().ok_or("取不到系统启动时间")?;
                *BOOT_TIME.get_or_init(|| time)
            }
        };
        let mut system = System::new();
        system.refresh_cpu_usage();
        let baseline = platform::network(&options.nics).map(|bytes| (Instant::now(), bytes));
        Ok(Self {
            options,
            system,
            baseline,
            boot_time,
        })
    }

    pub(crate) fn update_options(&mut self, options: Options) -> bool {
        if self.options.nics != options.nics {
            // 白名单变化后重新采集基线，避免把设备集合变化计为流量。
            self.baseline = platform::network(&options.nics).map(|bytes| (Instant::now(), bytes));
        }
        let disks_changed = self.options.disks != options.disks;
        self.options = options;
        disks_changed
    }

    pub(crate) fn host_info(&mut self) -> HostInfo {
        let mut cpu_info = System::new();
        cpu_info.refresh_cpu_list(CpuRefreshKind::nothing());
        self.refresh_memory();
        let (disk_total, _) = platform::disks(&self.options.disks);
        let (swap_total, _) = platform::swap(&self.system);
        HostInfo {
            platform: System::name().unwrap_or_default(),
            platform_version: System::os_version().unwrap_or_default(),
            cpu_model: cpu_info
                .cpus()
                .first()
                .map(|cpu| cpu.brand().to_owned())
                .unwrap_or_default(),
            cpu_cores: cpu_info.cpus().len() as u32,
            mem_total: self.system.total_memory(),
            swap_total,
            disk_total,
            virtualization: platform::virtualization(),
            boot_time: self.boot_time,
            supports_terminal: crate::terminal::supports_terminal(),
            supports_large_packet: cfg!(target_os = "linux"),
        }
    }

    pub(crate) fn metrics(&mut self, temperature: Option<f64>) -> Option<Metrics> {
        let Some(bytes) = platform::network(&self.options.nics) else {
            tracing::debug!("取不到网卡计数，本次指标跳过");
            return None;
        };
        self.system.refresh_cpu_usage();
        let sampled_at = Instant::now();
        let (previous_at, previous) = self.baseline.replace((sampled_at, bytes))?;
        let (net_up_speed, net_down_speed) =
            rates(previous, bytes, (sampled_at - previous_at).as_secs_f64());
        self.refresh_memory();
        let (_, swap_used) = platform::swap(&self.system);
        let (_, disk_used) = platform::disks(&self.options.disks);
        let optional = OptionalMetrics {
            load: platform::load(),
            connections: if self.options.skip_connection_count {
                (None, None)
            } else {
                platform::connections()
            },
            process_count: (!self.options.skip_process_count)
                .then(platform::process_count)
                .flatten(),
            temperature: self.options.temperature.then_some(temperature).flatten(),
        };
        Some(Metrics {
            cpu: f64::from(self.system.global_cpu_usage()),
            mem_used: self.system.total_memory() - self.system.available_memory(),
            swap_used,
            disk_used,
            net_up_speed,
            net_down_speed,
            net_up_total: bytes.up,
            net_down_total: bytes.down,
            uptime: (now_millis().saturating_sub(self.boot_time)) / 1000,
            boot_time: self.boot_time,
            ..optional.into_message()
        })
    }

    fn refresh_memory(&mut self) {
        let refresh = MemoryRefreshKind::nothing().with_ram();
        #[cfg(target_os = "linux")]
        let refresh = refresh.with_swap();
        self.system.refresh_memory_specifics(refresh);
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(crate) fn temperature() -> Option<f64> {
    Components::new_with_refreshed_list()
        .iter()
        .filter(|component| !matches!(component.label(), "PMU tcal" | "noname"))
        .filter_map(|component| {
            component
                .temperature()
                .filter(|value| value.is_finite() && *value > 0.0)
        })
        .max_by(f32::total_cmp)
        .map(f64::from)
}

fn model_virtualization(vendor: &str, product: &str) -> Option<&'static str> {
    let vendor = vendor.to_ascii_lowercase();
    let product = product.to_ascii_lowercase();
    if vendor.contains("vmware") || product.contains("vmware") {
        Some("VMware")
    } else if product.contains("virtualbox") || vendor == "innotek gmbh" {
        Some("VirtualBox")
    } else if vendor.contains("qemu") || product.contains("qemu") || product.contains("kvm") {
        Some("KVM")
    } else if vendor.contains("xen") || product.contains("hvm domu") {
        Some("Xen")
    } else if vendor == "microsoft corporation" && product == "virtual machine" {
        Some("Hyper-V")
    } else if vendor.contains("parallels") || product.contains("parallels") {
        Some("Parallels")
    } else if product.starts_with("google compute engine") {
        Some("KVM")
    } else {
        None
    }
}

#[cfg(target_arch = "x86_64")]
fn cpu_virtualization() -> Option<String> {
    use std::arch::x86_64::__cpuid;
    if __cpuid(1).ecx & (1 << 31) == 0 {
        return Some(String::new());
    }
    let leaf = __cpuid(0x4000_0000);
    let mut id = [0; 12];
    for (chunk, register) in id
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip([leaf.ebx, leaf.ecx, leaf.edx])
    {
        *chunk = register.to_le_bytes();
    }
    let name = match &id {
        b"KVMKVMKVM\0\0\0" | b"TCGTCGTCGTCG" => "KVM",
        b"VMwareVMware" => "VMware",
        b"XenVMMXenVMM" => "Xen",
        b"VBoxVBoxVBox" => "VirtualBox",
        b"prl hyperv  " => "Parallels",
        b"bhyve bhyve " => "bhyve",
        // 微软的标识也会出现在启用 Hyper-V 或 VBS 的物理宿主机。
        b"Microsoft Hv" if __cpuid(0x4000_0003).ebx & 1 != 0 => "",
        b"Microsoft Hv" => "Hyper-V",
        _ => return None,
    };
    Some(name.into())
}

#[cfg(test)]
mod tests;
