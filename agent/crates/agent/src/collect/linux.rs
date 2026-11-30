use std::{
    collections::BTreeMap,
    ffi::{CString, OsString},
    fs::{self, File},
    io::{self, BufRead, BufReader},
    mem::MaybeUninit,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

use sysinfo::System;

use super::{disk_totals, model_virtualization, nic_totals, Bytes, Partition};

pub(super) fn network(allowlist: &BTreeMap<String, bool>) -> Option<Bytes> {
    let data = fs::read_to_string("/proc/net/dev").ok()?;
    let interfaces = data.lines().skip(2).filter_map(|line| {
        let (name, counters) = line.rsplit_once(':')?;
        let name = name.trim();
        let mut counters = counters.split_ascii_whitespace();
        let down = counters.next()?.parse().ok()?;
        let up = counters.nth(7)?.parse().ok()?;
        // ARPHRD_LOOPBACK = 772，由内核按接口类型提供。
        let loopback = allowlist.is_empty()
            && fs::read_to_string(Path::new("/sys/class/net").join(name).join("type"))
                .is_ok_and(|kind| kind.trim() == "772");
        Some((name, loopback, Bytes { up, down }))
    });
    Some(nic_totals(interfaces, allowlist))
}

fn mount_field(field: &[u8]) -> OsString {
    let mut decoded = Vec::new();
    let mut rest = field;
    while let Some((&byte, tail)) = rest.split_first() {
        match rest {
            [b'\\', a @ b'0'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7', tail @ ..] => {
                decoded.push((a - b'0') * 64 + (b - b'0') * 8 + (c - b'0'));
                rest = tail;
            }
            _ => {
                decoded.push(byte);
                rest = tail;
            }
        }
    }
    OsString::from_vec(decoded)
}

fn partition(line: &[u8]) -> Option<Partition> {
    let mut fields = line.split(|byte| *byte == b' ');
    let device = fields.nth(2)?;
    let mount = fields.nth(1)?;
    fields.find(|field| *field == b"-")?;
    let kind = fields.next()?;
    // Btrfs 子卷可有不同的设备号，但仍共享同一设备。
    let device = if kind == b"btrfs" {
        fields.next()?
    } else {
        device
    };
    Some(Partition {
        device: mount_field(device),
        mount: PathBuf::from(mount_field(mount)),
        fs: mount_field(kind),
    })
}

fn disk_space(mount: &Path) -> Option<(u64, u64)> {
    let mount = CString::new(mount.as_os_str().as_bytes()).ok()?;
    let mut info = MaybeUninit::<libc::statvfs>::uninit();
    // 文件系统查询成功时才读取结构体。
    let info = unsafe {
        if libc::statvfs(mount.as_ptr(), info.as_mut_ptr()) != 0 {
            return None;
        }
        info.assume_init()
    };
    Some((
        info.f_blocks * info.f_frsize,
        (info.f_blocks - info.f_bfree) * info.f_frsize,
    ))
}

pub(super) fn disks(allowlist: &[String]) -> (u64, u64) {
    let mounts = fs::read("/proc/self/mountinfo").unwrap_or_default();
    disk_totals(
        mounts.split(|byte| *byte == b'\n').filter_map(partition),
        allowlist,
        disk_space,
        Some(Path::new("/")),
    )
}

pub(super) fn swap(system: &System) -> (u64, u64) {
    (
        system.total_swap(),
        system.total_swap() - system.free_swap(),
    )
}

pub(super) fn boot_time() -> Option<u64> {
    fs::read_to_string("/proc/stat")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("btime "))
                .and_then(|time| time.trim().parse::<u64>().ok())
        })
        .filter(|&seconds| seconds > 0)
        .map(|seconds| seconds * 1000)
}

pub(super) fn load() -> Option<[f64; 3]> {
    let text = fs::read_to_string("/proc/loadavg").ok()?;
    let mut values = text.split_ascii_whitespace();
    Some([
        values.next()?.parse().ok()?,
        values.next()?.parse().ok()?,
        values.next()?.parse().ok()?,
    ])
}

fn socket_count(table: &str) -> io::Result<u64> {
    let mut lines = BufReader::new(File::open(table)?).lines();
    lines
        .next()
        .transpose()?
        .ok_or(io::ErrorKind::UnexpectedEof)?;
    lines.try_fold(0, |count, line| line.map(|_| count + 1))
}

pub(super) fn connections() -> (Option<u64>, Option<u64>) {
    fn count(v4: &str, v6: &str) -> Option<u64> {
        let v4 = socket_count(v4).ok()?;
        match socket_count(v6) {
            Ok(v6) => Some(v4 + v6),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Some(v4),
            Err(_) => None,
        }
    }
    (
        count("/proc/net/tcp", "/proc/net/tcp6"),
        count("/proc/net/udp", "/proc/net/udp6"),
    )
}

pub(super) fn process_count() -> Option<u64> {
    let entries = fs::read_dir("/proc").ok()?;
    entries
        .map(|entry| {
            entry.map(|entry| entry.file_name().as_bytes().iter().all(u8::is_ascii_digit) as u64)
        })
        .sum::<io::Result<u64>>()
        .ok()
}

pub(super) fn supports_terminal() -> bool {
    true
}

pub(super) fn virtualization() -> Option<String> {
    if let Ok(kind) = fs::read_to_string("/sys/hypervisor/type") {
        let kind = kind.trim();
        if !kind.is_empty() {
            return Some(if kind == "xen" { "Xen" } else { kind }.into());
        }
    }
    let vendor = fs::read_to_string("/sys/class/dmi/id/sys_vendor").ok();
    let product = fs::read_to_string("/sys/class/dmi/id/product_name").ok();
    if let Some(name) = model_virtualization(
        vendor.as_deref().unwrap_or("").trim(),
        product.as_deref().unwrap_or("").trim(),
    ) {
        return Some(name.into());
    }
    #[cfg(target_arch = "x86_64")]
    return super::cpu_virtualization();
    #[cfg(target_arch = "aarch64")]
    {
        if let Ok(compatible) = fs::read("/proc/device-tree/hypervisor/compatible") {
            if let Some(name) = compatible.split(|byte| *byte == 0).find_map(|id| match id {
                b"linux,kvm" => Some("KVM"),
                id if id.starts_with(b"xen,") => Some("Xen"),
                _ => None,
            }) {
                return Some(name.into());
            }
            return None;
        }
        vendor.zip(product).map(|_| String::new())
    }
}
