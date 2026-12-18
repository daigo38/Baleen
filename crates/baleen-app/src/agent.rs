use crate::app::App;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

pub(crate) fn ensure_state_dir(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let _ = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path);
    }
    #[cfg(not(unix))]
    {
        let _ = std::fs::create_dir_all(path);
    }
}

#[cfg(unix)]
pub(crate) fn acquire_lock_file(path: &Path) -> Option<std::fs::File> {
    use std::fs::OpenOptions;
    use std::io;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;

    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let locked = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if locked == 0 {
        Some(file)
    } else {
        let _ = io::Error::last_os_error();
        None
    }
}

#[cfg(not(unix))]
pub(crate) fn acquire_lock_file(_path: &Path) -> Option<std::fs::File> {
    None
}

pub(crate) fn lock_is_held(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::fs::OpenOptions;
        use std::io;
        use std::os::unix::fs::OpenOptionsExt;
        use std::os::unix::io::AsRawFd;

        let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
            .open(path)
        else {
            return false;
        };
        let fd = file.as_raw_fd();
        let locked = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
        if locked == 0 {
            unsafe {
                libc::flock(fd, libc::LOCK_UN);
            }
            false
        } else {
            matches!(
                io::Error::last_os_error().raw_os_error(),
                Some(code) if code == libc::EWOULDBLOCK || code == libc::EAGAIN
            )
        }
    }
    #[cfg(not(unix))]
    {
        match baleen_platform::exclusive_lock(&path.to_string_lossy()) {
            Ok(lock) => {
                drop(lock);
                false
            }
            Err(baleen_platform::PlatformError::WouldBlock) => true,
            Err(_) => false,
        }
    }
}

impl App {
    pub(crate) fn agent_running(&self) -> bool {
        if self.testing {
            return false;
        }
        lock_is_held(&Path::new(&self.store.root).join("state/agent.lock"))
    }

    pub(crate) fn ensure_agent_running(&self) -> bool {
        if self.testing {
            return false;
        }
        let state_dir = Path::new(&self.store.root).join("state");
        let lock_path = state_dir.join("agent.lock");
        if lock_is_held(&lock_path) {
            return true;
        }
        if !(self.settings.menu || self.rules.iter().any(|rule| rule.enabled)) {
            return false;
        }
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let Some(dir) = exe.parent() else {
            return false;
        };
        let agent_path = dir.join(if cfg!(target_os = "windows") {
            "baleen-agent.exe"
        } else {
            "baleen-agent"
        });
        if !agent_path.is_file() {
            return false;
        }
        let mut command = Command::new(&agent_path);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let Ok(mut child) = command.spawn() else {
            return false;
        };
        for _ in 0..50 {
            if lock_is_held(&lock_path) {
                return true;
            }
            if let Ok(Some(_)) = child.try_wait() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }
}
