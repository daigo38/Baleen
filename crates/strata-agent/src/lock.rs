use std::fmt;
use std::path::Path;

#[derive(Debug)]
pub enum LockError {
    Held,
    Io(std::io::Error),
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockError::Held => write!(f, "lock is already held"),
            LockError::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for LockError {}

#[cfg(unix)]
mod imp {
    use super::LockError;
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    use std::path::Path;

    pub struct AgentLock {
        _file: File,
    }

    fn would_block(error: &io::Error) -> bool {
        matches!(
            error.raw_os_error(),
            Some(code) if code == libc::EWOULDBLOCK || code == libc::EAGAIN
        )
    }

    pub fn acquire(path: &Path) -> Result<AgentLock, LockError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
            .open(path)
            .map_err(LockError::Io)?;
        let locked = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if locked == 0 {
            return Ok(AgentLock { _file: file });
        }
        let error = io::Error::last_os_error();
        if would_block(&error) {
            Err(LockError::Held)
        } else {
            Err(LockError::Io(error))
        }
    }

    pub fn is_held(path: &Path) -> bool {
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
            would_block(&io::Error::last_os_error())
        }
    }
}

#[cfg(not(unix))]
mod imp {
    use super::LockError;
    use std::path::Path;
    use strata_platform::{exclusive_lock, ExclusiveLock, PlatformError};

    pub struct AgentLock {
        _lock: ExclusiveLock,
    }

    pub fn acquire(path: &Path) -> Result<AgentLock, LockError> {
        match exclusive_lock(&path.to_string_lossy()) {
            Ok(lock) => Ok(AgentLock { _lock: lock }),
            Err(PlatformError::WouldBlock) => Err(LockError::Held),
            Err(PlatformError::Io(error)) => Err(LockError::Io(error)),
            Err(error) => Err(LockError::Io(std::io::Error::other(error.to_string()))),
        }
    }

    pub fn is_held(path: &Path) -> bool {
        match exclusive_lock(&path.to_string_lossy()) {
            Ok(lock) => {
                drop(lock);
                false
            }
            Err(PlatformError::WouldBlock) => true,
            Err(_) => false,
        }
    }
}

pub use imp::AgentLock;

pub fn acquire_agent_lock(path: &Path) -> Result<AgentLock, LockError> {
    imp::acquire(path)
}

/// Returns true when another process holds an exclusive lock on `path`.
pub fn is_lock_held(path: &Path) -> bool {
    imp::is_held(path)
}

#[cfg(test)]
mod tests {
    use super::{acquire_agent_lock, is_lock_held, LockError};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "strata-agent-lock-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn acquires_and_reports_contention() {
        let dir = temp_dir("contention");
        let path = dir.join("agent.lock");
        assert!(!is_lock_held(&path));
        let lock = acquire_agent_lock(&path).expect("first lock");
        assert!(is_lock_held(&path));
        match acquire_agent_lock(&path) {
            Err(LockError::Held) => {}
            Ok(_) => panic!("second lock should be held"),
            Err(error) => panic!("unexpected lock error: {error}"),
        }
        drop(lock);
        assert!(!is_lock_held(&path));
        let second = acquire_agent_lock(&path).expect("lock after release");
        drop(second);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_gui_lock_is_not_held() {
        let dir = temp_dir("gui");
        let path = dir.join("gui.lock");
        assert!(!is_lock_held(&path));
        let gui = acquire_agent_lock(&path).expect("gui lock");
        assert!(is_lock_held(&path));
        drop(gui);
        assert!(!is_lock_held(&path));
        let _ = fs::remove_dir_all(&dir);
    }
}
