use std::{
    collections::BTreeMap,
    ffi::{c_void, OsString},
    mem::{size_of, size_of_val},
    os::windows::ffi::{OsStrExt, OsStringExt},
    ptr::{addr_of, null_mut},
    slice,
};

use sysinfo::{DiskRefreshKind, Disks, System};
use windows_sys::{
    core::{s, w, BOOL, PCWSTR},
    Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemTimeOfDayInformation},
    Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS},
        NetworkManagement::IpHelper::{
            FreeMibTable, GetExtendedTcpTable, GetExtendedUdpTable, GetIfTable2,
            IF_TYPE_SOFTWARE_LOOPBACK, MIB_IF_ROW2, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_BASIC,
        },
        Networking::WinSock::{AF_INET, AF_INET6},
        Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumeNameForVolumeMountPointW},
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            ProcessStatus::{
                K32EnumPageFilesW, K32GetPerformanceInfo, ENUM_PAGE_FILE_INFORMATION,
                PERFORMANCE_INFORMATION,
            },
            Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ},
            SystemInformation::{GetSystemInfo, SYSTEM_INFO},
        },
    },
};

use super::{cpu_virtualization, disk_totals, model_virtualization, nic_totals, Bytes, Partition};

pub(super) fn network(allowlist: &BTreeMap<String, bool>) -> Option<Bytes> {
    let mut table = null_mut();
    // 成功时接口表由 IP Helper 分配，末尾的可变长数组有 NumEntries 行。
    unsafe {
        if GetIfTable2(&mut table) != ERROR_SUCCESS {
            return None;
        }
        let rows = slice::from_raw_parts(
            addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
            (*table).NumEntries as usize,
        );
        let interfaces = rows.iter().map(|row| {
            let name = String::from_utf16_lossy(wide_value(&row.Alias));
            let counters = Bytes {
                up: row.OutOctets,
                down: row.InOctets,
            };
            (name, row.Type == IF_TYPE_SOFTWARE_LOOPBACK, counters)
        });
        let total = nic_totals(interfaces, allowlist);
        FreeMibTable(table.cast());
        Some(total)
    }
}

pub(super) fn disks(allowlist: &[String]) -> (u64, u64) {
    let disks = Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing());
    let partitions = disks.iter().filter_map(|disk| {
        let mount = disk.mount_point();
        let path: Vec<u16> = mount.as_os_str().encode_wide().chain([0]).collect();
        let device = if allowlist.is_empty() {
            let mut volume = [0; 50];
            // GUID 用于识别同一卷的多个挂载点，卷标可能相同。
            let result = unsafe {
                GetVolumeNameForVolumeMountPointW(
                    path.as_ptr(),
                    volume.as_mut_ptr(),
                    volume.len() as u32,
                )
            };
            (result != 0).then(|| OsString::from_wide(wide_value(&volume)))?
        } else {
            OsString::new()
        };
        Some(Partition {
            device,
            mount: mount.into(),
            fs: disk.file_system().to_owned(),
        })
    });
    disk_totals(
        partitions,
        allowlist,
        |mount| {
            let path: Vec<u16> = mount.as_os_str().encode_wide().chain([0]).collect();
            let (mut total, mut free) = (0, 0);
            // 第三个输出是整卷空闲字节数，不受调用者配额限制。
            let ok =
                unsafe { GetDiskFreeSpaceExW(path.as_ptr(), null_mut(), &mut total, &mut free) };
            (ok != 0).then(|| (total, total.saturating_sub(free)))
        },
        None,
    )
}

pub(super) fn swap(_system: &System) -> (u64, u64) {
    unsafe extern "system" fn add_pages(
        context: *mut c_void,
        info: *mut ENUM_PAGE_FILE_INFORMATION,
        _path: PCWSTR,
    ) -> BOOL {
        // EnumPageFilesW 在本次调用期间同步提供页面计数。
        let totals = unsafe { &mut *context.cast::<(u64, u64)>() };
        let info = unsafe { &*info };
        totals.0 += info.TotalSize as u64;
        totals.1 += info.TotalInUse as u64;
        1
    }
    let mut pages = (0u64, 0u64);
    let mut info = SYSTEM_INFO::default();
    // API 输出页数，按系统页大小转换为字节。
    unsafe {
        if K32EnumPageFilesW(Some(add_pages), (&mut pages as *mut (u64, u64)).cast()) == 0 {
            return (0, 0);
        }
        GetSystemInfo(&mut info);
    }
    let size = u64::from(info.dwPageSize);
    (pages.0 * size, pages.1 * size)
}

pub(super) fn boot_time() -> Option<u64> {
    const WINDOWS_TO_UNIX_100NS: u64 = 116_444_736_000_000_000;
    let mut info = [0u64; 6];
    // SystemTimeOfDayInformation 的首个 LARGE_INTEGER 是系统启动时的 UTC 时间。
    let status = unsafe {
        NtQuerySystemInformation(
            SystemTimeOfDayInformation,
            info.as_mut_ptr().cast(),
            size_of_val(&info) as u32,
            null_mut(),
        )
    };
    if status < 0 {
        return None;
    }
    Some(info[0].checked_sub(WINDOWS_TO_UNIX_100NS)? / 10_000)
}

pub(super) fn load() -> Option<[f64; 3]> {
    None
}

pub(super) fn connections() -> (Option<u64>, Option<u64>) {
    fn table_count(get: impl Fn(*mut c_void, *mut u32, u32) -> u32, family: u32) -> Option<u64> {
        let mut size = 0;
        if get(null_mut(), &mut size, family) != ERROR_INSUFFICIENT_BUFFER {
            return None;
        }
        // 表以 DWORD 条目数开头，使用 DWORD 对齐的缓冲区。
        let mut table = vec![0u32; (size as usize).div_ceil(size_of::<u32>())];
        let status = get(table.as_mut_ptr().cast(), &mut size, family);
        (status == ERROR_SUCCESS).then(|| u64::from(table[0]))
    }

    fn both(get: impl Fn(*mut c_void, *mut u32, u32) -> u32) -> Option<u64> {
        Some(table_count(&get, AF_INET.into())? + table_count(&get, AF_INET6.into())?)
    }

    // OWNER_PID_ALL 包含监听项及所有 TCP 状态，UDP_BASIC 包含所有 UDP 端点。
    let tcp = both(|table, size, af| unsafe {
        GetExtendedTcpTable(table, size, 0, af, TCP_TABLE_OWNER_PID_ALL, 0)
    });
    let udp = both(|table, size, af| unsafe {
        GetExtendedUdpTable(table, size, 0, af, UDP_TABLE_BASIC, 0)
    });
    (tcp, udp)
}

pub(super) fn process_count() -> Option<u64> {
    let mut info = PERFORMANCE_INFORMATION::default();
    let ok =
        unsafe { K32GetPerformanceInfo(&mut info, size_of::<PERFORMANCE_INFORMATION>() as u32) };
    (ok != 0).then_some(u64::from(info.ProcessCount))
}

pub(super) fn supports_terminal() -> bool {
    // 动态查询，旧版 Windows 上不会因缺少 ConPTY 导出而无法加载。
    unsafe {
        let kernel = GetModuleHandleW(w!("kernel32.dll"));
        !kernel.is_null() && GetProcAddress(kernel, s!("CreatePseudoConsole")).is_some()
    }
}

fn wide_value(value: &[u16]) -> &[u16] {
    &value[..value
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(value.len())]
}

fn bios_value(key: PCWSTR) -> Option<String> {
    let mut data = [0u16; 256];
    let mut size = size_of_val(&data) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\BIOS"),
            key,
            RRF_RT_REG_SZ,
            null_mut(),
            data.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then(|| String::from_utf16_lossy(wide_value(&data)))
}

pub(super) fn virtualization() -> Option<String> {
    let vendor = bios_value(w!("SystemManufacturer"));
    let product = bios_value(w!("SystemProductName"));
    model_virtualization(
        vendor.as_deref().unwrap_or(""),
        product.as_deref().unwrap_or(""),
    )
    .map(str::to_owned)
    .or_else(cpu_virtualization)
}
