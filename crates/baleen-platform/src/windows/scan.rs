use crate::{
    Assignment, BulkEntry, CancelToken, FileIdentity, FileStat, WalkContext, WalkStats,
};
use ahash::AHashSet;
use chrono::{Local, TimeZone, Timelike};
use std::ffi::c_void;
use std::io;
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_NO_MORE_FILES, FILETIME, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FindClose, FindFirstFileExW, FindNextFileW, GetFileInformationByHandle,
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FIND_FIRST_EX_LARGE_FETCH,
    FindExInfoBasic, FindExSearchNameMatch, OPEN_EXISTING, WIN32_FIND_DATAW,
};

pub(crate) fn wide_path(path: &str) -> Vec<u16> {
    path.replace('/', "\\")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

pub(crate) fn wide_to_string(chars: &[u16]) -> String {
    let end = chars.iter().position(|&c| c == 0).unwrap_or(chars.len());
    String::from_utf16_lossy(&chars[..end])
}

pub(crate) fn handle_valid(handle: HANDLE) -> bool {
    !handle.is_null() && handle != INVALID_HANDLE_VALUE
}

pub(crate) fn filetime_to_unix(ft: FILETIME) -> (i64, i64) {
    let ticks = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    if ticks == 0 {
        return (0, 0);
    }
    let secs = (ticks / 10_000_000) as i64 - 11_644_473_600;
    let nsec = ((ticks % 10_000_000) * 100) as i64;
    (secs, nsec)
}

pub(crate) fn filtime_to_micros(ft: FILETIME) -> u64 {
    let ticks = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    if ticks == 0 {
        return 0;
    }
    let unix_100ns = ticks.saturating_sub(11_644_473_600 * 10_000_000);
    unix_100ns / 10
}

struct HandleInfo {
    identity: FileIdentity,
    size: i64,
    mtime_sec: i64,
    mtime_nsec: i64,
    atime_sec: i64,
    link_count: u32,
}

fn open_metadata_handle(path: &str) -> Option<HANDLE> {
    let wide = wide_path(path);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle_valid(handle) {
        Some(handle)
    } else {
        None
    }
}

fn handle_info(handle: HANDLE) -> Option<HandleInfo> {
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
        return None;
    }
    let attrs = info.dwFileAttributes;
    let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
    let is_link = (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
    let is_regular = !is_dir && !is_link;
    let dev = info.dwVolumeSerialNumber as u64;
    let ino = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    let size = if is_dir {
        0
    } else {
        ((info.nFileSizeHigh as u64) << 32) | info.nFileSizeLow as u64
    } as i64;
    let (mtime_sec, mtime_nsec) = filetime_to_unix(info.ftLastWriteTime);
    let (atime_sec, _) = filetime_to_unix(info.ftLastAccessTime);
    Some(HandleInfo {
        identity: FileIdentity {
            dev,
            ino,
            uid: 0,
            mode: attrs,
            is_dir,
            is_link,
            is_regular,
        },
        size,
        mtime_sec,
        mtime_nsec,
        atime_sec,
        link_count: info.nNumberOfLinks,
    })
}

pub fn file_identity(path: &str) -> Option<FileIdentity> {
    let handle = open_metadata_handle(path)?;
    let result = handle_info(handle).map(|i| i.identity);
    unsafe { CloseHandle(handle) };
    result
}

pub fn lstat_info(path: &str) -> Option<FileStat> {
    let handle = open_metadata_handle(path)?;
    let result = handle_info(handle);
    unsafe { CloseHandle(handle) };
    result.map(|info| FileStat {
        identity: info.identity,
        size: info.size,
        allocated: info.size.max(0) as u64,
        mtime_sec: info.mtime_sec,
        mtime_nsec: info.mtime_nsec,
        atime_sec: info.atime_sec,
        link_count: info.link_count,
    })
}

pub fn stat_path(path: &str) -> Option<FileStat> {
    lstat_info(path)
}

fn last_io_error() -> io::Error {
    let code = unsafe { GetLastError() };
    io::Error::from_raw_os_error(code as i32)
}

fn entry_time(ft: FILETIME) -> (i64, i32) {
    let (sec, nsec) = filetime_to_unix(ft);
    (sec, nsec as i32)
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
        (self.stats, self.total_files, self.skipped, self.links)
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
            if !first {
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

    fn account_entry_file(&mut self, group: i32, e: &BulkEntry) {
        self.account_file_dev(
            group,
            e.dev,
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
        }];
        while let Some(job) = stack.pop() {
            if self.cancelled() {
                break;
            }
            // Verify the directory identity before reading it.
            match file_identity(&job.path) {
                Some(id)
                    if id.is_dir
                        && !id.is_link
                        && id.dev == job.expected_dev
                        && id.ino == job.expected_ino => {}
                _ => {
                    self.failed(job.group);
                    continue;
                }
            }
            if let Some(meta) = &job.meta {
                self.account_dir(
                    job.group,
                    meta.ino,
                    meta.mtime_sec,
                    meta.mtime_nsec as i64,
                );
            }
            if job.depth > 192 {
                self.failed(job.group);
                continue;
            }
            let search_path = format!("{}\\*", job.path.trim_end_matches('/'));
            let wide = wide_path(&search_path);
            let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
            let find = unsafe {
                FindFirstFileExW(
                    wide.as_ptr(),
                    FindExInfoBasic,
                    &mut data as *mut WIN32_FIND_DATAW as *mut c_void,
                    FindExSearchNameMatch,
                    std::ptr::null(),
                    FIND_FIRST_EX_LARGE_FETCH,
                )
            };
            if !handle_valid(find) {
                let err = unsafe { GetLastError() };
                if err != ERROR_NO_MORE_FILES {
                    if let Some(meta) = &job.meta {
                        self.account_dir(
                            job.group,
                            meta.ino,
                            meta.mtime_sec,
                            meta.mtime_nsec as i64,
                        );
                    }
                    self.failed(job.group);
                }
                continue;
            }
            let mut children: Vec<DirJob> = Vec::new();
            loop {
                if self.cancelled() {
                    break;
                }
                let name = wide_to_string(&data.cFileName);
                if name != "." && name != ".." {
                    let attrs = data.dwFileAttributes;
                    if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                        self.links += 1;
                    } else {
                        let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
                        let path = crate::join_path(&job.path, &name);
                        let handle = open_metadata_handle(&path);
                        let info = handle.and_then(|h| {
                            let info = handle_info(h);
                            unsafe { CloseHandle(h) };
                            info
                        });
                        let (mtime_sec, mtime_nsec) = entry_time(data.ftLastWriteTime);
                        let (atime_sec, _) = entry_time(data.ftLastAccessTime);
                        let logical = if is_dir {
                            0
                        } else {
                            ((data.nFileSizeHigh as u64) << 32) | data.nFileSizeLow as u64
                        };
                        let (dev, ino, link_count) = match info {
                            Some(i) => (
                                i.identity.dev,
                                i.identity.ino,
                                i.link_count,
                            ),
                            None => {
                                self.failed(job.group);
                                // still advance the search below
                                if unsafe { FindNextFileW(find, &mut data) } == 0 {
                                    break;
                                }
                                continue;
                            }
                        };
                        let entry = BulkEntry {
                            name: name.clone(),
                            is_dir,
                            is_link: false,
                            is_regular: !is_dir,
                            is_mount_point: false,
                            is_firmlink: false,
                            allocated_bytes: logical,
                            logical_bytes: logical,
                            mtime_sec,
                            mtime_nsec,
                            atime_sec,
                            dev,
                            ino,
                            link_count,
                            uid: 0,
                            mode: attrs,
                        };
                        if job.explore {
                            let mut assignments = vec![
                                Assignment {
                                    group: job.group,
                                    explore: false,
                                };
                                1
                            ];
                            let ctx = WalkContext {
                                path: job.path.clone(),
                                group: job.group,
                                depth: job.depth,
                                explore: job.explore,
                                device: job.expected_dev,
                            };
                            let entries = [entry.clone()];
                            callback(&ctx, &entries, &mut assignments);
                            let assignment = assignments[0];
                            if assignment.group >= 0 {
                                if entry.is_dir {
                                    children.push(DirJob {
                                        path,
                                        group: assignment.group,
                                        explore: assignment.explore,
                                        depth: job.depth + 1,
                                        expected_dev: job.expected_dev,
                                        expected_ino: entry.ino,
                                        meta: Some(entry),
                                    });
                                } else {
                                    self.account_entry_file(assignment.group, &entry);
                                }
                            }
                        } else if entry.is_dir {
                            children.push(DirJob {
                                path,
                                group: job.group,
                                explore: false,
                                depth: job.depth + 1,
                                expected_dev: job.expected_dev,
                                expected_ino: entry.ino,
                                meta: Some(entry),
                            });
                        } else {
                            self.account_entry_file(job.group, &entry);
                        }
                    }
                }
                if unsafe { FindNextFileW(find, &mut data) } == 0 {
                    break;
                }
            }
            unsafe { FindClose(find) };
            for child in children.into_iter().rev() {
                stack.push(child);
            }
        }
    }
}

/// Read directory entry names using FindFirstFileExW.
pub fn list_directory_names(path: &str) -> io::Result<Vec<String>> {
    let search_path = format!("{}\\*", path.trim_end_matches('/'));
    let wide = wide_path(&search_path);
    let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let find = unsafe {
        FindFirstFileExW(
            wide.as_ptr(),
            FindExInfoBasic,
            &mut data as *mut WIN32_FIND_DATAW as *mut c_void,
            FindExSearchNameMatch,
            std::ptr::null(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if !handle_valid(find) {
        return Err(last_io_error());
    }
    let mut names = Vec::new();
    loop {
        let name = wide_to_string(&data.cFileName);
        if name != "." && name != ".." {
            names.push(name);
        }
        if unsafe { FindNextFileW(find, &mut data) } == 0 {
            let err = unsafe { GetLastError() };
            if err != ERROR_NO_MORE_FILES {
                let e = io::Error::from_raw_os_error(err as i32);
                unsafe { FindClose(find) };
                return Err(e);
            }
            break;
        }
    }
    unsafe { FindClose(find) };
    Ok(names)
}
