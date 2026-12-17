use crate::{
    Assignment, BulkEntry, CancelToken, FileIdentity, FileStat, WalkContext, WalkStats,
};
use ahash::AHashSet;
use chrono::{Local, TimeZone, Timelike};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::io;
use std::ptr;
use std::sync::{Arc, Mutex};

// ---- getattrlistbulk / attrlist ABI (from sys/attr.h) ----

const ATTR_BIT_MAP_COUNT: u16 = 5;
const FSOPT_PACK_INVAL_ATTRS: u64 = 0x00000008;

const ATTR_CMN_NAME: u32 = 0x00000001;
const ATTR_CMN_OBJTYPE: u32 = 0x00000008;
const ATTR_CMN_MODTIME: u32 = 0x00000400;
const ATTR_CMN_ACCTIME: u32 = 0x00001000;
const ATTR_CMN_ACCESSMASK: u32 = 0x00020000;
const ATTR_CMN_FLAGS: u32 = 0x00040000;
const ATTR_CMN_FILEID: u32 = 0x02000000;
const ATTR_CMN_RETURNED_ATTRS: u32 = 0x80000000;
const ATTR_CMN_ERROR: u32 = 0x20000000;

const ATTR_DIR_MOUNTSTATUS: u32 = 0x00000004;
const DIR_MNTSTATUS_MNTPOINT: u32 = 0x00000001;

const ATTR_FILE_LINKCOUNT: u32 = 0x00000001;
const ATTR_FILE_TOTALSIZE: u32 = 0x00000002;
const ATTR_FILE_ALLOCSIZE: u32 = 0x00000004;
const REQUEST_FILEATTR: u32 = ATTR_FILE_LINKCOUNT | ATTR_FILE_TOTALSIZE | ATTR_FILE_ALLOCSIZE;

const VREG: u32 = 1;
const VDIR: u32 = 2;
const VLNK: u32 = 5;

const SF_FIRMLINK: u32 = 0x00800000;

const O_RDONLY: c_int = 0;
const O_NOFOLLOW: c_int = 0x00000100;
const O_DIRECTORY: c_int = 0x00100000;
const O_CLOEXEC: c_int = 0x01000000;

const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFLNK: u32 = 0o120000;
const S_IFREG: u32 = 0o100000;

const BUFFER_CAPACITY: usize = 65_536;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AttributeSet {
    commonattr: u32,
    volattr: u32,
    dirattr: u32,
    fileattr: u32,
    forkattr: u32,
}

#[repr(C)]
struct AttrList {
    bitmapcount: u16,
    reserved: u16,
    commonattr: u32,
    volattr: u32,
    dirattr: u32,
    fileattr: u32,
    forkattr: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AttrReference {
    attr_dataoffset: i32,
    attr_length: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Timespec {
    tv_sec: i64,
    tv_nsec: i64,
}

#[repr(C, packed(4))]
#[derive(Clone, Copy, Default)]
struct RawEntry {
    length: u32,
    attrs: AttributeSet,
    error: u32,
    name: AttrReference,
    obj_type: u32,
    modified: Timespec,
    accessed: Timespec,
    mode: u32,
    flags: u32,
    inode: u64,
    mount_or_links: u32,
    size: i64,
    allocated: i64,
}

const OFFSETOF_RAW_SIZE: usize = 92; // offsetof(Entry, size) in Metrics/Scan.c
const SIZEOF_RAW_ENTRY: usize = 108;

fn request() -> AttrList {
    AttrList {
        bitmapcount: ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: ATTR_CMN_NAME
            | ATTR_CMN_OBJTYPE
            | ATTR_CMN_MODTIME
            | ATTR_CMN_ACCTIME
            | ATTR_CMN_ACCESSMASK
            | ATTR_CMN_FLAGS
            | ATTR_CMN_FILEID
            | ATTR_CMN_RETURNED_ATTRS
            | ATTR_CMN_ERROR,
        volattr: 0,
        dirattr: ATTR_DIR_MOUNTSTATUS,
        fileattr: REQUEST_FILEATTR,
        forkattr: 0,
    }
}

extern "C" {
    fn getattrlistbulk(
        dirfd: c_int,
        attrlist: *const AttrList,
        attribute_buffer: *mut c_void,
        buffer_size: usize,
        options: u64,
    ) -> c_int;
    fn lstat(path: *const c_char, buf: *mut libc::stat) -> c_int;
    fn open(path: *const c_char, oflag: c_int, ...) -> c_int;
    fn fstat(fd: c_int, buf: *mut libc::stat) -> c_int;
}

thread_local! {
    static WALK_BUFFER: RefCell<Vec<u8>> = RefCell::new(vec![0u8; BUFFER_CAPACITY]);
    static LIST_BUFFER: RefCell<Vec<u8>> = RefCell::new(vec![0u8; BUFFER_CAPACITY]);
}

pub(crate) fn c_path(path: &str) -> Option<CString> {
    CString::new(path.as_bytes()).ok()
}

fn stat_to_info(st: &libc::stat) -> FileStat {
    let mode = st.st_mode as u32;
    let kind = mode & S_IFMT;
    let identity = FileIdentity {
        dev: st.st_dev as u32 as u64,
        ino: st.st_ino as u64,
        uid: st.st_uid,
        mode,
        is_dir: kind == S_IFDIR,
        is_link: kind == S_IFLNK,
        is_regular: kind == S_IFREG,
    };
    FileStat {
        identity,
        size: st.st_size as i64,
        allocated: (st.st_blocks as u64).wrapping_mul(512),
        mtime_sec: st.st_mtime as i64,
        mtime_nsec: st.st_mtime_nsec as i64,
        atime_sec: st.st_atime as i64,
        link_count: st.st_nlink as u32,
    }
}

pub fn lstat_info(path: &str) -> Option<FileStat> {
    let c = c_path(path)?;
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { lstat(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    Some(stat_to_info(&st))
}

pub fn file_identity(path: &str) -> Option<FileIdentity> {
    lstat_info(path).map(|s| s.identity)
}

pub fn stat_path(path: &str) -> Option<FileStat> {
    lstat_info(path)
}

#[inline]
fn mix(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

fn local_day_start(now: i64) -> i64 {
    let dt = match Local.timestamp_opt(now, 0).single() {
        Some(d) => d,
        None => return now - now.rem_euclid(86400),
    };
    let seconds = dt.num_seconds_from_midnight() as i64;
    now - seconds
}

struct DirJob {
    path: String,
    group: i32,
    explore: bool,
    depth: u32,
    expected_dev: u64,
    expected_ino: u64,
    meta: Option<BulkEntry>,
    fd: Option<c_int>,
}

pub struct Walk {
    now: i64,
    local_start: i64,
    cancel: CancelToken,
    stats: Vec<WalkStats>,
    total_files: u64,
    skipped: u64,
    links: u64,
    seen: Arc<Mutex<AHashSet<(u64, u64)>>>,
}

impl Walk {
    pub fn new(now: i64) -> Self {
        Self::new_shared(now, CancelToken::new())
    }

    pub fn new_shared(now: i64, cancel: CancelToken) -> Self {
        Self::new_full(now, cancel, Arc::new(Mutex::new(AHashSet::new())))
    }

    pub fn new_full(
        now: i64,
        cancel: CancelToken,
        seen: Arc<Mutex<AHashSet<(u64, u64)>>>,
    ) -> Self {
        Self {
            now,
            local_start: local_day_start(now),
            cancel,
            stats: Vec::new(),
            total_files: 0,
            skipped: 0,
            links: 0,
            seen,
        }
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub fn total_files(&self) -> u64 {
        self.total_files
    }

    pub fn skipped(&self) -> u64 {
        self.skipped
    }

    pub fn links(&self) -> u64 {
        self.links
    }

    pub fn stats(&self, group: i32) -> WalkStats {
        if group < 0 {
            return WalkStats::default();
        }
        self.stats
            .get(group as usize)
            .cloned()
            .unwrap_or_default()
    }

    pub fn stats_slice(&self) -> &[WalkStats] {
        &self.stats
    }

    pub fn into_stats(self) -> (Vec<WalkStats>, u64, u64, u64) {
        (
            self.stats,
            self.total_files,
            self.skipped,
            self.links,
        )
    }

    fn ensure_stats(&mut self, group: i32) -> &mut WalkStats {
        let idx = group.max(0) as usize;
        if idx >= self.stats.len() {
            self.stats.resize(idx + 1, WalkStats::default());
        }
        &mut self.stats[idx]
    }

    fn failed(&mut self, group: i32) {
        let b = self.ensure_stats(group);
        b.errors = b.errors.saturating_add(1);
        b.skipped = b.skipped.saturating_add(1);
        self.skipped += 1;
    }

    fn account_dir(&mut self, group: i32, ino: u64, mtime_sec: i64, mtime_nsec: i64) {
        if group < 0 {
            return;
        }
        let b = self.ensure_stats(group);
        b.digest = b.digest.wrapping_add(mix(
            ino ^ mix(0) ^ mix(mtime_sec as u64) ^ (mtime_nsec as u64),
        ));
        if mtime_sec > b.modified {
            b.modified = mtime_sec;
        }
        b.dirs += 1;
    }

    #[allow(clippy::too_many_arguments)]
    fn account_file_dev(
        &mut self,
        group: i32,
        dev: u64,
        ino: u64,
        links: u32,
        allocated: u64,
        logical: u64,
        mtime_sec: i64,
        mtime_nsec: i64,
        atime_sec: i64,
    ) {
        if group < 0 {
            return;
        }
        let first = if links > 1 {
            self.seen
                .lock()
                .map(|mut seen| seen.insert((dev, ino)))
                .unwrap_or(true)
        } else {
            true
        };
        self.account_file_impl(
            group,
            ino,
            links,
            first,
            allocated,
            logical,
            mtime_sec,
            mtime_nsec,
            atime_sec,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn account_file_impl(
        &mut self,
        group: i32,
        ino: u64,
        links: u32,
        first_link: bool,
        allocated: u64,
        logical: u64,
        mtime_sec: i64,
        mtime_nsec: i64,
        atime_sec: i64,
    ) {
        let now = self.now;
        let local_start = self.local_start;
        self.total_files += 1;
        let b = self.ensure_stats(group);
        b.digest = b.digest.wrapping_add(mix(
            ino ^ mix(logical) ^ mix(mtime_sec as u64) ^ (mtime_nsec as u64),
        ));
        if mtime_sec > b.modified {
            b.modified = mtime_sec;
        }
        if atime_sec > b.accessed {
            b.accessed = atime_sec;
        }
        let age = if atime_sec >= local_start {
            0
        } else {
            (local_start - atime_sec + 86399) / 86400
        };
        if atime_sec > 0 && atime_sec <= now && age < 30 {
            b.day_mask |= 1u32 << (age as u32);
            b.recent += 1;
        }
        b.files += 1;
        b.logical += logical;
        if links > 1 {
            b.shared += allocated;
            if !first_link {
                return;
            }
        }
        b.bytes += allocated;
        if atime_sec <= 0 || mtime_sec <= 0 {
            b.age_unknown += allocated;
            return;
        }
        let activity = atime_sec.max(mtime_sec);
        let inactive = now - activity;
        if inactive >= 7 * 86400 {
            b.idle_7 += allocated;
        }
        if inactive >= 30 * 86400 {
            b.idle_30 += allocated;
        }
        if inactive >= 90 * 86400 {
            b.idle_90 += allocated;
        }
        if inactive >= 180 * 86400 {
            b.idle_180 += allocated;
        }
    }

    fn account_entry_file(&mut self, group: i32, dev: u64, e: &BulkEntry) {
        self.account_file_dev(
            group,
            dev,
            e.ino,
            e.link_count,
            e.allocated_bytes,
            e.logical_bytes,
            e.mtime_sec,
            e.mtime_nsec as i64,
            e.atime_sec,
        );
    }

    pub fn walk<F>(&mut self, root: &str, group: i32, explore: bool, callback: &mut F)
    where
        F: FnMut(&WalkContext, &[BulkEntry], &mut [Assignment]) + ?Sized,
    {
        if self.cancelled() {
            return;
        }
        let root_stat = match lstat_info(root) {
            Some(s) => s,
            None => {
                self.failed(group);
                return;
            }
        };
        if root_stat.identity.is_link {
            self.links += 1;
            return;
        }
        if root_stat.identity.is_regular {
            self.account_file_dev(
                group,
                root_stat.identity.dev,
                root_stat.identity.ino,
                root_stat.link_count,
                root_stat.allocated,
                root_stat.size.max(0) as u64,
                root_stat.mtime_sec,
                root_stat.mtime_nsec,
                root_stat.atime_sec,
            );
            return;
        }
        if !root_stat.identity.is_dir {
            return;
        }
        let croot = match c_path(root) {
            Some(c) => c,
            None => {
                self.failed(group);
                return;
            }
        };
        let fd = unsafe {
            open(
                croot.as_ptr(),
                O_RDONLY | O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW,
            )
        };
        if fd < 0 {
            self.failed(group);
            return;
        }
        let mut opened: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { fstat(fd, &mut opened) } != 0
            || opened.st_dev as u32 as u64 != root_stat.identity.dev
            || opened.st_ino as u64 != root_stat.identity.ino
        {
            unsafe { libc::close(fd) };
            self.failed(group);
            return;
        }
        self.account_dir(
            group,
            root_stat.identity.ino,
            root_stat.mtime_sec,
            root_stat.mtime_nsec,
        );

        let mut stack = vec![DirJob {
            path: root.to_string(),
            group,
            explore,
            depth: 0,
            expected_dev: root_stat.identity.dev,
            expected_ino: root_stat.identity.ino,
            meta: None,
            fd: Some(fd),
        }];

        WALK_BUFFER.with(|cell| {
            let mut guard = cell.borrow_mut();
            if guard.len() < BUFFER_CAPACITY {
                guard.resize(BUFFER_CAPACITY, 0);
            }
            let buf = &mut guard[..BUFFER_CAPACITY];
            self.walk_loop(&mut stack, buf, callback);
        });
    }

    fn walk_loop<F>(
        &mut self,
        stack: &mut Vec<DirJob>,
        buf: &mut [u8],
        callback: &mut F,
    ) where
        F: FnMut(&WalkContext, &[BulkEntry], &mut [Assignment]) + ?Sized,
    {
        let request = request();
        while let Some(job) = stack.pop() {
            if self.cancelled() {
                if let Some(fd) = job.fd {
                    unsafe { libc::close(fd) };
                }
                break;
            }
            let fd = match job.fd {
                Some(fd) => fd,
                None => {
                    let c = match c_path(&job.path) {
                        Some(c) => c,
                        None => {
                            self.failed(job.group);
                            continue;
                        }
                    };
                    let fd = unsafe {
                        open(
                            c.as_ptr(),
                            O_RDONLY | O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW,
                        )
                    };
                    if fd < 0 {
                        self.failed(job.group);
                        continue;
                    }
                    let mut st: libc::stat = unsafe { std::mem::zeroed() };
                    if unsafe { fstat(fd, &mut st) } != 0
                        || st.st_dev as u32 as u64 != job.expected_dev
                        || st.st_ino as u64 != job.expected_ino
                    {
                        unsafe { libc::close(fd) };
                        self.failed(job.group);
                        continue;
                    }
                    if let Some(meta) = &job.meta {
                        self.account_dir(
                            job.group,
                            meta.ino,
                            meta.mtime_sec,
                            meta.mtime_nsec as i64,
                        );
                    }
                    fd
                }
            };
            if job.depth > 192 {
                self.failed(job.group);
                unsafe { libc::close(fd) };
                continue;
            }
            let mut children: Vec<DirJob> = Vec::new();
            'bulk: while !self.cancelled() {
                let count = unsafe {
                    getattrlistbulk(
                        fd,
                        &request,
                        buf.as_mut_ptr() as *mut c_void,
                        buf.len(),
                        FSOPT_PACK_INVAL_ATTRS,
                    )
                };
                if count == 0 {
                    break;
                }
                if count < 0 {
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    self.failed(job.group);
                    break;
                }
                let base = buf.as_ptr();
                let buf_end = unsafe { base.add(buf.len()) };
                let mut p = base;
                let mut entries: Vec<BulkEntry> = Vec::with_capacity(count as usize);
                for _ in 0..count {
                    if self.cancelled() {
                        break;
                    }
                    if (buf_end as usize).saturating_sub(p as usize) < OFFSETOF_RAW_SIZE {
                        self.failed(job.group);
                        break;
                    }
                    let e: RawEntry = unsafe { ptr::read_unaligned(p as *const RawEntry) };
                    let length = { e.length } as usize;
                    if length < OFFSETOF_RAW_SIZE
                        || length > (buf_end as usize).saturating_sub(p as usize)
                    {
                        self.failed(job.group);
                        break;
                    }
                    let entry_start = p;
                    let entry_end = unsafe { p.add(length) };
                    p = entry_end;
                    if { e.error } != 0 || ({ e.attrs }.commonattr & ATTR_CMN_NAME) == 0 {
                        self.failed(job.group);
                        continue;
                    }
                    let attrs = { e.attrs };
                    if (attrs.dirattr & ATTR_DIR_MOUNTSTATUS) != 0
                        && ({ e.mount_or_links } & DIR_MNTSTATUS_MNTPOINT) != 0
                    {
                        self.failed(job.group);
                        continue;
                    }
                    let obj_type = { e.obj_type };
                    let flags = { e.flags };
                    if obj_type == VLNK || (flags & SF_FIRMLINK) != 0 {
                        self.links += 1;
                        continue;
                    }
                    if obj_type != VREG && obj_type != VDIR {
                        continue;
                    }
                    if obj_type == VREG && length < SIZEOF_RAW_ENTRY {
                        self.failed(job.group);
                        continue;
                    }
                    let name_ref = { e.name };
                    let name_len = name_ref.attr_length as usize;
                    let name_base = unsafe { entry_start.add(28) };
                    let name_ptr =
                        unsafe { name_base.offset(name_ref.attr_dataoffset as isize) };
                    let valid_name = name_len > 0
                        && name_ptr >= entry_start
                        && name_ptr < entry_end
                        && (name_ptr as usize).saturating_add(name_len)
                            <= entry_end as usize
                        && unsafe { *name_ptr.add(name_len - 1) } == 0;
                    if !valid_name {
                        self.failed(job.group);
                        continue;
                    }
                    let name = unsafe { CStr::from_ptr(name_ptr as *const c_char) }
                        .to_string_lossy()
                        .into_owned();
                    let modified = { e.modified };
                    let accessed = { e.accessed };
                    let is_dir = obj_type == VDIR;
                    if !is_dir && (attrs.fileattr & REQUEST_FILEATTR) != REQUEST_FILEATTR {
                        // C uses a.group; for regular files a.group is parentID here.
                        self.failed(job.group);
                        continue;
                    }
                    let mode = if (attrs.commonattr & ATTR_CMN_ACCESSMASK) != 0 {
                        e.mode
                    } else {
                        0
                    };
                    entries.push(BulkEntry {
                        name,
                        is_dir,
                        is_link: false,
                        is_regular: !is_dir,
                        is_mount_point: false,
                        is_firmlink: false,
                        allocated_bytes: if is_dir {
                            0
                        } else {
                            ({ e.allocated }).max(0) as u64
                        },
                        logical_bytes: if is_dir {
                            0
                        } else {
                            ({ e.size }).max(0) as u64
                        },
                        mtime_sec: modified.tv_sec,
                        mtime_nsec: modified.tv_nsec as i32,
                        atime_sec: accessed.tv_sec,
                        dev: job.expected_dev,
                        ino: { e.inode },
                        link_count: if is_dir { 0 } else { e.mount_or_links },
                        uid: 0,
                        mode,
                    });
                }
                if entries.is_empty() {
                    if self.cancelled() {
                        break 'bulk;
                    }
                    continue;
                }
                let ctx = WalkContext {
                    path: job.path.clone(),
                    group: job.group,
                    depth: job.depth,
                    explore: job.explore,
                    device: job.expected_dev,
                };
                if job.explore {
                    let mut assignments = vec![
                        Assignment {
                            group: job.group,
                            explore: false,
                        };
                        entries.len()
                    ];
                    callback(&ctx, &entries, &mut assignments);
                    for (entry, assignment) in entries.iter().zip(assignments.iter()) {
                        if self.cancelled() {
                            break 'bulk;
                        }
                        if assignment.group < 0 {
                            continue;
                        }
                        if entry.is_dir {
                            children.push(DirJob {
                                path: crate::join_path(&job.path, &entry.name),
                                group: assignment.group,
                                explore: assignment.explore,
                                depth: job.depth + 1,
                                expected_dev: job.expected_dev,
                                expected_ino: entry.ino,
                                meta: Some(entry.clone()),
                                fd: None,
                            });
                        } else {
                            self.account_entry_file(assignment.group, job.expected_dev, entry);
                        }
                    }
                } else {
                    for entry in &entries {
                        if self.cancelled() {
                            break 'bulk;
                        }
                        if entry.is_dir {
                            children.push(DirJob {
                                path: crate::join_path(&job.path, &entry.name),
                                group: job.group,
                                explore: false,
                                depth: job.depth + 1,
                                expected_dev: job.expected_dev,
                                expected_ino: entry.ino,
                                meta: Some(entry.clone()),
                                fd: None,
                            });
                        } else {
                            self.account_entry_file(job.group, job.expected_dev, entry);
                        }
                    }
                }
            }
            unsafe { libc::close(fd) };
            for child in children.into_iter().rev() {
                stack.push(child);
            }
        }
    }
}

/// Read directory entry names using getattrlistbulk (no `read_dir`).
pub fn list_directory_names(path: &str) -> io::Result<Vec<String>> {
    let c = c_path(path)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid path"))?;
    let fd = unsafe {
        open(
            c.as_ptr(),
            O_RDONLY | O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let result = list_names_fd(fd);
    unsafe { libc::close(fd) };
    result
}

fn list_names_fd(fd: c_int) -> io::Result<Vec<String>> {
    let request = request();
    LIST_BUFFER.with(|cell| {
        let mut guard = cell.borrow_mut();
        if guard.len() < BUFFER_CAPACITY {
            guard.resize(BUFFER_CAPACITY, 0);
        }
        let buf = &mut guard[..BUFFER_CAPACITY];
        let mut names = Vec::new();
        loop {
            let count = unsafe {
                getattrlistbulk(
                    fd,
                    &request,
                    buf.as_mut_ptr() as *mut c_void,
                    buf.len(),
                    FSOPT_PACK_INVAL_ATTRS,
                )
            };
            if count == 0 {
                break;
            }
            if count < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            let base = buf.as_ptr();
            let buf_end = unsafe { base.add(buf.len()) };
            let mut p = base;
            for _ in 0..count {
                if (buf_end as usize).saturating_sub(p as usize) < OFFSETOF_RAW_SIZE {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "short entry"));
                }
                let e: RawEntry = unsafe { ptr::read_unaligned(p as *const RawEntry) };
                let length = { e.length } as usize;
                if length < OFFSETOF_RAW_SIZE
                    || length > (buf_end as usize).saturating_sub(p as usize)
                {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "bad entry length"));
                }
                let entry_start = p;
                let entry_end = unsafe { p.add(length) };
                p = entry_end;
                if { e.error } != 0 || ({ e.attrs }.commonattr & ATTR_CMN_NAME) == 0 {
                    continue;
                }
                let name_ref = { e.name };
                let name_len = name_ref.attr_length as usize;
                let name_base = unsafe { entry_start.add(28) };
                let name_ptr =
                    unsafe { name_base.offset(name_ref.attr_dataoffset as isize) };
                if name_len == 0
                    || name_ptr < entry_start
                    || name_ptr >= entry_end
                    || (name_ptr as usize).saturating_add(name_len) > entry_end as usize
                    || unsafe { *name_ptr.add(name_len - 1) } != 0
                {
                    continue;
                }
                let name = unsafe { CStr::from_ptr(name_ptr as *const c_char) }
                    .to_string_lossy()
                    .into_owned();
                names.push(name);
            }
        }
        Ok(names)
    })
}

