//! Cross-platform exclusive directory creation lock.

use crate::error::HookloomError;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

/// Acquires an exclusive lock directory at `lock_dir`, runs `work`, and removes the lock directory afterwards.
pub fn with_lock<T>(lock_dir: &Path, work: impl FnOnce() -> T) -> Result<T, HookloomError> {
    if let Some(parent) = lock_dir.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::create_dir(lock_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            return Err(HookloomError::Locked(format!(
                "another hookloom holds this lock; if none is running, remove {}",
                lock_dir.display()
            )));
        }
        Err(err) => return Err(HookloomError::Io(err)),
    }
    struct Guard<'a>(&'a Path);
    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0);
        }
    }
    let _guard = Guard(lock_dir);
    Ok(work())
}
