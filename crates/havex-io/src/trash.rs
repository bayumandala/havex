//! Per-project recoverable Trash storage (`<project_root>/.havex/trash/<trash_id>/`).
//!
//! Structural deletions (CAD layers, TIN surfaces, and whole `.hvxgrp`/`.hvxsfc` containers)
//! are moved here with an anti-data-loss ordering:
//! 1. Validate path is inside `project_root` and check `expected_fingerprint` early.
//! 2. Write `payload.bin` + `manifest.json` atomically.
//! 3. Re-read `payload.bin` from disk and verify its SHA-256 hash.
//! 4. Only then delete the entry/file from its original location; on failure, clean up the
//!    newly created trash folder so the source remains intact.

use crate::error::IoError;
use crate::hvxgrp::{
    create_empty_hvxgrp_file, delete_layer_from_hvxgrp, extract_raw_layer, insert_raw_layer,
    HvxGrpLayerEntry, LayerConflictPolicy,
};
use crate::hvxsfc::{
    create_empty_hvxsfc_file, delete_surface_from_hvxsfc, extract_raw_surface, insert_raw_surface,
    HvxSfcSurfaceEntry, SurfaceConflictPolicy,
};
use crate::project_io::{
    compute_bytes_sha256, compute_file_sha256, HAVEX_INTERNAL_DIR, PROJECT_TRASH_DIR,
};
use crate::safe_write::{
    civil_from_days, compute_file_fingerprint, safe_write_bytes_with_backup,
    write_bytes_atomic_sibling, FileFingerprint, SafeWriteOptions,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Current schema version for `manifest.json` inside `.havex/trash/<trash_id>/`.
pub const TRASH_SCHEMA_VERSION: u32 = 1;

const TRASH_MANIFEST_FILE: &str = "manifest.json";
const TRASH_PAYLOAD_FILE: &str = "payload.bin";

static TRASH_SEQ: AtomicU64 = AtomicU64::new(0);

/// Kind of item stored in Project Trash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrashItemKind {
    CadLayer,
    Surface,
    CadGroupFile,
    SurfaceGroupFile,
}

/// Source TOC metadata preserved for lossless raw-chunk reinsertion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum TrashEntryMeta {
    HvxGrpLayer(HvxGrpLayerEntry),
    HvxSfcSurface(HvxSfcSurfaceEntry),
}

/// On-disk metadata stored in `<project_root>/.havex/trash/<trash_id>/manifest.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrashManifest {
    pub schema_version: u32,
    pub trash_id: String,
    pub kind: TrashItemKind,
    /// Container path relative to `project_root` (always `/`, relative, free of `..`).
    pub original_rel_path: String,
    /// Original layer/surface name for `CadLayer`/`Surface`; `None` for group container files.
    pub original_entry_name: Option<String>,
    /// Source container header `origin` (`[f64; 3]`) for bit-exact UTM raw-chunk passthrough.
    pub source_origin: Option<[f64; 3]>,
    /// Source TOC entry metadata for reinsertion without re-decoding when origins match.
    pub entry_meta: Option<TrashEntryMeta>,
    pub group_display_name: String,
    /// UTC ISO-8601 timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
    pub deleted_at_utc: String,
    /// Unix epoch seconds for deterministic sorting.
    pub deleted_at_unix: u64,
    pub payload_len: u64,
    pub payload_sha256: String,
}

/// A valid trash entry discovered on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct TrashEntry {
    pub manifest: TrashManifest,
    pub entry_dir: PathBuf,
    pub payload_path: PathBuf,
}

/// A corrupt or unreadable entry folder found inside `.havex/trash/`.
#[derive(Debug, Clone, PartialEq)]
pub struct CorruptTrashEntry {
    pub dir_name: String,
    pub reason: String,
}

/// Result of listing `<project_root>/.havex/trash/`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrashListResult {
    /// Sorted newest first (`deleted_at_unix` desc, then `trash_id` desc).
    pub entries: Vec<TrashEntry>,
    pub corrupt: Vec<CorruptTrashEntry>,
}

/// Outcome of restoring a trash entry back into the project.
#[derive(Debug, Clone, PartialEq)]
pub struct RestoreOutcome {
    pub kind: TrashItemKind,
    pub restored_container_path: PathBuf,
    /// Final layer/surface name (for layer items) or restored container filename (for group files).
    pub final_name: String,
    pub renamed: bool,
    pub recreated_container: bool,
    pub fingerprint: FileFingerprint,
}

fn trash_root_dir(project_root: &Path) -> PathBuf {
    project_root
        .join(HAVEX_INTERNAL_DIR)
        .join(PROJECT_TRASH_DIR)
}

fn sanitize_trash_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(48));
    for ch in raw.chars() {
        if out.len() >= 48 {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "item".to_string()
    } else {
        trimmed.to_string()
    }
}

fn generate_trash_id_and_timestamps(label: &str) -> (String, String, u64) {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let unix_nanos = dur.as_nanos();
    let unix_secs = dur.as_secs();
    let seq = TRASH_SEQ.fetch_add(1, Ordering::Relaxed);
    let sanitized = sanitize_trash_name(label);
    let trash_id = format!("{unix_nanos}_{seq}_{sanitized}");
    let utc = format_iso8601_utc(unix_secs);
    (trash_id, utc, unix_secs)
}

fn format_iso8601_utc(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let sod = unix_secs % 86_400;
    let hour = sod / 3_600;
    let minute = (sod % 3_600) / 60;
    let second = sod % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else {
                    out.push(comp.as_os_str());
                }
            }
            Component::Normal(part) => out.push(part),
        }
    }
    out
}

fn rel_path_to_forward_slash(rel: &Path) -> Result<String, IoError> {
    let mut parts = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(os) => {
                let s = os.to_string_lossy();
                if s.is_empty() || s.contains('/') || s.contains('\\') {
                    return Err(IoError::TrashPathOutsideProject(rel.to_path_buf()));
                }
                parts.push(s.into_owned());
            }
            _ => return Err(IoError::TrashPathOutsideProject(rel.to_path_buf())),
        }
    }
    if parts.is_empty() {
        return Err(IoError::TrashPathOutsideProject(rel.to_path_buf()));
    }
    Ok(parts.join("/"))
}

fn validate_container_inside_project(
    project_root: &Path,
    container_path: &Path,
) -> Result<String, IoError> {
    if project_root.exists() && container_path.exists() {
        if let (Ok(canon_root), Ok(canon_target)) = (
            fs::canonicalize(project_root),
            fs::canonicalize(container_path),
        ) {
            let rel = canon_target
                .strip_prefix(&canon_root)
                .map_err(|_| IoError::TrashPathOutsideProject(container_path.to_path_buf()))?;
            return rel_path_to_forward_slash(rel);
        }
    }

    let full_target = if container_path.is_absolute() {
        container_path.to_path_buf()
    } else {
        project_root.join(container_path)
    };
    let norm_root = lexical_normalize(project_root);
    let norm_target = lexical_normalize(&full_target);
    let rel = norm_target
        .strip_prefix(&norm_root)
        .map_err(|_| IoError::TrashPathOutsideProject(container_path.to_path_buf()))?;
    rel_path_to_forward_slash(rel)
}

fn validate_trash_id(trash_id: &str) -> Result<(), IoError> {
    if trash_id.is_empty()
        || trash_id.contains('/')
        || trash_id.contains('\\')
        || trash_id.contains('\0')
        || trash_id == "."
        || trash_id == ".."
    {
        return Err(IoError::TrashPathOutsideProject(PathBuf::from(trash_id)));
    }
    let mut comps = Path::new(trash_id).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(IoError::TrashPathOutsideProject(PathBuf::from(trash_id))),
    }
}

fn validate_original_rel_path(project_root: &Path, rel_str: &str) -> Result<PathBuf, IoError> {
    if rel_str.trim().is_empty() || rel_str.contains('\\') || rel_str.contains('\0') {
        return Err(IoError::TrashPathOutsideProject(PathBuf::from(rel_str)));
    }
    let rel_path = Path::new(rel_str);
    if rel_path.is_absolute() {
        return Err(IoError::TrashPathOutsideProject(PathBuf::from(rel_str)));
    }

    let mut count = 0usize;
    for comp in rel_path.components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s.is_empty() || s == "." || s == ".." || s.contains(':') {
                    return Err(IoError::TrashPathOutsideProject(PathBuf::from(rel_str)));
                }
                count += 1;
            }
            _ => return Err(IoError::TrashPathOutsideProject(PathBuf::from(rel_str))),
        }
    }
    if count == 0 {
        return Err(IoError::TrashPathOutsideProject(PathBuf::from(rel_str)));
    }

    let joined = project_root.join(rel_path);
    let norm_root = lexical_normalize(project_root);
    let norm_joined = lexical_normalize(&joined);
    if !norm_joined.starts_with(&norm_root) {
        return Err(IoError::TrashPathOutsideProject(PathBuf::from(rel_str)));
    }
    Ok(joined)
}

fn check_expected_fingerprint_early(
    container_path: &Path,
    expected: Option<&FileFingerprint>,
) -> Result<(), IoError> {
    if let Some(expected_fp) = expected {
        if !container_path.exists() {
            return Err(IoError::ExternalModificationConflict {
                path: container_path.to_path_buf(),
            });
        }
        let actual = compute_file_fingerprint(container_path)?;
        if actual != *expected_fp {
            return Err(IoError::ExternalModificationConflict {
                path: container_path.to_path_buf(),
            });
        }
    }
    Ok(())
}

fn write_and_verify_trash_entry(
    entry_dir: &Path,
    manifest: &TrashManifest,
    payload_bytes: &[u8],
) -> Result<PathBuf, IoError> {
    let payload_path = entry_dir.join(TRASH_PAYLOAD_FILE);
    let manifest_path = entry_dir.join(TRASH_MANIFEST_FILE);

    let write_res = (|| -> Result<(), IoError> {
        fs::create_dir_all(entry_dir)?;
        write_bytes_atomic_sibling(&payload_path, payload_bytes)?;
        let manifest_json =
            serde_json::to_vec_pretty(manifest).map_err(|e| IoError::TrashManifestCorrupt {
                path: manifest_path.clone(),
                reason: format!("failed to serialize trash manifest: {e}"),
            })?;
        write_bytes_atomic_sibling(&manifest_path, &manifest_json)?;

        let disk_len = fs::metadata(&payload_path)?.len();
        let disk_sha = compute_file_sha256(&payload_path)?;
        if disk_sha != manifest.payload_sha256 || disk_len != manifest.payload_len {
            return Err(IoError::TrashPayloadHashMismatch {
                trash_id: manifest.trash_id.clone(),
                expected: manifest.payload_sha256.clone(),
                actual: disk_sha,
            });
        }
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_dir_all(entry_dir);
        return Err(err);
    }

    Ok(payload_path)
}

fn next_available_restored_file_path(target_path: &Path) -> PathBuf {
    let parent = target_path.parent().unwrap_or_else(|| Path::new(""));
    let stem = target_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "group".to_string());
    let ext = target_path
        .extension()
        .map(|s| s.to_string_lossy().into_owned());

    let mut n = 1usize;
    loop {
        let candidate_name = match &ext {
            Some(e) if !e.is_empty() => format!("{stem}_restored_{n}.{e}"),
            _ => format!("{stem}_restored_{n}"),
        };
        let candidate = parent.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// Move a single CAD layer (`.hvxgrp`) or TIN surface (`.hvxsfc`) into Project Trash.
///
/// Follows the strict anti-data-loss ordering: validate path & fingerprint -> extract raw chunk ->
/// write & verify trash payload/manifest -> delete from source container (cleaning up trash on error).
pub fn trash_layer(
    project_root: &Path,
    container_path: &Path,
    entry_name: &str,
    kind: TrashItemKind,
    group_display_name: &str,
    safe_opts: &SafeWriteOptions,
) -> Result<TrashEntry, IoError> {
    if !matches!(kind, TrashItemKind::CadLayer | TrashItemKind::Surface) {
        return Err(IoError::InvalidConfig(format!(
            "trash_layer requires CadLayer or Surface kind, got {kind:?}"
        )));
    }

    let original_rel_path = validate_container_inside_project(project_root, container_path)?;
    check_expected_fingerprint_early(container_path, safe_opts.expected_fingerprint.as_ref())?;

    let (source_origin, entry_meta, compressed_bytes) = match kind {
        TrashItemKind::CadLayer => {
            let (origin, entry, bytes) = extract_raw_layer(container_path, entry_name)?;
            (origin, TrashEntryMeta::HvxGrpLayer(entry), bytes)
        }
        TrashItemKind::Surface => {
            let (origin, entry, bytes) = extract_raw_surface(container_path, entry_name)?;
            (origin, TrashEntryMeta::HvxSfcSurface(entry), bytes)
        }
        TrashItemKind::CadGroupFile | TrashItemKind::SurfaceGroupFile => {
            return Err(IoError::InvalidConfig(
                "invalid item kind for trash_layer".to_string(),
            ));
        }
    };

    let payload_sha256 = compute_bytes_sha256(&compressed_bytes);
    let payload_len = compressed_bytes.len() as u64;
    let (trash_id, deleted_at_utc, deleted_at_unix) = generate_trash_id_and_timestamps(entry_name);

    let manifest = TrashManifest {
        schema_version: TRASH_SCHEMA_VERSION,
        trash_id: trash_id.clone(),
        kind,
        original_rel_path,
        original_entry_name: Some(entry_name.to_string()),
        source_origin: Some(source_origin),
        entry_meta: Some(entry_meta),
        group_display_name: group_display_name.to_string(),
        deleted_at_utc,
        deleted_at_unix,
        payload_len,
        payload_sha256,
    };

    let entry_dir = trash_root_dir(project_root).join(&trash_id);
    let payload_path = write_and_verify_trash_entry(&entry_dir, &manifest, &compressed_bytes)?;

    let delete_res = match kind {
        TrashItemKind::CadLayer => {
            delete_layer_from_hvxgrp(container_path, entry_name, safe_opts).map(|_| ())
        }
        TrashItemKind::Surface => {
            delete_surface_from_hvxsfc(container_path, entry_name, safe_opts).map(|_| ())
        }
        TrashItemKind::CadGroupFile | TrashItemKind::SurfaceGroupFile => Ok(()),
    };

    if let Err(err) = delete_res {
        let _ = fs::remove_dir_all(&entry_dir);
        return Err(err);
    }

    Ok(TrashEntry {
        manifest,
        entry_dir,
        payload_path,
    })
}

/// Move a whole internal container file (`.hvxgrp` or `.hvxsfc`) into Project Trash.
pub fn trash_container_file(
    project_root: &Path,
    container_path: &Path,
    kind: TrashItemKind,
    group_display_name: &str,
    expected_fingerprint: Option<&FileFingerprint>,
) -> Result<TrashEntry, IoError> {
    let expected_ext = match kind {
        TrashItemKind::CadGroupFile => "hvxgrp",
        TrashItemKind::SurfaceGroupFile => "hvxsfc",
        TrashItemKind::CadLayer | TrashItemKind::Surface => {
            return Err(IoError::InvalidConfig(format!(
                "trash_container_file requires CadGroupFile or SurfaceGroupFile kind, got {kind:?}"
            )));
        }
    };

    let original_rel_path = validate_container_inside_project(project_root, container_path)?;

    let ext_matches = container_path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(expected_ext));
    if !ext_matches {
        return Err(IoError::InvalidConfig(format!(
            "container '{}' does not have expected '.{expected_ext}' extension",
            container_path.display()
        )));
    }

    check_expected_fingerprint_early(container_path, expected_fingerprint)?;

    let payload_bytes = fs::read(container_path)?;
    let payload_sha256 = compute_bytes_sha256(&payload_bytes);
    let payload_len = payload_bytes.len() as u64;

    let label = container_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(group_display_name);
    let (trash_id, deleted_at_utc, deleted_at_unix) = generate_trash_id_and_timestamps(label);

    let manifest = TrashManifest {
        schema_version: TRASH_SCHEMA_VERSION,
        trash_id: trash_id.clone(),
        kind,
        original_rel_path,
        original_entry_name: None,
        source_origin: None,
        entry_meta: None,
        group_display_name: group_display_name.to_string(),
        deleted_at_utc,
        deleted_at_unix,
        payload_len,
        payload_sha256,
    };

    let entry_dir = trash_root_dir(project_root).join(&trash_id);
    let payload_path = write_and_verify_trash_entry(&entry_dir, &manifest, &payload_bytes)?;

    if let Err(err) = fs::remove_file(container_path) {
        let _ = fs::remove_dir_all(&entry_dir);
        return Err(IoError::Io(err));
    }

    Ok(TrashEntry {
        manifest,
        entry_dir,
        payload_path,
    })
}

/// List all valid and corrupt entries inside `<project_root>/.havex/trash/`.
pub fn list_trash(project_root: &Path) -> Result<TrashListResult, IoError> {
    let trash_root = trash_root_dir(project_root);
    if !trash_root.exists() {
        return Ok(TrashListResult::default());
    }

    let mut entries = Vec::new();
    let mut corrupt = Vec::new();

    for dir_entry in fs::read_dir(&trash_root)? {
        let dir_entry = dir_entry?;
        let entry_dir = dir_entry.path();
        if !entry_dir.is_dir() {
            continue;
        }
        let dir_name = dir_entry.file_name().to_string_lossy().into_owned();
        let manifest_path = entry_dir.join(TRASH_MANIFEST_FILE);
        let payload_path = entry_dir.join(TRASH_PAYLOAD_FILE);

        let manifest_bytes = match fs::read(&manifest_path) {
            Ok(b) => b,
            Err(err) => {
                corrupt.push(CorruptTrashEntry {
                    dir_name,
                    reason: format!("failed to read manifest.json: {err}"),
                });
                continue;
            }
        };

        let manifest: TrashManifest = match serde_json::from_slice(&manifest_bytes) {
            Ok(m) => m,
            Err(err) => {
                corrupt.push(CorruptTrashEntry {
                    dir_name,
                    reason: format!("invalid manifest.json: {err}"),
                });
                continue;
            }
        };

        if manifest.schema_version != TRASH_SCHEMA_VERSION {
            corrupt.push(CorruptTrashEntry {
                dir_name,
                reason: format!(
                    "unsupported schema_version {} (supported: {TRASH_SCHEMA_VERSION})",
                    manifest.schema_version
                ),
            });
            continue;
        }

        if !payload_path.is_file() {
            corrupt.push(CorruptTrashEntry {
                dir_name,
                reason: "missing payload.bin".to_string(),
            });
            continue;
        }

        entries.push(TrashEntry {
            manifest,
            entry_dir,
            payload_path,
        });
    }

    entries.sort_by(|a, b| {
        b.manifest
            .deleted_at_unix
            .cmp(&a.manifest.deleted_at_unix)
            .then_with(|| b.manifest.trash_id.cmp(&a.manifest.trash_id))
    });
    corrupt.sort_by(|a, b| a.dir_name.cmp(&b.dir_name));

    Ok(TrashListResult { entries, corrupt })
}

/// Restore a trash entry back to its original container (recreating it if needed) or group file.
///
/// The trash entry folder is deleted ONLY after the target write succeeds.
pub fn restore_from_trash(
    project_root: &Path,
    trash_id: &str,
    safe_opts: &SafeWriteOptions,
) -> Result<RestoreOutcome, IoError> {
    validate_trash_id(trash_id)?;

    let entry_dir = trash_root_dir(project_root).join(trash_id);
    if !entry_dir.is_dir() {
        return Err(IoError::TrashEntryNotFound(trash_id.to_string()));
    }

    let manifest_path = entry_dir.join(TRASH_MANIFEST_FILE);
    let manifest_bytes = fs::read(&manifest_path).map_err(|e| IoError::TrashManifestCorrupt {
        path: manifest_path.clone(),
        reason: format!("failed to read manifest.json: {e}"),
    })?;
    let manifest: TrashManifest =
        serde_json::from_slice(&manifest_bytes).map_err(|e| IoError::TrashManifestCorrupt {
            path: manifest_path.clone(),
            reason: format!("invalid manifest JSON: {e}"),
        })?;

    if manifest.schema_version != TRASH_SCHEMA_VERSION {
        return Err(IoError::UnsupportedTrashSchemaVersion {
            found: manifest.schema_version,
            supported: TRASH_SCHEMA_VERSION,
        });
    }

    let target_path = validate_original_rel_path(project_root, &manifest.original_rel_path)?;

    let payload_path = entry_dir.join(TRASH_PAYLOAD_FILE);
    let payload_bytes = fs::read(&payload_path).map_err(|e| IoError::TrashManifestCorrupt {
        path: payload_path.clone(),
        reason: format!("failed to read payload.bin: {e}"),
    })?;
    let actual_sha = compute_bytes_sha256(&payload_bytes);
    if actual_sha != manifest.payload_sha256 {
        return Err(IoError::TrashPayloadHashMismatch {
            trash_id: trash_id.to_string(),
            expected: manifest.payload_sha256,
            actual: actual_sha,
        });
    }
    if payload_bytes.len() as u64 != manifest.payload_len {
        return Err(IoError::TrashManifestCorrupt {
            path: manifest_path,
            reason: format!(
                "payload length mismatch: manifest={}, actual={}",
                manifest.payload_len,
                payload_bytes.len()
            ),
        });
    }

    let outcome = match manifest.kind {
        TrashItemKind::CadLayer => {
            let source_origin =
                manifest
                    .source_origin
                    .ok_or_else(|| IoError::TrashManifestCorrupt {
                        path: manifest_path.clone(),
                        reason: "missing source_origin for CadLayer".to_string(),
                    })?;
            let entry = match manifest.entry_meta {
                Some(TrashEntryMeta::HvxGrpLayer(entry)) => entry,
                _ => {
                    return Err(IoError::TrashManifestCorrupt {
                        path: manifest_path,
                        reason: "missing or mismatched HvxGrpLayer entry_meta".to_string(),
                    });
                }
            };

            let mut recreated_container = false;
            let mut effective_opts = safe_opts.clone();
            if !target_path.exists() {
                let create_opts = SafeWriteOptions {
                    backup_dir: safe_opts.backup_dir.clone(),
                    max_backups: safe_opts.max_backups,
                    expected_fingerprint: None,
                };
                let (_idx, new_fp) =
                    create_empty_hvxgrp_file(&target_path, source_origin, &create_opts)?;
                recreated_container = true;
                effective_opts.expected_fingerprint = Some(new_fp);
            }

            let original_name = entry.name.clone();
            let (_idx, final_name, fp) = insert_raw_layer(
                &target_path,
                source_origin,
                entry,
                payload_bytes,
                LayerConflictPolicy::AutoRename,
                &effective_opts,
            )?;
            let renamed = final_name != original_name;

            RestoreOutcome {
                kind: manifest.kind,
                restored_container_path: target_path,
                final_name,
                renamed,
                recreated_container,
                fingerprint: fp,
            }
        }
        TrashItemKind::Surface => {
            let source_origin =
                manifest
                    .source_origin
                    .ok_or_else(|| IoError::TrashManifestCorrupt {
                        path: manifest_path.clone(),
                        reason: "missing source_origin for Surface".to_string(),
                    })?;
            let entry = match manifest.entry_meta {
                Some(TrashEntryMeta::HvxSfcSurface(entry)) => entry,
                _ => {
                    return Err(IoError::TrashManifestCorrupt {
                        path: manifest_path,
                        reason: "missing or mismatched HvxSfcSurface entry_meta".to_string(),
                    });
                }
            };

            let mut recreated_container = false;
            let mut effective_opts = safe_opts.clone();
            if !target_path.exists() {
                let create_opts = SafeWriteOptions {
                    backup_dir: safe_opts.backup_dir.clone(),
                    max_backups: safe_opts.max_backups,
                    expected_fingerprint: None,
                };
                let (_idx, new_fp) =
                    create_empty_hvxsfc_file(&target_path, source_origin, &create_opts)?;
                recreated_container = true;
                effective_opts.expected_fingerprint = Some(new_fp);
            }

            let original_name = entry.name.clone();
            let (_idx, final_name, fp) = insert_raw_surface(
                &target_path,
                source_origin,
                entry,
                payload_bytes,
                SurfaceConflictPolicy::AutoRename,
                &effective_opts,
            )?;
            let renamed = final_name != original_name;

            RestoreOutcome {
                kind: manifest.kind,
                restored_container_path: target_path,
                final_name,
                renamed,
                recreated_container,
                fingerprint: fp,
            }
        }
        TrashItemKind::CadGroupFile | TrashItemKind::SurfaceGroupFile => {
            let (final_path, renamed) = if target_path.exists() {
                (next_available_restored_file_path(&target_path), true)
            } else {
                (target_path, false)
            };
            let write_opts = SafeWriteOptions {
                backup_dir: safe_opts.backup_dir.clone(),
                max_backups: safe_opts.max_backups,
                expected_fingerprint: None,
            };
            let fp = safe_write_bytes_with_backup(&final_path, &payload_bytes, &write_opts)?;
            let final_name = final_path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();

            RestoreOutcome {
                kind: manifest.kind,
                restored_container_path: final_path,
                final_name,
                renamed,
                recreated_container: false,
                fingerprint: fp,
            }
        }
    };

    fs::remove_dir_all(&entry_dir)?;
    Ok(outcome)
}

/// Permanently delete a single trash entry from `<project_root>/.havex/trash/`.
pub fn purge_trash_entry(project_root: &Path, trash_id: &str) -> Result<(), IoError> {
    validate_trash_id(trash_id)?;
    let entry_dir = trash_root_dir(project_root).join(trash_id);
    if !entry_dir.exists() {
        return Err(IoError::TrashEntryNotFound(trash_id.to_string()));
    }
    fs::remove_dir_all(&entry_dir)?;
    Ok(())
}

/// Permanently delete all entries inside `<project_root>/.havex/trash/`.
///
/// Returns the number of removed entries.
pub fn empty_trash(project_root: &Path) -> Result<usize, IoError> {
    let trash_root = trash_root_dir(project_root);
    if !trash_root.exists() {
        return Ok(0);
    }
    let mut removed = 0usize;
    for dir_entry in fs::read_dir(&trash_root)? {
        let dir_entry = dir_entry?;
        let path = dir_entry.path();
        if path.is_dir() {
            fs::remove_dir_all(&path)?;
            removed += 1;
        } else {
            fs::remove_file(&path)?;
            removed += 1;
        }
    }
    Ok(removed)
}
