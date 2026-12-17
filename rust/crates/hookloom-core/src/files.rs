//! Crash-safe atomic file writes preserving file modes.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Atomically writes `content` to `path` via temp file + `sync_all` + rename,
/// preserving existing permissions or defaulting to owner-only (`0o600` on Unix).
pub fn atomic_write(path: &Path, content: &str) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let existing_meta = fs::metadata(path).ok();
    let basename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("hookloom");
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let temp = parent.join(format!(".{basename}.{pid}.{seq}.tmp"));

    let write_res = (|| -> std::io::Result<()> {
        let mut file = File::create(&temp)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = match &existing_meta {
                Some(meta) => meta.permissions(),
                None => fs::Permissions::from_mode(0o600),
            };
            fs::set_permissions(&temp, perms)?;
        }
        #[cfg(not(unix))]
        let _ = &existing_meta;
        fs::rename(&temp, path)?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&temp);
    }
    write_res
}
