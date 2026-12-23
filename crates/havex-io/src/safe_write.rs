//! Three-layer safe file write protection:
//! 1. External modification conflict detection (`len` + `mtime` + SHA-256)
//! 2. Rolling backup retention (default 5 newest versions per source file)
//! 3. Atomic write (sibling temp file + `flush` + `sync_all` + rename)

use crate::error::IoError;
use crate::project_io::compute_file_sha256;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Default number of rolling backup versions retained per source file.
pub const DEFAULT_MAX_BACKUPS: usize = 5;

static WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Disk fingerprint captured when a file is loaded or saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFingerprint {
    pub len: u64,
    pub modified_unix_nanos: Option<u128>,
    pub sha256: String,
}

/// Configuration for three-layer safe file writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafeWriteOptions {
    /// Backup directory (e.g. `<project_root>/.havex/backups`). `None` skips rolling backups.
    pub backup_dir: Option<PathBuf>,
    /// Maximum number of rolling backups retained per source file (default: 5).
    pub max_backups: usize,
    /// Expected disk fingerprint from last load/save; mismatch triggers `ExternalModificationConflict`.
    pub expected_fingerprint: Option<FileFingerprint>,
}

impl Default for SafeWriteOptions {
    fn default() -> Self {
        Self {
            backup_dir: None,
            max_backups: DEFAULT_MAX_BACKUPS,
            expected_fingerprint: None,
        }
    }
}

/// Compute the current on-disk fingerprint (`len`, `modified_unix_nanos`, and `sha256`) of `path`.
pub fn compute_file_fingerprint(path: &Path) -> Result<FileFingerprint, IoError> {
    let meta = fs::metadata(path)?;
    let len = meta.len();
    let modified_unix_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos());
    let sha256 = compute_file_sha256(path)?;
    Ok(FileFingerprint {
        len,
        modified_unix_nanos,
        sha256,
    })
}

/// Write `bytes` to `target_path` with conflict detection, rolling backups, and atomic rename.
pub fn safe_write_bytes_with_backup(
    target_path: &Path,
    bytes: &[u8],
    options: &SafeWriteOptions,
) -> Result<FileFingerprint, IoError> {
    let target_exists = target_path.exists();

    // Layer 1: External modification conflict detection.
    if let Some(expected) = &options.expected_fingerprint {
        if !target_exists {
            return Err(IoError::ExternalModificationConflict {
                path: target_path.to_path_buf(),
            });
        }
        let actual = compute_file_fingerprint(target_path)?;
        if actual != *expected {
            return Err(IoError::ExternalModificationConflict {
                path: target_path.to_path_buf(),
            });
        }
    }

    // Layer 2: Rolling backup in `backup_dir` (created on-demand).
    if target_exists {
        if let Some(backup_dir) = &options.backup_dir {
            if options.max_backups > 0 {
                create_and_prune_backup(target_path, backup_dir, options.max_backups)?;
            }
        }
    }

    // Layer 3: Atomic write (sibling temp file -> flush + sync_all -> rename).
    write_bytes_atomic_sibling(target_path, bytes)?;
    compute_file_fingerprint(target_path)
}

/// Atomic byte write via sibling temp file (`.<filename>.<pid>.<seq>.tmp`) + `sync_all` + rename.
pub(crate) fn write_bytes_atomic_sibling(target_path: &Path, bytes: &[u8]) -> Result<(), IoError> {
    if let Some(parent) = target_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let tmp_path = build_sibling_temp_path(target_path);
    let write_res = (|| -> Result<(), IoError> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, target_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(IoError::Io(err));
    }

    Ok(())
}

pub(crate) fn build_sibling_temp_path(target_path: &Path) -> PathBuf {
    let pid = std::process::id();
    let seq = WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = target_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let tmp_name = format!(".{file_name}.{pid}.{seq}.tmp");
    match target_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    }
}

fn create_and_prune_backup(
    target_path: &Path,
    backup_dir: &Path,
    max_backups: usize,
) -> Result<(), IoError> {
    fs::create_dir_all(backup_dir)?;

    let stem = target_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let ext = target_path
        .extension()
        .map(|s| s.to_string_lossy().into_owned());

    let stamp = format_utc_timestamp(SystemTime::now());
    let seq = WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let backup_name = match &ext {
        Some(e) if !e.is_empty() => format!("{stem}_{stamp}_{seq:06}.{e}"),
        _ => format!("{stem}_{stamp}_{seq:06}"),
    };
    let backup_path = backup_dir.join(backup_name);
    fs::copy(target_path, &backup_path)?;

    let prefix = format!("{stem}_");
    let mut matching: Vec<(String, PathBuf)> = Vec::new();
    for entry in fs::read_dir(backup_dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name_os) = path.file_name() else {
            continue;
        };
        let name = name_os.to_string_lossy().into_owned();
        if !is_backup_match(&name, &prefix, ext.as_deref()) {
            continue;
        }
        matching.push((name, path));
    }

    matching.sort_by(|a, b| a.0.cmp(&b.0));
    if matching.len() > max_backups {
        let remove_count = matching.len() - max_backups;
        for (_, old_path) in matching.into_iter().take(remove_count) {
            let _ = fs::remove_file(old_path);
        }
    }

    Ok(())
}

fn is_backup_match(file_name: &str, stem_prefix: &str, expected_ext: Option<&str>) -> bool {
    let Some(rest) = file_name.strip_prefix(stem_prefix) else {
        return false;
    };
    let body = match expected_ext {
        Some(ext) if !ext.is_empty() => {
            let suffix = format!(".{ext}");
            let Some(stripped) = rest.strip_suffix(&suffix) else {
                return false;
            };
            stripped
        }
        _ => rest,
    };
    // Require `YYYYMMDD_HHMMSS` prefix so `<stem>` backups never prune `<stem>_other` backups.
    let bytes = body.as_bytes();
    bytes.len() >= 15
        && bytes[0..8].iter().all(u8::is_ascii_digit)
        && bytes[8] == b'_'
        && bytes[9..15].iter().all(u8::is_ascii_digit)
}

/// Format a `SystemTime` as `YYYYMMDD_HHMMSS` in UTC without external date crates.
fn format_utc_timestamp(now: SystemTime) -> String {
    let secs = now
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let hour = sod / 3_600;
    let minute = (sod % 3_600) / 60;
    let second = sod % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}{month:02}{day:02}_{hour:02}{minute:02}{second:02}")
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01 -> UTC Y-M-D).
pub(crate) fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_test_dir(label: &str) -> PathBuf {
        let seq = WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("havex_safe_write_{label}_{pid}_{seq}"));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn seven_saves_retain_exact_five_backups_and_leave_no_tmp() {
        let root = unique_test_dir("rolling_5");
        let target = root.join("designs").join("pit8.dgn");
        let backups = root.join(".havex").join("backups");

        let mut opts = SafeWriteOptions {
            backup_dir: Some(backups.clone()),
            max_backups: DEFAULT_MAX_BACKUPS,
            expected_fingerprint: None,
        };

        // Initial creation + 7 subsequent overwrites -> 7 backups created, 5 retained.
        let mut fp = safe_write_bytes_with_backup(&target, b"v0", &opts);
        assert!(fp.is_ok());

        for i in 1..=7u32 {
            opts.expected_fingerprint = fp.ok();
            let payload = format!("version-{i}");
            fp = safe_write_bytes_with_backup(&target, payload.as_bytes(), &opts);
            assert!(fp.is_ok(), "save {i} failed: {fp:?}");
        }

        let backup_files: Vec<_> = fs::read_dir(&backups)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(backup_files.len(), 5, "backups: {backup_files:?}");

        let design_files: Vec<_> = fs::read_dir(root.join("designs"))
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(design_files, vec!["pit8.dgn".to_string()]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn external_modification_triggers_conflict_without_overwriting() {
        let root = unique_test_dir("conflict");
        let target = root.join("design.dgn");

        let fp = safe_write_bytes_with_backup(&target, b"original", &SafeWriteOptions::default());
        assert!(fp.is_ok());
        let expected = fp.ok();

        // External tool modifies file on disk.
        assert!(fs::write(&target, b"modified_externally").is_ok());

        let res = safe_write_bytes_with_backup(
            &target,
            b"havex_overwrite_attempt",
            &SafeWriteOptions {
                backup_dir: Some(root.join(".havex/backups")),
                max_backups: DEFAULT_MAX_BACKUPS,
                expected_fingerprint: expected,
            },
        );
        assert!(matches!(
            res,
            Err(IoError::ExternalModificationConflict { .. })
        ));
        assert_eq!(
            fs::read(&target).ok().as_deref(),
            Some(b"modified_externally".as_slice())
        );

        let _ = fs::remove_dir_all(&root);
    }
}
