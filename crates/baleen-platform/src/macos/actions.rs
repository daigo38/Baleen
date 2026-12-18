use crate::i18n::pick;
use crate::{
    home_directory, CancelToken, ComputerInfo, ExclusiveLock, PlatformError, RunningAppInfo,
    SpotlightUsage, UtTypeKind, Walk, WalkStats,
};
use base64::Engine;
use objc2::encode::{Encode, Encoding};
use objc2::msg_send;
use objc2::rc::{autoreleasepool, Allocated, Retained};
use objc2::runtime::{AnyClass, NSObject};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

type CFStringRef = *const c_void;
type CFTypeRef = *const c_void;
type CFAllocatorRef = *const c_void;

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_CF_ABSOLUTE_TIME_INTERVAL_SINCE_1970: f64 = 978_307_200.0;

const RENAME_EXCL: u32 = 0x0000_0004;
const PRIO_DARWIN_PROCESS: c_int = 4;
const PRIO_DARWIN_BG: c_int = 0x1000;
const PROC_FLAG_EXT_DARWINBG: u32 = 0x0001_0000;
const O_RDWR: c_int = 2;
const O_CREAT: c_int = 0x0200;
const O_NOFOLLOW: c_int = 0x0100;
const O_CLOEXEC: c_int = 0x0100_0000;
const O_EXLOCK: c_int = 0x0020;
const O_NONBLOCK: c_int = 0x0004;
const O_EXCL: c_int = 0x0800;
const O_WRONLY: c_int = 1;
const EWOULDBLOCK: i32 = 35;
const EPERM: i32 = 1;

#[link(name = "Foundation", kind = "framework")]
extern "C" {}

#[link(name = "CoreFoundation", kind = "framework")]
#[link(name = "CoreServices", kind = "framework")]
#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn renamex_np(from: *const c_char, to: *const c_char, flags: u32) -> c_int;
    fn setpriority(which: c_int, who: u32, prio: c_int) -> c_int;

    fn CFStringCreateWithCString(
        alloc: CFAllocatorRef,
        s: *const c_char,
        encoding: u32,
    ) -> CFStringRef;
    fn CFStringGetLength(s: CFStringRef) -> isize;
    fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
    fn CFStringGetCString(
        s: CFStringRef,
        buffer: *mut c_char,
        buffer_size: isize,
        encoding: u32,
    ) -> u8;
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFDataGetTypeID() -> usize;
    fn CFDataGetLength(data: CFTypeRef) -> isize;
    fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
    fn CFDateGetTypeID() -> usize;
    fn CFDateGetAbsoluteTime(date: CFTypeRef) -> f64;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(num: CFTypeRef, the_type: i32, value_ptr: *mut c_void) -> u8;
    fn CFRelease(cf: CFTypeRef);

    fn MDItemCreate(allocator: CFAllocatorRef, path: CFStringRef) -> CFTypeRef;
    fn MDItemCopyAttribute(item: CFTypeRef, attribute: CFStringRef) -> CFTypeRef;

    fn UTTypeCreatePreferredIdentifierForTag(
        tag_class: CFStringRef,
        tag: CFStringRef,
        conforming_to: CFStringRef,
    ) -> CFStringRef;
    fn UTTypeConformsTo(ut: CFStringRef, conforms_to: CFStringRef) -> u8;
    fn UTTypeIsDynamic(ut: CFStringRef) -> u8;

    fn IORegistryEntryFromPath(main_port: u32, path: *const c_char) -> u32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: CFStringRef,
        allocator: CFAllocatorRef,
        options: u32,
    ) -> CFTypeRef;
    fn IOObjectRelease(object: u32) -> u32;

}

fn cf_string(s: &str) -> Option<CFStringRef> {
    let c = CString::new(s).ok()?;
    let ptr = unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), K_CF_STRING_ENCODING_UTF8) };
    if ptr.is_null() {
        None
    } else {
        Some(ptr)
    }
}

fn cf_to_string(cf: CFStringRef) -> Option<String> {
    if cf.is_null() {
        return None;
    }
    unsafe {
        let len = CFStringGetLength(cf);
        let max = CFStringGetMaximumSizeForEncoding(len, K_CF_STRING_ENCODING_UTF8);
        if max < 0 {
            return None;
        }
        let mut buf = vec![0u8; max as usize + 1];
        if CFStringGetCString(
            cf,
            buf.as_mut_ptr() as *mut c_char,
            buf.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
        ) == 0
        {
            return None;
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Some(String::from_utf8_lossy(&buf[..end]).into_owned())
    }
}

fn ns_string(s: &str) -> Option<Retained<NSObject>> {
    let c = CString::new(s).ok()?;
    let obj: Option<Retained<NSObject>> =
        unsafe { msg_send![objc2::class!(NSString), stringWithUTF8String: c.as_ptr()] };
    obj
}

fn ns_to_string(obj: &NSObject) -> Option<String> {
    let ptr: *const c_char = unsafe { msg_send![obj, UTF8String] };
    if ptr.is_null() {
        None
    } else {
        Some(
            unsafe { CStr::from_ptr(ptr) }
                .to_string_lossy()
                .into_owned(),
        )
    }
}

fn ns_url_from_path(path: &str) -> Option<Retained<NSObject>> {
    let s = ns_string(path)?;
    let url: Option<Retained<NSObject>> =
        unsafe { msg_send![objc2::class!(NSURL), fileURLWithPath: &*s] };
    url
}

fn url_path(url: &NSObject) -> Option<String> {
    let path: Option<Retained<NSObject>> = unsafe { msg_send![url, path] };
    path.and_then(|p| ns_to_string(&p))
}

pub(crate) fn display_name(path: &str) -> Option<String> {
    autoreleasepool(|_| unsafe {
        let ns = ns_string(path)?;
        let fm: Option<Retained<NSObject>> =
            msg_send![objc2::class!(NSFileManager), defaultManager];
        let fm = fm?;
        let name: Option<Retained<NSObject>> =
            msg_send![&*fm, displayNameAtPath: &*ns];
        name.and_then(|n| ns_to_string(&n))
    })
}

// ---- Trash / restore ----

pub fn trash_item(path: &str) -> Result<PathBuf, PlatformError> {
    autoreleasepool(|_| unsafe {
        let url = ns_url_from_path(path).ok_or_else(|| {
            PlatformError::Message(
                pick(
                    "Could not open the item to move to the Trash.",
                    "无法打开要移到废纸篓的项目。",
                    "ゴミ箱へ移動する項目を開けませんでした。",
                )
                .into(),
            )
        })?;
        let fm: Retained<NSObject> = msg_send![objc2::class!(NSFileManager), defaultManager];
        let mut result: Option<Retained<NSObject>> = None;
        let res: Result<(), Retained<NSObject>> = msg_send![
            &*fm,
            trashItemAtURL: &*url,
            resultingItemURL: Some(&mut result),
            error: _
        ];
        match res {
            Ok(()) => {
                let target = result.and_then(|u| url_path(&u)).ok_or_else(|| {
                    PlatformError::Message(
                        pick(
                            "Could not determine the destination in the Trash. Check it in Finder.",
                            "无法获取废纸篓中的移动位置。请在访达中确认。",
                            "ゴミ箱内の移動先を取得できませんでした。Finder で確認してください。",
                        )
                        .into(),
                    )
                })?;
                Ok(PathBuf::from(target))
            }
            Err(err) => {
                let message = {
                    let desc: Option<Retained<NSObject>> =
                        msg_send![&*err, localizedDescription];
                    desc.and_then(|d| ns_to_string(&d)).unwrap_or_else(|| {
                        pick(
                            "Could not move the item to the Trash.",
                            "无法移到废纸篓。",
                            "ゴミ箱に移動できませんでした。",
                        )
                        .to_string()
                    })
                };
                Err(PlatformError::Message(message))
            }
        }
    })
}

pub fn restore_no_overwrite(from: &str, to: &str) -> Result<(), PlatformError> {
    let from_c = CString::new(from).map_err(|_| {
        PlatformError::Message(
            pick("Invalid source path.", "源路径无效。", "移動元のパスが不正です。").into(),
        )
    })?;
    let to_c = CString::new(to).map_err(|_| {
        PlatformError::Message(
            pick("Invalid destination path.", "目标路径无效。", "移動先のパスが不正です。").into(),
        )
    })?;
    let rc = unsafe { renamex_np(from_c.as_ptr(), to_c.as_ptr(), RENAME_EXCL) };
    if rc == 0 {
        Ok(())
    } else {
        Err(PlatformError::Io(io::Error::last_os_error()))
    }
}

pub fn trash_dir() -> Result<PathBuf, PlatformError> {
    Ok(PathBuf::from(home_directory()).join(".Trash"))
}

// ---- Process priority / lifecycle ----

pub fn set_background_priority(pid: i32, enable: bool) -> Result<(), PlatformError> {
    if pid <= 1 {
        return Err(PlatformError::Io(io::Error::from_raw_os_error(22)));
    }
    let prio = if enable { PRIO_DARWIN_BG } else { 0 };
    let rc = unsafe { setpriority(PRIO_DARWIN_PROCESS, pid as u32, prio) };
    if rc == 0 {
        Ok(())
    } else {
        Err(PlatformError::Io(io::Error::last_os_error()))
    }
}

pub fn is_background_priority(pid: i32) -> Result<bool, PlatformError> {
    match super::live::bsd_flags(pid) {
        Some(flags) => Ok((flags & PROC_FLAG_EXT_DARWINBG) != 0),
        None => Err(PlatformError::Message(
            pick(
                "Could not check the process state.",
                "无法确认进程状态。",
                "プロセスの状態を確認できませんでした。",
            )
            .into(),
        )),
    }
}

pub fn process_exists(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    let rc = unsafe { libc::kill(pid, 0) };
    if rc == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() == Some(EPERM)
}

// ---- Applications / Finder / Spotlight ----

/// Load AppKit only when an AppKit class is actually needed, so CLI startup stays minimal.
fn appkit_class(name: &CStr) -> Option<&'static AnyClass> {
    static LOADED: OnceLock<()> = OnceLock::new();
    LOADED.get_or_init(|| unsafe {
        let path = b"/System/Library/Frameworks/AppKit.framework/AppKit\0";
        let _ = libc::dlopen(
            path.as_ptr() as *const c_char,
            libc::RTLD_LAZY | libc::RTLD_LOCAL,
        );
    });
    AnyClass::get(name)
}

fn running_app_from(obj: &NSObject, front_pid: Option<i32>) -> Option<RunningAppInfo> {
    unsafe {
        let pid: i32 = msg_send![obj, processIdentifier];
        if pid <= 0 {
            return None;
        }
        let name: Option<Retained<NSObject>> = msg_send![obj, localizedName];
        let bundle_id: Option<Retained<NSObject>> = msg_send![obj, bundleIdentifier];
        let bundle_url: Option<Retained<NSObject>> = msg_send![obj, bundleURL];
        let path = bundle_url.and_then(|u| url_path(&u));
        let policy: isize = msg_send![obj, activationPolicy];
        let terminated: bool = msg_send![obj, isTerminated];
        let name = name
            .and_then(|n| ns_to_string(&n))
            .or_else(|| {
                bundle_id.as_ref().and_then(|b| ns_to_string(b))
            })
            .or_else(|| path.as_ref().map(|p| {
                p.trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or(p)
                    .trim_end_matches(".app")
                    .to_string()
            }))
            .unwrap_or_default();
        Some(RunningAppInfo {
            pid,
            name,
            bundle_id: bundle_id.and_then(|b| ns_to_string(&b)),
            path,
            activation_policy: policy as i32,
            terminated,
            foreground: Some(pid) == front_pid,
        })
    }
}

fn frontmost_pid(ws: &NSObject) -> Option<i32> {
    unsafe {
        let app: Option<Retained<NSObject>> = msg_send![ws, frontmostApplication];
        app.map(|a| {
            let pid: i32 = msg_send![&*a, processIdentifier];
            pid
        })
        .filter(|&pid| pid > 0)
    }
}

pub fn running_apps() -> Vec<RunningAppInfo> {
    autoreleasepool(|_| unsafe {
        let Some(workspace_class) = appkit_class(c"NSWorkspace") else {
            return Vec::new();
        };
        let ws: Option<Retained<NSObject>> =
            msg_send![workspace_class, sharedWorkspace];
        let Some(ws) = ws else {
            return Vec::new();
        };
        let front = frontmost_pid(&ws);
        let Some(apps): Option<Retained<NSObject>> = msg_send![&*ws, runningApplications] else {
            return Vec::new();
        };
        let count: usize = msg_send![&*apps, count];
        let mut output = Vec::with_capacity(count);
        for i in 0..count {
            let app: Option<Retained<NSObject>> =
                msg_send![&*apps, objectAtIndex: i];
            if let Some(app) = app {
                if let Some(info) = running_app_from(&app, front) {
                    output.push(info);
                }
            }
        }
        output
    })
}

pub fn frontmost_app() -> Option<RunningAppInfo> {
    autoreleasepool(|_| unsafe {
        let workspace_class = appkit_class(c"NSWorkspace")?;
        let ws: Option<Retained<NSObject>> =
            msg_send![workspace_class, sharedWorkspace];
        let ws = ws?;
        let front_pid = frontmost_pid(&ws);
        let app: Option<Retained<NSObject>> = msg_send![&*ws, frontmostApplication];
        let app = app?;
        running_app_from(&app, front_pid)
    })
}

pub fn terminate_app(pid: i32) -> Result<(), PlatformError> {
    autoreleasepool(|_| unsafe {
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
        let Some(application_class) = appkit_class(c"NSRunningApplication") else {
            return Err(PlatformError::Message(
                pick("App not found.", "未找到应用程序。", "アプリが見つかりません。").into(),
            ));
        };
        let app: Option<Retained<NSObject>> = msg_send![
            application_class,
            runningApplicationWithProcessIdentifier: pid
        ];
        let Some(app) = app else {
            return Err(PlatformError::Message(
                pick("App not found.", "未找到应用程序。", "アプリが見つかりません。").into(),
            ));
        };
        let ok: bool = msg_send![&*app, terminate];
        if ok {
            Ok(())
        } else {
            Err(PlatformError::Message(
                pick(
                    "Could not request a normal quit. Check the app's state.",
                    "无法请求正常退出。请检查应用程序的状态。",
                    "通常終了を依頼できません。アプリの状態を確認してください。",
                )
                .into(),
            ))
        }
    })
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
    if url.is_empty() || url.as_bytes().contains(&0) {
        return Err(failed());
    }
    let status = std::process::Command::new("/usr/bin/open")
        .arg(url)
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

pub fn reveal_in_file_manager(path: &str) -> Result<(), PlatformError> {
    autoreleasepool(|_| unsafe {
        let failed = || {
            PlatformError::Message(
                pick(
                    "Could not open the folder.",
                    "无法打开文件夹。",
                    "フォルダを開けませんでした。",
                )
                .into(),
            )
        };
        let url = ns_url_from_path(path).ok_or_else(failed)?;
        let Some(workspace_class) = appkit_class(c"NSWorkspace") else {
            return Err(failed());
        };
        let ws: Retained<NSObject> = msg_send![workspace_class, sharedWorkspace];
        let array: Option<Retained<NSObject>> =
            msg_send![objc2::class!(NSArray), arrayWithObject: &*url];
        let Some(array) = array else {
            return Err(failed());
        };
        let _: () = msg_send![&*ws, activateFileViewerSelecting: &*array];
        Ok(())
    })
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

unsafe impl Encode for CGPoint {
    const ENCODING: Encoding = Encoding::Struct(
        "CGPoint",
        &[f64::ENCODING, f64::ENCODING],
    );
}

unsafe impl Encode for CGSize {
    const ENCODING: Encoding = Encoding::Struct(
        "CGSize",
        &[f64::ENCODING, f64::ENCODING],
    );
}

unsafe impl Encode for CGRect {
    const ENCODING: Encoding = Encoding::Struct(
        "CGRect",
        &[CGPoint::ENCODING, CGSize::ENCODING],
    );
}

/// Render an application or computer icon as a small 64x64 PNG data URL.
pub fn app_icon_png_base64(path: &str) -> Option<String> {
    autoreleasepool(|_| unsafe {
        let ns_path = ns_string(path)?;
        let workspace_class = appkit_class(c"NSWorkspace")?;
        let bitmap_class = appkit_class(c"NSBitmapImageRep")?;
        let graphics_class = appkit_class(c"NSGraphicsContext")?;
        let ws: Option<Retained<NSObject>> =
            msg_send![workspace_class, sharedWorkspace];
        let ws = ws?;
        let icon: Option<Retained<NSObject>> =
            msg_send![&*ws, iconForFile: &*ns_path];
        let icon = icon?;
        let color_space = ns_string("NSDeviceRGBColorSpace")?;
        let rep: Allocated<NSObject> = msg_send![bitmap_class, alloc];
        let planes: *mut *mut u8 = std::ptr::null_mut();
        let rep: Option<Retained<NSObject>> = msg_send![
            rep,
            initWithBitmapDataPlanes: planes,
            pixelsWide: 64isize,
            pixelsHigh: 64isize,
            bitsPerSample: 8isize,
            samplesPerPixel: 4isize,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: &*color_space,
            bytesPerRow: 0isize,
            bitsPerPixel: 0isize
        ];
        let rep = rep?;
        let ctx: Option<Retained<NSObject>> = msg_send![
            graphics_class,
            graphicsContextWithBitmapImageRep: &*rep
        ];
        let ctx = ctx?;
        let _: () = msg_send![graphics_class, saveGraphicsState];
        let _: () = msg_send![
            graphics_class,
            setCurrentContext: &*ctx
        ];
        let _: () = msg_send![&*ctx, setImageInterpolation: 3isize];
        let rect = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: 64.0,
                height: 64.0,
            },
        };
        let zero = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: 0.0,
                height: 0.0,
            },
        };
        let _: () = msg_send![
            &*icon,
            drawInRect: rect,
            fromRect: zero,
            operation: 1isize,
            fraction: 1.0f64
        ];
        let _: () = msg_send![graphics_class, restoreGraphicsState];
        let props: Retained<NSObject> = msg_send![objc2::class!(NSDictionary), dictionary];
        let png: Option<Retained<NSObject>> =
            msg_send![&*rep, representationUsingType: 4isize, properties: &*props];
        let png = png?;
        let bytes: *const c_void = msg_send![&*png, bytes];
        let length: usize = msg_send![&*png, length];
        if bytes.is_null() || length == 0 {
            return None;
        }
        let data = std::slice::from_raw_parts(bytes as *const u8, length);
        let encoded = base64::engine::general_purpose::STANDARD.encode(data);
        Some(format!("data:image/png;base64,{encoded}"))
    })
}

pub fn spotlight_usage(path: &str) -> SpotlightUsage {
    let mut usage = SpotlightUsage::default();
    let Some(path_cf) = cf_string(path) else {
        return usage;
    };
    let item = unsafe { MDItemCreate(std::ptr::null(), path_cf) };
    unsafe { CFRelease(path_cf) };
    if item.is_null() {
        return usage;
    }
    unsafe {
        if let Some(attr) = cf_string("kMDItemLastUsedDate") {
            let value = MDItemCopyAttribute(item, attr);
            CFRelease(attr);
            if !value.is_null() {
                if CFGetTypeID(value) == CFDateGetTypeID() {
                    let sec = CFDateGetAbsoluteTime(value) + K_CF_ABSOLUTE_TIME_INTERVAL_SINCE_1970;
                    if sec > 0.0 {
                        usage.last_used = Some(sec as i64);
                    }
                }
                CFRelease(value);
            }
        }
        if let Some(attr) = cf_string("kMDItemUseCount") {
            let value = MDItemCopyAttribute(item, attr);
            CFRelease(attr);
            if !value.is_null() {
                if CFGetTypeID(value) == CFNumberGetTypeID() {
                    let mut count: i64 = 0;
                    if CFNumberGetValue(
                        value,
                        4, // kCFNumberSInt64Type
                        &mut count as *mut i64 as *mut c_void,
                    ) != 0
                    {
                        usage.use_count = Some(count as i32);
                    }
                }
                CFRelease(value);
            }
        }
        CFRelease(item);
    }
    usage
}

pub fn computer_model() -> String {
    unsafe {
        let path = b"IODeviceTree:/product\0";
        let device = IORegistryEntryFromPath(0, path.as_ptr() as *const c_char);
        if device != 0 {
            if let Some(key) = cf_string("product-name") {
                let prop = IORegistryEntryCreateCFProperty(device, key, std::ptr::null(), 0);
                CFRelease(key);
                if !prop.is_null() {
                    let type_id = CFGetTypeID(prop);
                    let mut name: Option<String> = None;
                    if type_id == CFDataGetTypeID() {
                        let len = CFDataGetLength(prop).max(0) as usize;
                        let ptr = CFDataGetBytePtr(prop);
                        if !ptr.is_null() && len > 0 {
                            let bytes = std::slice::from_raw_parts(ptr, len);
                            let end = bytes.iter().position(|&b| b == 0).unwrap_or(len);
                            name = Some(String::from_utf8_lossy(&bytes[..end]).into_owned());
                        }
                    } else if type_id == CFStringGetTypeID() {
                        name = cf_to_string(prop as CFStringRef);
                    }
                    CFRelease(prop);
                    if let Some(full) = name {
                        let model = full.split(" (").next().unwrap_or(&full).to_string();
                        if !model.is_empty() {
                            IOObjectRelease(device);
                            return model;
                        }
                    }
                }
            }
            IOObjectRelease(device);
        }
        // Fallback to hw.model, mapping the identifier to a family label like the Swift app.
        if let Some(id) = super::live::sysctl_string("hw.model") {
            for family in [
                "MacBook Pro",
                "MacBook Air",
                "MacBook",
                "iMac Pro",
                "iMac",
                "Mac mini",
                "Mac Pro",
                "Mac Studio",
            ] {
                let compact = family.replace(' ', "");
                if id.starts_with(&compact) {
                    return family.to_string();
                }
            }
        }
        pick("This Mac", "这台 Mac", "この Mac").to_string()
    }
}

pub fn computer_info() -> ComputerInfo {
    let chip = super::live::sysctl_string("machdep.cpu.brand_string")
        .unwrap_or_else(|| "Mac".to_string());
    ComputerInfo {
        model: computer_model(),
        chip,
    }
}

pub fn uttype_kind(ext: &str) -> Option<UtTypeKind> {
    let bytes = ext.as_bytes();
    if bytes.is_empty() || bytes.len() > 16 {
        return None;
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric())
    {
        return None;
    }
    let tag_class = cf_string("public.filename-extension")?;
    let tag = cf_string(ext)?;
    let ut = unsafe {
        UTTypeCreatePreferredIdentifierForTag(tag_class, tag, std::ptr::null())
    };
    unsafe {
        CFRelease(tag);
        CFRelease(tag_class);
    }
    if ut.is_null() {
        return None;
    }
    let dynamic = unsafe { UTTypeIsDynamic(ut) } != 0
        || cf_to_string(ut)
            .map(|s| s.starts_with("dyn."))
            .unwrap_or(true);
    if dynamic {
        unsafe { CFRelease(ut) };
        return None;
    }
    let conforms = |target: &str| -> bool {
        if let Some(t) = cf_string(target) {
            let ok = unsafe { UTTypeConformsTo(ut, t) } != 0;
            unsafe { CFRelease(t) };
            ok
        } else {
            false
        }
    };
    let kind = if conforms("public.image") || conforms("public.audiovisual-content") {
        Some(UtTypeKind::Media)
    } else if conforms("public.font") {
        Some(UtTypeKind::Font)
    } else if conforms("public.source-code") || conforms("public.script") {
        Some(UtTypeKind::Code)
    } else if conforms("public.property-list") || conforms("com.apple.property-list") {
        Some(UtTypeKind::Config)
    } else if conforms("public.json") || conforms("public.xml") {
        Some(UtTypeKind::Structured)
    } else if conforms("public.database") {
        Some(UtTypeKind::Database)
    } else if conforms("public.text")
        || conforms("public.spreadsheet")
        || conforms("public.presentation")
        || conforms("com.adobe.pdf")
    {
        Some(UtTypeKind::Documents)
    } else if conforms("public.archive") || conforms("public.disk-image") {
        Some(UtTypeKind::Archives)
    } else if conforms("public.executable") {
        Some(UtTypeKind::Executable)
    } else {
        None
    };
    unsafe { CFRelease(ut) };
    kind
}

// ---- Locking / atomic writes / paths ----

pub fn exclusive_lock(path: &str) -> Result<ExclusiveLock, PlatformError> {
    let c = CString::new(path).map_err(|_| {
        PlatformError::Message(
            pick(
                "Could not determine the lock location.",
                "无法确认锁文件的保存位置。",
                "ロックの保存先を確認できません。",
            )
            .into(),
        )
    })?;
    let fd = unsafe {
        libc::open(
            c.as_ptr(),
            O_RDWR | O_CREAT | O_NOFOLLOW | O_CLOEXEC | O_EXLOCK | O_NONBLOCK,
            0o600 as c_int,
        )
    };
    if fd < 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(EWOULDBLOCK) {
            return Err(PlatformError::WouldBlock);
        }
        return Err(PlatformError::Io(err));
    }
    Ok(ExclusiveLock { fd })
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn atomic_write_private(path: &str, data: &[u8]) -> Result<(), PlatformError> {
    let p = std::path::Path::new(path);
    let invalid_path = || {
        PlatformError::Message(
            pick(
                "Invalid save path.",
                "保存路径无效。",
                "保存先のパスが不正です。",
            )
            .into(),
        )
    };
    let parent = p
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .ok_or_else(invalid_path)?;
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = parent.join(format!(".baleen-tmp-{pid}-{counter}-{nanos}"));
    let tmp_c = CString::new(tmp_path.to_string_lossy().as_bytes()).map_err(|_| invalid_path())?;
    let fd = unsafe {
        libc::open(
            tmp_c.as_ptr(),
            O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC,
            0o600 as c_int,
        )
    };
    if fd < 0 {
        return Err(PlatformError::Io(io::Error::last_os_error()));
    }
    let mut written = 0usize;
    let mut failed: Option<io::Error> = None;
    while written < data.len() {
        let n = unsafe {
            libc::write(
                fd,
                data[written..].as_ptr() as *const c_void,
                data.len() - written,
            )
        };
        if n < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            failed = Some(err);
            break;
        }
        if n == 0 {
            failed = Some(io::Error::new(io::ErrorKind::WriteZero, "short write"));
            break;
        }
        written += n as usize;
    }
    if failed.is_none() {
        let rc = unsafe { libc::fsync(fd) };
        if rc != 0 {
            failed = Some(io::Error::last_os_error());
        }
    }
    unsafe { libc::close(fd) };
    if let Some(err) = failed {
        unsafe { libc::unlink(tmp_c.as_ptr()) };
        return Err(PlatformError::Io(err));
    }
    let dest_c = CString::new(path).map_err(|_| invalid_path())?;
    let rc = unsafe { libc::rename(tmp_c.as_ptr(), dest_c.as_ptr()) };
    if rc != 0 {
        let err = io::Error::last_os_error();
        unsafe { libc::unlink(tmp_c.as_ptr()) };
        return Err(PlatformError::Io(err));
    }
    Ok(())
}

pub fn realpath(path: &str) -> Option<String> {
    let c = CString::new(path).ok()?;
    let ptr = unsafe { libc::realpath(c.as_ptr(), std::ptr::null_mut()) };
    if ptr.is_null() {
        return None;
    }
    let s = unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned();
    unsafe { libc::free(ptr as *mut c_void) };
    Some(s)
}

pub fn current_uid() -> u32 {
    unsafe { libc::getuid() }
}

/// Post a user notification through Notification Center using the system script runner.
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
    if title.is_empty()
        || body.is_empty()
        || title.as_bytes().contains(&0)
        || body.as_bytes().contains(&0)
    {
        return Err(failed());
    }
    let script = "on run argv\n display notification (item 2 of argv) with title (item 1 of argv)\nend run";
    let status = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .arg(title)
        .arg(body)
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

// used by cleanup verification later; keeps this module self-contained
#[allow(dead_code)]
pub(crate) fn walk_stats_once(path: &str, now: i64) -> Option<WalkStats> {
    let mut walk = Walk::new_shared(now, CancelToken::new());
    walk.walk(path, 0, false, &mut |_, _, _| {});
    Some(walk.stats(0))
}

#[allow(dead_code)]
fn _keep_imports(_: Arc<()>) {}
