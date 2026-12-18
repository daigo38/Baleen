use std::fs;
use std::path::PathBuf;
use baleen_platform::*;

fn temp_dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "baleen-platform-{name}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn identity_stat_and_directory_listing() {
    let dir = temp_dir("id");
    let file = dir.join("file.txt");
    fs::write(&file, b"hello").unwrap();
    let id = FileIdentity::from_path(file.to_str().unwrap()).unwrap();
    assert!(id.is_regular && !id.is_dir && !id.is_link);
    assert_eq!(id.uid, current_uid());
    let st = lstat_info(file.to_str().unwrap()).unwrap();
    assert_eq!(st.size, 5);
    assert_eq!(st.identity, id);
    assert_eq!(st.link_count, 1);
    let mut names = list_directory_names(dir.to_str().unwrap()).unwrap();
    names.sort();
    assert_eq!(names, vec!["file.txt".to_string()]);
    let resolved = realpath(dir.to_str().unwrap()).unwrap();
    assert_eq!(resolved, fs::canonicalize(&dir).unwrap().to_string_lossy());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn atomic_write_and_exclusive_lock() {
    let dir = temp_dir("lock");
    let target = dir.join("data.json");
    atomic_write_private(target.to_str().unwrap(), b"abc").unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"abc");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let lock_path = dir.join("scan.lock");
    let first = exclusive_lock(lock_path.to_str().unwrap()).unwrap();
    match exclusive_lock(lock_path.to_str().unwrap()) {
        Err(PlatformError::WouldBlock) => {}
        other => panic!("expected WouldBlock, got {:?}", other.err()),
    }
    drop(first);
    let second = exclusive_lock(lock_path.to_str().unwrap());
    assert!(second.is_ok());
    drop(second);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn live_memory_cpu_processes_and_volume() {
    let mem = memory_snapshot();
    assert!(mem.physical > 0);
    assert!(mem.page_size > 0);
    let ticks = cpu_ticks();
    assert!(!ticks.is_empty());
    let pid = std::process::id() as i32;
    let info = process_info(pid).expect("current process info");
    assert_eq!(info.pid, pid);
    assert_eq!(info.uid, current_uid());
    assert!(info.start > 0);
    let path = process_path(pid).unwrap();
    assert!(!path.is_empty());
    assert!(process_exists(pid));
    let cwd = process_cwd(pid).unwrap();
    assert!(!cwd.is_empty());
    let paths = process_open_paths().unwrap();
    assert!(!paths.is_empty());
    let (processes, skipped) = processes();
    assert!(skipped >= 0);
    assert!(processes.iter().any(|p| p.raw.pid == pid));
    let vol = volume_info("/").expect("root volume");
    assert_eq!(vol.root, "/");
    assert!(vol.total > 0);
    assert!(!vol.name.is_empty());
    let vol2 = volume_info(std::env::temp_dir().to_str().unwrap());
    assert!(vol2.is_some());
    let mut settings = SettingsProbe::default();
    settings.touch();
}

#[derive(Default)]
struct SettingsProbe;
impl SettingsProbe {
    fn touch(&mut self) {}
}

#[test]
fn computer_and_metadata_queries() {
    let info = computer_info();
    assert!(!info.model.is_empty());
    assert!(!info.chip.is_empty());
    let _ = computer_model();
    let _ = spotlight_usage("/Applications");
    assert_eq!(uttype_kind("png"), Some(UtTypeKind::Media));
    assert!(uttype_kind("xyzunknownbaleen").is_none());
    let _ = running_apps();
    let _ = frontmost_app();
}

#[test]
fn trash_and_restore_without_overwrite() {
    let dir = temp_dir("trash");
    let file = dir.join("baleen-platform-test-file.txt");
    fs::write(&file, b"payload").unwrap();
    let before = FileIdentity::from_path(file.to_str().unwrap()).unwrap();
    let trashed = trash_item(file.to_str().unwrap()).expect("trash item");
    assert!(!file.exists());
    assert!(trashed.exists());
    let restored = restore_no_overwrite(trashed.to_str().unwrap(), file.to_str().unwrap());
    assert!(restored.is_ok(), "restore failed: {:?}", restored.err());
    assert_eq!(FileIdentity::from_path(file.to_str().unwrap()).unwrap(), before);
    // A conflicting destination must not be overwritten.
    let other = dir.join("other.txt");
    fs::write(&other, b"other").unwrap();
    let trashed2 = trash_item(other.to_str().unwrap()).unwrap();
    fs::write(&other, b"keep").unwrap();
    assert!(restore_no_overwrite(trashed2.to_str().unwrap(), other.to_str().unwrap()).is_err());
    assert_eq!(fs::read(&other).unwrap(), b"keep");
    // Clean up the item left in the trash.
    let _ = fs::remove_file(&trashed2);
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(target_os = "macos")]
#[test]
fn app_icon_is_resized_to_64x64_png() {
    use base64::Engine;
    let mut candidates = Vec::new();
    if let Ok(entries) = fs::read_dir("/Applications") {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) == Some("app") {
                candidates.push(path);
            }
        }
    }
    let Some(app) = candidates.into_iter().next() else {
        return;
    };
    let url = app_icon_png_base64(app.to_str().unwrap()).expect("icon png");
    let encoded = url.strip_prefix("data:image/png;base64,").expect("data url");
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    assert_eq!((width, height), (64, 64));
    assert!(bytes.len() < 65_536);
}
