use crate::{CpuTicks, MemorySnapshot, ProcessInfo, ProcessRaw, VolumeInfo};
use std::ffi::{c_char, c_int, c_void, CStr, CString};

const PROC_PIDLISTFDS: c_int = 1;
const PROC_PIDFDVNODEPATHINFO: c_int = 2;
const PROC_PIDTBSDINFO: c_int = 3;
const PROC_PIDVNODEPATHINFO: c_int = 9;
const PROX_FDTYPE_VNODE: u32 = 1;
const RUSAGE_INFO_V0: c_int = 0;
const PROC_PIDPATHINFO_MAXSIZE: usize = 4096;
const HOST_VM_INFO64: c_int = 4;
const PROCESSOR_CPU_LOAD_INFO: c_int = 2;
const CPU_STATE_MAX: usize = 4;
const CPU_STATE_USER: usize = 0;
const CPU_STATE_SYSTEM: usize = 1;
const CPU_STATE_IDLE: usize = 2;
const CPU_STATE_NICE: usize = 3;
const XSW_USAGE_SIZE: usize = 32;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcBsdInfo {
    pbi_flags: u32,
    pbi_status: u32,
    pbi_xstatus: u32,
    pbi_pid: u32,
    pbi_ppid: u32,
    pbi_uid: u32,
    pbi_gid: u32,
    pbi_ruid: u32,
    pbi_rgid: u32,
    pbi_svuid: u32,
    pbi_svgid: u32,
    rfu_1: u32,
    pbi_comm: [c_char; 16],
    pbi_name: [c_char; 32],
    pbi_nfiles: u32,
    pbi_pgid: u32,
    pbi_pjobc: u32,
    e_tdev: u32,
    e_tpgid: u32,
    pbi_nice: i32,
    pbi_start_tvsec: u64,
    pbi_start_tvusec: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RusageInfoV0 {
    ri_uuid: [u8; 16],
    ri_user_time: u64,
    ri_system_time: u64,
    ri_pkg_idle_wkups: u64,
    ri_interrupt_wkups: u64,
    ri_pageins: u64,
    ri_wired_size: u64,
    ri_resident_size: u64,
    ri_phys_footprint: u64,
    ri_proc_start_abstime: u64,
    ri_proc_exit_abstime: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XswUsage {
    xsu_total: u64,
    xsu_avail: u64,
    xsu_used: u64,
    xsu_pagesize: u32,
    xsu_encrypted: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VmStatistics64 {
    free_count: u32,
    active_count: u32,
    inactive_count: u32,
    wire_count: u32,
    zero_fill_count: u64,
    reactivations: u64,
    pageins: u64,
    pageouts: u64,
    faults: u64,
    cow_faults: u64,
    lookups: u64,
    hits: u64,
    purges: u64,
    purgeable_count: u32,
    speculative_count: u32,
    decompressions: u64,
    compressions: u64,
    swapins: u64,
    swapouts: u64,
    compressor_page_count: u32,
    throttled_count: u32,
    external_page_count: u32,
    internal_page_count: u32,
    total_uncompressed_pages_in_compressor: u64,
    swapped_count: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcFdInfo {
    proc_fd: i32,
    proc_fdtype: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VinfoStat {
    vst_dev: u32,
    vst_mode: u16,
    vst_nlink: u16,
    vst_ino: u64,
    vst_uid: u32,
    vst_gid: u32,
    vst_atime: i64,
    vst_atimensec: i64,
    vst_mtime: i64,
    vst_mtimensec: i64,
    vst_ctime: i64,
    vst_ctimensec: i64,
    vst_birthtime: i64,
    vst_birthtimensec: i64,
    vst_size: i64,
    vst_blocks: i64,
    vst_blksize: i32,
    vst_flags: u32,
    vst_gen: u32,
    vst_rdev: u32,
    vst_qspare: [i64; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Fsid {
    val: [i32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VnodeInfo {
    vi_stat: VinfoStat,
    vi_type: i32,
    vi_pad: i32,
    vi_fsid: Fsid,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VnodeInfoPath {
    vip_vi: VnodeInfo,
    vip_path: [c_char; 1024],
}

impl Default for VnodeInfoPath {
    fn default() -> Self {
        Self {
            vip_vi: VnodeInfo::default(),
            vip_path: [0; 1024],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcFileInfo {
    fi_openflags: u32,
    fi_status: u32,
    fi_offset: i64,
    fi_type: i32,
    fi_guardflags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VnodeFdInfoWithPath {
    pfi: ProcFileInfo,
    pvip: VnodeInfoPath,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcVnodePathInfo {
    pvi_cdir: VnodeInfoPath,
    pvi_rdir: VnodeInfoPath,
}

extern "C" {
    fn sysctlbyname(
        name: *const c_char,
        oldp: *mut c_void,
        oldlenp: *mut usize,
        newp: *mut c_void,
        newlen: usize,
    ) -> c_int;
    fn proc_listallpids(buffer: *mut c_void, buffersize: c_int) -> c_int;
    fn proc_pidinfo(
        pid: c_int,
        flavor: c_int,
        arg: u64,
        buffer: *mut c_void,
        buffersize: c_int,
    ) -> c_int;
    fn proc_pid_rusage(pid: c_int, flavor: c_int, buffer: *mut c_void) -> c_int;
    fn proc_pidpath(pid: c_int, buffer: *mut c_void, buffersize: u32) -> c_int;
    fn proc_pidfdinfo(
        pid: c_int,
        fd: c_int,
        flavor: c_int,
        buffer: *mut c_void,
        buffersize: c_int,
    ) -> c_int;
    fn mach_host_self() -> u32;
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut MachTimebaseInfo) -> c_int;
    static mach_task_self_: u32;
    fn mach_port_deallocate(task: u32, name: u32) -> c_int;
    fn vm_deallocate(task: u32, address: usize, size: usize) -> c_int;
    fn host_statistics64(host: u32, flavor: c_int, info: *mut i32, count: *mut u32) -> c_int;
    fn host_processor_info(
        host: u32,
        flavor: c_int,
        out_processor_count: *mut u32,
        out_processor_info: *mut *mut i32,
        out_processor_info_count: *mut u32,
    ) -> c_int;
}

const KERN_SUCCESS: c_int = 0;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MachTimebaseInfo {
    numer: u32,
    denom: u32,
}

pub fn mach_absolute_time_now() -> u64 {
    unsafe { mach_absolute_time() }
}

pub fn mach_timebase_info_now() -> (u32, u32) {
    let mut info = MachTimebaseInfo { numer: 1, denom: 1 };
    let rc = unsafe { mach_timebase_info(&mut info) };
    if rc == 0 && info.denom != 0 {
        (info.numer, info.denom)
    } else {
        (1, 1)
    }
}

pub(crate) fn sysctl_bytes(name: &str, buf: &mut [u8]) -> bool {
    let Ok(cname) = CString::new(name) else {
        return false;
    };
    let mut size = buf.len();
    let rc = unsafe {
        sysctlbyname(
            cname.as_ptr(),
            buf.as_mut_ptr() as *mut c_void,
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    rc == 0 && size <= buf.len()
}

pub(crate) fn sysctl_string(name: &str) -> Option<String> {
    let mut buf = [0u8; 256];
    if !sysctl_bytes(name, &mut buf) {
        return None;
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    if end == 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&buf[..end]).into_owned())
}

pub fn memory_snapshot() -> MemorySnapshot {
    let mut ram = MemorySnapshot::default();
    let mut size = std::mem::size_of::<u64>();
    let cname = b"hw.memsize\0";
    unsafe {
        sysctlbyname(
            cname.as_ptr() as *const c_char,
            &mut ram.physical as *mut u64 as *mut c_void,
            &mut size,
            std::ptr::null_mut(),
            0,
        );
    }
    let mut pressure: i32 = 0;
    let mut psize = std::mem::size_of::<i32>();
    unsafe {
        sysctlbyname(
            b"kern.memorystatus_vm_pressure_level\0".as_ptr() as *const c_char,
            &mut pressure as *mut i32 as *mut c_void,
            &mut psize,
            std::ptr::null_mut(),
            0,
        );
    }
    ram.pressure = pressure;
    let mut swap = XswUsage::default();
    let mut ssize = XSW_USAGE_SIZE;
    let rc = unsafe {
        sysctlbyname(
            b"vm.swapusage\0".as_ptr() as *const c_char,
            &mut swap as *mut XswUsage as *mut c_void,
            &mut ssize,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 {
        ram.swap = swap.xsu_used;
    }
    let mut v = VmStatistics64::default();
    let mut count = (std::mem::size_of::<VmStatistics64>() / 4) as u32;
    let host = unsafe { mach_host_self() };
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(0) as u64;
    ram.page_size = page;
    let result = unsafe {
        host_statistics64(
            host,
            HOST_VM_INFO64,
            &mut v as *mut VmStatistics64 as *mut i32,
            &mut count,
        )
    };
    unsafe {
        mach_port_deallocate(mach_task_self_, host);
    }
    if result == KERN_SUCCESS {
        ram.compressed = v.compressor_page_count as u64 * page;
        ram.wired = v.wire_count as u64 * page;
        ram.swap_out = v.swapouts * page;
        let anon = v.internal_page_count.saturating_sub(v.purgeable_count) as u64;
        ram.used = ram.compressed + ram.wired + anon * page;
    }
    ram
}

pub fn cpu_ticks() -> Vec<CpuTicks> {
    let mut count: u32 = 0;
    let mut info: *mut i32 = std::ptr::null_mut();
    let mut size: u32 = 0;
    let host = unsafe { mach_host_self() };
    let result = unsafe {
        host_processor_info(
            host,
            PROCESSOR_CPU_LOAD_INFO,
            &mut count,
            &mut info,
            &mut size,
        )
    };
    unsafe {
        mach_port_deallocate(mach_task_self_, host);
    }
    if result != KERN_SUCCESS || info.is_null() {
        return Vec::new();
    }
    let max = 256usize;
    let n = (count as usize).min(max);
    let mut ticks = Vec::with_capacity(n);
    for i in 0..n {
        unsafe {
            let base = info.add(i * CPU_STATE_MAX);
            let user = *base.add(CPU_STATE_USER) as u32;
            let system = *base.add(CPU_STATE_SYSTEM) as u32;
            let idle = *base.add(CPU_STATE_IDLE) as u32;
            let nice = *base.add(CPU_STATE_NICE) as u32;
            ticks.push(CpuTicks {
                busy: user.wrapping_add(nice).wrapping_add(system),
                idle,
            });
        }
    }
    unsafe {
        vm_deallocate(
            mach_task_self_,
            info as usize,
            size as usize * std::mem::size_of::<i32>(),
        );
    }
    ticks
}

pub(crate) fn bsd_flags(pid: i32) -> Option<u32> {
    if pid <= 0 {
        return None;
    }
    let mut b = ProcBsdInfo::default();
    let size = std::mem::size_of::<ProcBsdInfo>() as c_int;
    let got = unsafe {
        proc_pidinfo(
            pid,
            PROC_PIDTBSDINFO,
            0,
            &mut b as *mut ProcBsdInfo as *mut c_void,
            size,
        )
    };
    if got != size {
        None
    } else {
        Some(b.pbi_flags)
    }
}

pub fn process_info(pid: i32) -> Option<ProcessRaw> {
    if pid <= 0 {
        return None;
    }
    let mut b = ProcBsdInfo::default();
    let bsize = std::mem::size_of::<ProcBsdInfo>() as c_int;
    let got = unsafe {
        proc_pidinfo(
            pid,
            PROC_PIDTBSDINFO,
            0,
            &mut b as *mut ProcBsdInfo as *mut c_void,
            bsize,
        )
    };
    if got != bsize {
        return None;
    }
    let mut r = RusageInfoV0::default();
    let rrc = unsafe {
        proc_pid_rusage(
            pid,
            RUSAGE_INFO_V0,
            &mut r as *mut RusageInfoV0 as *mut c_void,
        )
    };
    if rrc != 0 {
        return None;
    }
    Some(ProcessRaw {
        pid,
        ppid: b.pbi_ppid as i32,
        uid: b.pbi_uid,
        start: b
            .pbi_start_tvsec
            .wrapping_mul(1_000_000)
            .wrapping_add(b.pbi_start_tvusec),
        memory: r.ri_phys_footprint,
        time: r.ri_user_time.wrapping_add(r.ri_system_time),
    })
}

pub fn process_path(pid: i32) -> Option<String> {
    let mut buf = [0u8; PROC_PIDPATHINFO_MAXSIZE];
    let n = unsafe {
        proc_pidpath(
            pid,
            buf.as_mut_ptr() as *mut c_void,
            PROC_PIDPATHINFO_MAXSIZE as u32,
        )
    };
    if n <= 0 {
        return None;
    }
    let end = buf[..n as usize]
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(n as usize);
    if end == 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&buf[..end]).into_owned())
}

fn all_pids() -> Option<Vec<i32>> {
    let estimate = unsafe { proc_listallpids(std::ptr::null_mut(), 0) };
    if estimate < 1 {
        return None;
    }
    let capacity = estimate + 512;
    let mut list = vec![0i32; capacity as usize];
    let count = unsafe {
        proc_listallpids(
            list.as_mut_ptr() as *mut c_void,
            capacity * std::mem::size_of::<i32>() as c_int,
        )
    };
    if count <= 0 {
        return None;
    }
    list.truncate(count as usize);
    Some(list)
}

/// Monotonic clock in the same units as `ProcessRaw::time`.
pub fn process_clock() -> u64 {
    mach_absolute_time_now()
}

/// List processes without resolving executable paths. Returns `(entries, skipped)`,
/// or skipped = -1 if listing failed. Callers can cache paths by `(pid, start)`.
pub fn processes_raw() -> (Vec<ProcessRaw>, i32) {
    let Some(pids) = all_pids() else {
        return (Vec::new(), -1);
    };
    let mut out = Vec::with_capacity(pids.len());
    let mut skipped = 0i32;
    for pid in pids {
        match process_info(pid) {
            Some(raw) => out.push(raw),
            None => skipped += 1,
        }
    }
    (out, skipped)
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

pub fn process_cwd(pid: i32) -> Option<String> {
    let mut info = ProcVnodePathInfo::default();
    let size = std::mem::size_of::<ProcVnodePathInfo>() as c_int;
    let got = unsafe {
        proc_pidinfo(
            pid,
            PROC_PIDVNODEPATHINFO,
            0,
            &mut info as *mut ProcVnodePathInfo as *mut c_void,
            size,
        )
    };
    if got != size {
        return None;
    }
    let ptr = info.pvi_cdir.vip_path.as_ptr();
    let c = unsafe { CStr::from_ptr(ptr) };
    let s = c.to_string_lossy().into_owned();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// Gather executable paths, working directories, and open vnode paths of processes.
pub fn process_open_paths() -> Option<Vec<String>> {
    let pids = all_pids()?;
    let mut output = Vec::new();
    for pid in pids {
        if let Some(p) = process_path(pid) {
            output.push(p);
        }
        if let Some(cwd) = process_cwd(pid) {
            output.push(cwd);
        }
        let bytes = unsafe { proc_pidinfo(pid, PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
        if bytes <= 0 {
            continue;
        }
        let buf_bytes = bytes + 64 * std::mem::size_of::<ProcFdInfo>() as c_int;
        let mut raw = vec![0u8; buf_bytes as usize];
        let n = unsafe {
            proc_pidinfo(
                pid,
                PROC_PIDLISTFDS,
                0,
                raw.as_mut_ptr() as *mut c_void,
                buf_bytes,
            )
        };
        if n <= 0 {
            continue;
        }
        let fd_size = std::mem::size_of::<ProcFdInfo>();
        let count = n as usize / fd_size;
        for i in 0..count {
            let mut fdi = ProcFdInfo::default();
            unsafe {
                std::ptr::copy_nonoverlapping(
                    raw.as_ptr().add(i * fd_size),
                    &mut fdi as *mut ProcFdInfo as *mut u8,
                    fd_size,
                );
            }
            if fdi.proc_fdtype != PROX_FDTYPE_VNODE {
                continue;
            }
            let mut vnode = VnodeFdInfoWithPath::default();
            let vsize = std::mem::size_of::<VnodeFdInfoWithPath>() as c_int;
            let got = unsafe {
                proc_pidfdinfo(
                    pid,
                    fdi.proc_fd,
                    PROC_PIDFDVNODEPATHINFO,
                    &mut vnode as *mut VnodeFdInfoWithPath as *mut c_void,
                    vsize,
                )
            };
            if got == vsize {
                let c = unsafe { CStr::from_ptr(vnode.pvip.vip_path.as_ptr()) };
                let s = c.to_string_lossy();
                if !s.is_empty() {
                    output.push(s.into_owned());
                }
            }
        }
    }
    Some(output)
}

pub fn volume_info(path: &str) -> Option<VolumeInfo> {
    let c = CString::new(path.as_bytes()).ok()?;
    let mut fs: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut fs) } != 0 {
        return None;
    }
    let identity = super::scan::file_identity(path)?;
    let home_id = super::scan::file_identity(&crate::home_directory());
    let system = home_id.map(|h| h.dev == identity.dev).unwrap_or(false);
    let mount_root = unsafe { CStr::from_ptr(fs.f_mntonname.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    let root = if system {
        "/".to_string()
    } else if mount_root.is_empty() {
        path.to_string()
    } else {
        mount_root
    };
    let name = if system {
        super::actions::display_name("/")
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Macintosh HD".to_string())
    } else {
        super::actions::display_name(&root)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| leaf(&root))
    };
    let bsize = fs.f_bsize as u64;
    Some(VolumeInfo {
        name,
        root,
        total: (fs.f_blocks as u64).wrapping_mul(bsize),
        free: (fs.f_bavail as u64).wrapping_mul(bsize),
        device: identity.dev as i64,
    })
}


// Small local helper avoiding a dependency cycle with core's path helpers.
pub(crate) fn leaf(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.rsplit('/').next().unwrap_or(trimmed).to_string()
    }
}
