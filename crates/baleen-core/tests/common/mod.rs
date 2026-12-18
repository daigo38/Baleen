#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use baleen_core::*;

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub struct TestTrash {
    pub directory: PathBuf,
}

impl Recycler for TestTrash {
    fn send(&self, path: &str) -> Result<String, Failure> {
        let next = self.directory.join(new_uuid());
        fs::rename(path, &next).map_err(|error| Failure::new(error.to_string()))?;
        Ok(next.to_string_lossy().into_owned())
    }
}

pub struct TempCase {
    pub root: PathBuf,
    pub folder: PathBuf,
    pub checkpoint: PathBuf,
}

impl TempCase {
    fn create(root: PathBuf) -> Self {
        let folder = root.join("sandbox");
        let checkpoint = root.join("recycle");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&checkpoint).unwrap();
        let resolved = physical_directory(root.to_str().unwrap()).unwrap();
        let root = PathBuf::from(resolved);
        let folder = root.join("sandbox");
        let checkpoint = root.join("recycle");
        Self {
            root,
            folder,
            checkpoint,
        }
    }

    pub fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        Self::create(std::env::temp_dir().join(format!(
            "Baleen-tests-{}-{nanos}-{n}",
            std::process::id()
        )))
    }

    pub fn new_in_home() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        Self::create(PathBuf::from(home()).join(format!(
            ".Baleen-tests-{}-{nanos}-{n}",
            std::process::id()
        )))
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.folder.join(relative)
    }

    pub fn root_path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    pub fn file(&self, relative: &str, bytes: usize) -> PathBuf {
        let path = self.folder.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, vec![b'>'; bytes]).unwrap();
        path
    }

    pub fn scan(&self) -> ScanResult {
        let mut settings = Settings::default();
        settings.folders = vec![self.folder.to_string_lossy().into_owned()];
        let mut scanner = StorageScanner::with_home(&self.folder.to_string_lossy(), false, epoch());
        scanner.run(&settings, false, &mut |_| {}).unwrap()
    }

    pub fn scan_profile(&self, settings: Settings) -> ScanResult {
        let mut scanner = StorageScanner::with_home(&self.folder.to_string_lossy(), false, epoch());
        scanner.run(&settings, true, &mut |_| {}).unwrap()
    }

    pub fn default_profile(&self) -> ScanResult {
        self.scan_profile(Settings::default())
    }

    pub fn setup_node(&self, name: &str) -> StorageItem {
        self.file(&format!("{name}/package.json"), 6144);
        self.file(&format!("{name}/pnpm-lock.yaml"), 6144);
        self.file(&format!("{name}/node_modules/.pnpm/a/file.txt"), 6144);
        self.scan()
            .items
            .into_iter()
            .find(|item| item.owner == name && item.kind == Kind::PNPM)
            .expect("node project item")
    }

    pub fn create_node_project(&self, name: &str, lock: Option<&str>) {
        self.file(&format!("{name}/package.json"), 6144);
        if let Some(lock) = lock {
            self.file(&format!("{name}/{lock}"), 6144);
        }
        self.file(&format!("{name}/node_modules/foo/index.js"), 6144);
    }

    pub fn service(&self) -> CleanupService {
        CleanupService::with_recycler(Box::new(TestTrash {
            directory: self.checkpoint.clone(),
        }))
    }

    pub fn path_string(&self, relative: &str) -> String {
        self.path(relative).to_string_lossy().into_owned()
    }
}

impl Drop for TempCase {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn path_exists(path: &str) -> bool {
    Path::new(path).exists()
}
