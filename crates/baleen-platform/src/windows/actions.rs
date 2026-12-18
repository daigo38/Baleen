use super::live;
use super::scan::{handle_valid, wide_path};
use crate::i18n::pick;
use crate::{
    PlatformError, RunningAppInfo, SpotlightUsage, UtTypeKind,
};
use std::ffi::c_void;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, GENERIC_READ,
    GENERIC_WRITE, HANDLE, HWND, LPARAM, STILL_ACTIVE, BOOL,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, LockFileEx, MoveFileExW, WriteFile, CREATE_NEW,
    FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, MOVEFILE_REPLACE_EXISTING,
    MOVEFILE_WRITE_THROUGH, OPEN_ALWAYS,
};
use windows_sys::Win32::System::Com::{
    CoInitializeEx, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows_sys::Win32::System::IO::OVERLAPPED;
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, GetPriorityClass, GetProcessInformation, OpenProcess, SetPriorityClass,
    SetProcessInformation, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
    ProcessPowerThrottling,
};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteW, SHFileOperationW, SHFILEOPSTRUCTW, FO_DELETE, FOF_ALLOWUNDO,
    FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
    SW_SHOWNORMAL, WM_CLOSE,
};

pub fn current_uid() -> u32 {
    0
}

pub struct LockHandle {
    handle: HANDLE,
}

impl LockHandle {
    pub(crate) fn close(&mut self) {
        if handle_valid(self.handle) {
            unsafe { CloseHandle(self.handle) };
            self.handle = std::ptr::null_mut();
        }
    }
}

pub fn exclusive_lock(path: &str) -> Result<crate::ExclusiveLock, PlatformError> {
    let wide = wide_path(path);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    if !handle_valid(handle) {
        return Err(PlatformError::Io(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32,
        )));
    }
    let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
    let locked = unsafe {
        LockFileEx(
            handle,
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut overlapped,
        )
    };
    if locked == 0 {
        let err = unsafe { GetLastError() };
        unsafe { CloseHandle(handle) };
        if err == ERROR_LOCK_VIOLATION {
            return Err(PlatformError::WouldBlock);
        }
        return Err(PlatformError::Io(io::Error::from_raw_os_error(err as i32)));
    }
    Ok(crate::ExclusiveLock {
        handle: LockHandle { handle },
    })
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn atomic_write_private(path: &str, data: &[u8]) -> Result<(), PlatformError> {
    let p = Path::new(path);
    let parent = p
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .ok_or_else(|| {
            PlatformError::Message(
                pick("Invalid save path.", "保存路径无效。", "保存先のパスが不正です。").into(),
            )
        })?;
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = parent.join(format!(".baleen-tmp-{pid}-{counter}-{nanos}"));
    let tmp_wide = wide_path(&tmp_path.to_string_lossy());
    let handle = unsafe {
        CreateFileW(
            tmp_wide.as_ptr(),
            GENERIC_WRITE,
            0,
            std::ptr::null(),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    if !handle_valid(handle) {
        return Err(PlatformError::Io(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32,
        )));
    }
    let mut offset = 0usize;
    let mut failed: Option<io::Error> = None;
    while offset < data.len() {
        let chunk = (data.len() - offset).min(u32::MAX as usize);
        let mut written = 0u32;
        let ok = unsafe {
            WriteFile(
                handle,
                data[offset..].as_ptr(),
                chunk as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || written == 0 {
            failed = Some(io::Error::from_raw_os_error(
                unsafe { GetLastError() } as i32,
            ));
            break;
        }
        offset += written as usize;
    }
    if failed.is_none() && unsafe { FlushFileBuffers(handle) } == 0 {
        failed = Some(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32,
        ));
    }
    unsafe { CloseHandle(handle) };
    if let Some(err) = failed {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(PlatformError::Io(err));
    }
    let dest_wide = wide_path(path);
    let moved = unsafe {
        MoveFileExW(
            tmp_wide.as_ptr(),
            dest_wide.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        let err = unsafe { GetLastError() };
        let _ = std::fs::remove_file(&tmp_path);
        return Err(PlatformError::Io(io::Error::from_raw_os_error(err as i32)));
    }
    Ok(())
}

pub fn realpath(path: &str) -> Option<String> {
    let canonical = std::fs::canonicalize(path).ok()?;
    let mut text = canonical.to_string_lossy().into_owned();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        text = format!(r"\\{rest}");
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        text = rest.to_string();
    }
    Some(text.replace('\\', "/"))
}

pub fn process_exists(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    let handle = unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32)
    };
    if !handle_valid(handle) {
        let err = unsafe { GetLastError() };
        return err == ERROR_ACCESS_DENIED;
    }
    let mut code = 0u32;
    let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
    unsafe { CloseHandle(handle) };
    ok != 0 && code == STILL_ACTIVE as u32
}

pub fn trash_dir() -> Result<PathBuf, PlatformError> {
    Err(PlatformError::Unsupported(
        "Recycle Bin path is not addressable as a single directory",
    ))
}

fn normalize_win_path(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

fn find_recycled(source: &str) -> Option<PathBuf> {
    let normalized_source = normalize_win_path(source);
    let drive = source
        .chars()
        .next()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or('C');
    let recycle_root = format!("{drive}:/$Recycle.Bin");
    let entries = std::fs::read_dir(&recycle_root).ok()?;
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let sid = entry.path();
        let Ok(items) = std::fs::read_dir(&sid) else {
            continue;
        };
        for item in items.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            if !name.starts_with("$I") {
                continue;
            }
            let Ok(bytes) = std::fs::read(item.path()) else {
                continue;
            };
            if bytes.len() < 24 {
                continue;
            }
            let utf16: Vec<u16> = bytes[24..]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&c| c != 0)
                .collect();
            let original = String::from_utf16_lossy(&utf16);
            if normalize_win_path(&original) != normalized_source {
                continue;
            }
            let suffix = &name[2..];
            let recycled = sid.join(format!("$R{suffix}"));
            if !recycled.exists() {
                continue;
            }
            let modified = item
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            match &best {
                Some((t, _)) if *t >= modified => {}
                _ => best = Some((modified, recycled)),
            }
        }
    }
    best.map(|(_, p)| p)
}

pub fn trash_item(path: &str) -> Result<PathBuf, PlatformError> {
    let wide = wide_path(path);
    let mut from: Vec<u16> = wide;
    if from.last().copied() != Some(0) {
        from.push(0);
    }
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    unsafe {
        CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
    }
    let result = unsafe { SHFileOperationW(&mut op) };
    if result != 0 || op.fAnyOperationsAborted != 0 {
        return Err(PlatformError::Message(pick(
            format!("Could not move the item to the Recycle Bin. ({result})"),
            format!("无法移到回收站。({result})"),
            format!("ゴミ箱に移動できませんでした。({result})"),
        )));
    }
    find_recycled(path).ok_or_else(|| {
        PlatformError::Message(
            pick(
                "Could not determine the destination in the Recycle Bin. Check it in File Explorer.",
                "无法获取回收站中的移动位置。请在文件资源管理器中确认。",
                "ゴミ箱内の移動先を取得できませんでした。エクスプローラーで確認してください。",
            )
            .into(),
        )
    })
}

pub fn restore_no_overwrite(from: &str, to: &str) -> Result<(), PlatformError> {
    let from_wide = wide_path(from);
    let to_wide = wide_path(to);
    let moved = unsafe { MoveFileExW(from_wide.as_ptr(), to_wide.as_ptr(), 0) };
    if moved == 0 {
        let err = unsafe { GetLastError() };
        return Err(PlatformError::Io(io::Error::from_raw_os_error(err as i32)));
    }
    Ok(())
}

pub fn set_background_priority(pid: i32, enable: bool) -> Result<(), PlatformError> {
    if pid <= 1 {
        return Err(PlatformError::Io(io::Error::from_raw_os_error(22)));
    }
    let handle = unsafe {
        OpenProcess(
            PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid as u32,
        )
    };
    if !handle_valid(handle) {
        return Err(PlatformError::Io(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32,
        )));
    }
    let priority = if enable {
        IDLE_PRIORITY_CLASS
    } else {
        NORMAL_PRIORITY_CLASS
    };
    let priority_ok = unsafe { SetPriorityClass(handle, priority) };
    let priority_err = unsafe { GetLastError() };
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if enable {
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED
        } else {
            0
        },
    };
    let info_ok = unsafe {
        SetProcessInformation(
            handle,
            ProcessPowerThrottling,
            &state as *const PROCESS_POWER_THROTTLING_STATE as *const c_void,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    };
    let info_err = unsafe { GetLastError() };
    unsafe { CloseHandle(handle) };
    if priority_ok == 0 {
        return Err(PlatformError::Io(io::Error::from_raw_os_error(
            priority_err as i32,
        )));
    }
    if info_ok == 0 {
        return Err(PlatformError::Io(io::Error::from_raw_os_error(
            info_err as i32,
        )));
    }
    Ok(())
}

pub fn is_background_priority(pid: i32) -> Result<bool, PlatformError> {
    let handle = unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32)
    };
    if !handle_valid(handle) {
        return Err(PlatformError::Message(
            pick(
                "Could not check the process state.",
                "无法确认进程状态。",
                "プロセスの状態を確認できませんでした。",
            )
            .into(),
        ));
    }
    let priority = unsafe { GetPriorityClass(handle) };
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: 0,
        StateMask: 0,
    };
    let size = std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
    let ok = unsafe {
        GetProcessInformation(
            handle,
            ProcessPowerThrottling,
            &mut state as *mut PROCESS_POWER_THROTTLING_STATE as *mut c_void,
            size,
        )
    };
    unsafe { CloseHandle(handle) };
    let eco = ok != 0
        && (state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED) != 0;
    Ok(priority == IDLE_PRIORITY_CLASS || eco)
}

struct EnumCtx {
    pid: u32,
    hwnd: HWND,
}

unsafe extern "system" fn enum_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam as *mut EnumCtx);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == ctx.pid && IsWindowVisible(hwnd) != 0 {
        ctx.hwnd = hwnd;
        return 0;
    }
    1
}

pub fn terminate_app(pid: i32) -> Result<(), PlatformError> {
    if pid <= 1 {
        return Err(PlatformError::Message(
            pick(
                "Could not identify the target app.",
                "无法确认目标应用程序。",
                "対象のアプリを確認できません。",
            )
            .into(),
        ));
    }
    let mut ctx = EnumCtx {
        pid: pid as u32,
        hwnd: std::ptr::null_mut(),
    };
    unsafe {
        EnumWindows(Some(enum_window_proc), &mut ctx as *mut EnumCtx as LPARAM);
    }
    if ctx.hwnd.is_null() {
        return Err(PlatformError::Message(
            pick(
                "Could not find the app window.",
                "未找到应用程序窗口。",
                "アプリのウィンドウが見つかりません。",
            )
            .into(),
        ));
    }
    let ok = unsafe { PostMessageW(ctx.hwnd, WM_CLOSE, 0, 0) };
    if ok == 0 {
        return Err(PlatformError::Message(
            pick(
                "Could not request a normal quit. Check the app's state.",
                "无法请求正常退出。请检查应用程序的状态。",
                "通常終了を依頼できません。アプリの状態を確認してください。",
            )
            .into(),
        ));
    }
    Ok(())
}

pub fn open_url(url: &str) -> Result<(), PlatformError> {
    let failed = || {
        PlatformError::Message(
            pick(
                "Could not open the URL.",
                "无法打开 URL。",
                "URL を開けませんでした。",
            )
            .into(),
        )
    };
    if url.is_empty() || url.contains('\0') {
        return Err(failed());
    }
    let operation: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let target: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result as isize) > 32 {
        Ok(())
    } else {
        Err(failed())
    }
}

pub fn reveal_in_file_manager(path: &str) -> Result<(), PlatformError> {
    let arg = format!("/select,{}", path.replace('/', "\\"));
    std::process::Command::new("explorer.exe")
        .arg(arg)
        .spawn()
        .map(|_| ())
        .map_err(|e| PlatformError::Io(e))
}

fn foreground_pid() -> Option<i32> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid > 0 {
            Some(pid as i32)
        } else {
            None
        }
    }
}

fn app_name_from_path(path: &str) -> String {
    let leaf = path.rsplit('/').next().unwrap_or(path);
    leaf.strip_suffix(".exe")
        .or_else(|| leaf.strip_suffix(".EXE"))
        .unwrap_or(leaf)
        .to_string()
}

fn is_system_exe(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.starts_with("c:/windows/system32/")
        || lower.starts_with("c:/windows/syswow64/")
        || lower.starts_with("c:/windows/explorer.exe")
}

pub fn running_apps() -> Vec<RunningAppInfo> {
    let front = foreground_pid();
    let (processes, _) = live::processes();
    let mut output = Vec::new();
    for proc_info in processes {
        let pid = proc_info.raw.pid;
        let path = proc_info.path;
        if pid <= 4 || is_system_exe(&path) {
            continue;
        }
        if !path.to_lowercase().ends_with(".exe") {
            continue;
        }
        output.push(RunningAppInfo {
            pid,
            name: app_name_from_path(&path),
            bundle_id: None,
            path: Some(path),
            activation_policy: 0,
            terminated: false,
            foreground: Some(pid) == front,
        });
    }
    output
}

pub fn frontmost_app() -> Option<RunningAppInfo> {
    let pid = foreground_pid()?;
    let path = live::process_path(pid);
    let name = path
        .as_deref()
        .map(app_name_from_path)
        .unwrap_or_else(|| format!("process {pid}"));
    Some(RunningAppInfo {
        pid,
        name,
        bundle_id: None,
        path,
        activation_policy: 0,
        terminated: false,
        foreground: true,
    })
}

pub fn app_icon_png_base64(_path: &str) -> Option<String> {
    None
}

pub fn spotlight_usage(_path: &str) -> SpotlightUsage {
    SpotlightUsage::default()
}

pub fn computer_model() -> String {
    std::env::var("PROCESSOR_IDENTIFIER")
        .unwrap_or_else(|_| pick("This PC", "这台电脑", "この PC").to_string())
}

pub fn computer_info() -> crate::ComputerInfo {
    let chip = std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_else(|_| "Windows".to_string());
    crate::ComputerInfo {
        model: computer_model(),
        chip,
    }
}

pub fn uttype_kind(_ext: &str) -> Option<UtTypeKind> {
    None
}

/// Post a Windows toast notification through the built-in notification API.
pub fn notify(title: &str, body: &str) -> Result<(), PlatformError> {
    let failed = || {
        PlatformError::Message(
            pick(
                "Could not send the notification.",
                "无法发送通知。",
                "通知を送れません。",
            )
            .into(),
        )
    };
    if title.is_empty() || body.is_empty() {
        return Err(failed());
    }
    let script = concat!(
        "$ErrorActionPreference = 'Stop'\n",
        "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null\n",
        "[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null\n",
        "$template = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02)\n",
        "$texts = $template.GetElementsByTagName('text')\n",
        "$texts.Item(0).AppendChild($template.CreateTextNode($env:BALEEN_TITLE)) | Out-Null\n",
        "$texts.Item(1).AppendChild($template.CreateTextNode($env:BALEEN_BODY)) | Out-Null\n",
        "$toast = [Windows.UI.Notifications.ToastNotification]::new($template)\n",
        "[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Baleen').Show($toast)\n"
    );
    let status = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            script,
        ])
        .env("BALEEN_TITLE", title)
        .env("BALEEN_BODY", body)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(PlatformError::Io)?;
    if status.success() {
        Ok(())
    } else {
        Err(failed())
    }
}
