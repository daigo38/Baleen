use super::scan::{file_identity, handle_valid, wide_path, wide_to_string};
use crate::{CpuTicks, MemorySnapshot, ProcessInfo, ProcessRaw, VolumeInfo};
use std::ffi::c_void;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetVolumeInformationW,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, GetSystemTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
};
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

const PAGE_SIZE: u64 = 4096;

fn filetime_ticks(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

pub fn memory_snapshot() -> MemorySnapshot {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        dwMemoryLoad: 0,
        ullTotalPhys: 0,
        ullAvailPhys: 0,
        ullTotalPageFile: 0,
        ullAvailPageFile: 0,
        ullTotalVirtual: 0,
        ullAvailVirtual: 0,
        ullAvailExtendedVirtual: 0,
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    if ok == 0 {
        return MemorySnapshot::default();
    }
    let physical = status.ullTotalPhys;
    let used = physical.saturating_sub(status.ullAvailPhys);
    let swap = status
        .ullTotalPageFile
        .saturating_sub(status.ullAvailPageFile);
    let pressure = if status.dwMemoryLoad >= 92 {
        4
    } else if status.dwMemoryLoad >= 80 {
        2
    } else {
        1
    };
    MemorySnapshot {
        physical,
        used,
        wired: 0,
        compressed: 0,
        swap,
        swap_out: 0,
        page_size: PAGE_SIZE,
        pressure,
    }
}

pub fn cpu_ticks() -> Vec<CpuTicks> {
    let mut idle = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut kernel = idle;
    let mut user = idle;
    let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
    if ok == 0 {
        return Vec::new();
    }
    let idle_ticks = filetime_ticks(idle);
    let kernel_ticks = filetime_ticks(kernel);
    let user_ticks = filetime_ticks(user);
    // Kernel time includes idle time.
    let busy = kernel_ticks
        .saturating_sub(idle_ticks)
        .saturating_add(user_ticks);
    vec![CpuTicks {
        busy: busy as u32,
        idle: idle_ticks as u32,
    }]
}

fn process_handle(pid: i32) -> Option<HANDLE> {
    if pid <= 0 {
        return None;
    }
    let handle = unsafe {
        OpenProcess(
            PROCESS_QUERY_INFORMATION
                | PROCESS_QUERY_LIMITED_INFORMATION
                | PROCESS_VM_READ,
            0,
            pid as u32,
        )
    };
    if handle_valid(handle) {
        Some(handle)
    } else {
        None
    }
}

fn process_path_from_handle(handle: HANDLE) -> Option<String> {
    let mut buf = vec![0u16; 32768];
    let mut size = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            buf.as_mut_ptr(),
            &mut size,
        )
    };
    if ok == 0 || size == 0 {
        return None;
    }
    Some(wide_to_string(&buf[..size as usize]).replace('\\', "/"))
}

pub fn process_path(pid: i32) -> Option<String> {
    let handle = process_handle(pid)?;
    let result = process_path_from_handle(handle);
    unsafe { CloseHandle(handle) };
    result
}

fn parent_pid(pid: i32) -> i32 {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if !handle_valid(snap) {
            return 0;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut result = 0i32;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                if entry.th32ProcessID as i32 == pid {
                    result = entry.th32ParentProcessID as i32;
                    break;
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        result
    }
}

fn process_info_with_parent(pid: i32, ppid: i32) -> Option<ProcessRaw> {
    let handle = process_handle(pid)?;
    let mut creation = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut exit = creation;
    let mut kernel = creation;
    let mut user = creation;
    let times_ok = unsafe {
        GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)
    };
    let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mem_ok = unsafe {
        GetProcessMemoryInfo(handle, &mut counters, counters.cb)
    };
    unsafe { CloseHandle(handle) };
    if times_ok == 0 || mem_ok == 0 {
        return None;
    }
    let start = super::scan::filtime_to_micros(creation);
    let total_time = filetime_ticks(kernel).saturating_add(filetime_ticks(user));
    Some(ProcessRaw {
        pid,
        ppid,
        uid: 0,
        start,
        memory: counters.WorkingSetSize as u64,
        time: total_time,
    })
}

pub fn process_info(pid: i32) -> Option<ProcessRaw> {
    if pid <= 0 {
        return None;
    }
    let ppid = parent_pid(pid);
    process_info_with_parent(pid, ppid)
}

/// Wall clock in 100ns FILETIME units, matching `ProcessRaw::time` on Windows.
pub fn process_clock() -> u64 {
    let mut ft = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    unsafe { GetSystemTimeAsFileTime(&mut ft) };
    filetime_ticks(ft)
}

/// List processes without resolving executable paths. Returns `(entries, skipped)`,
/// or skipped = -1 if listing failed. Callers can cache paths by `(pid, start)`.
pub fn processes_raw() -> (Vec<ProcessRaw>, i32) {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if !handle_valid(snap) {
            return (Vec::new(), -1);
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry) == 0 {
            CloseHandle(snap);
            return (Vec::new(), -1);
        }
        let mut out = Vec::new();
        let mut skipped = 0i32;
        loop {
            let pid = entry.th32ProcessID as i32;
            let ppid = entry.th32ParentProcessID as i32;
            if pid > 0 {
                match process_info_with_parent(pid, ppid) {
                    Some(raw) => out.push(raw),
                    None => skipped += 1,
                }
            }
            if Process32NextW(snap, &mut entry) == 0 {
                break;
            }
        }
        CloseHandle(snap);
        (out, skipped)
    }
}

/// List processes. Returns `(entries, skipped)`, or skipped = -1 if listing failed.
pub fn processes() -> (Vec<ProcessInfo>, i32) {
    let (raws, mut skipped) = processes_raw();
    if skipped < 0 {
        return (Vec::new(), -1);
    }
    let mut out = Vec::with_capacity(raws.len());
    for raw in raws {
        match process_path(raw.pid) {
            Some(path) => out.push(ProcessInfo { raw, path }),
            None => skipped += 1,
        }
    }
    (out, skipped)
}

pub fn process_cwd(_pid: i32) -> Option<String> {
    None
}

pub fn process_open_paths() -> Option<Vec<String>> {
    Some(Vec::new())
}

pub fn volume_info(path: &str) -> Option<VolumeInfo> {
    let wide = wide_path(path);
    let mut free_available = 0u64;
    let mut total = 0u64;
    let mut free_total = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_available,
            &mut total,
            &mut free_total,
        )
    };
    if ok == 0 {
        return None;
    }
    let normalized = path.replace('\\', "/");
    let root = if normalized.len() >= 2 && normalized.as_bytes()[1] == b':' {
        format!("{}/", &normalized[..2])
    } else if normalized.starts_with('/') {
        normalized.clone()
    } else {
        format!("{normalized}/")
    };
    let root_wide = wide_path(&root);
    let mut name_buf = vec![0u16; 261];
    let mut serial = 0u32;
    let mut max_component = 0u32;
    let mut fs_flags = 0u32;
    let mut fs_name = vec![0u16; 261];
    let _ = unsafe {
        GetVolumeInformationW(
            root_wide.as_ptr(),
            name_buf.as_mut_ptr(),
            name_buf.len() as u32,
            &mut serial,
            &mut max_component,
            &mut fs_flags,
            fs_name.as_mut_ptr(),
            fs_name.len() as u32,
        )
    };
    let mut name = wide_to_string(&name_buf);
    if name.is_empty() {
        name = root.trim_end_matches('/').to_string();
    }
    let device = file_identity(path)
        .map(|i| i.dev as i64)
        .or_else(|| file_identity(&root).map(|i| i.dev as i64))
        .unwrap_or(serial as i64);
    Some(VolumeInfo {
        name,
        root,
        total,
        free: free_available,
        device,
    })
}

#[allow(dead_code)]
fn _keep_types(_: *const c_void) {}
