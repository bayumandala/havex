//! Persistence for `.hvxspec` form specification files under `<project>/specs/<subcategory>/<form>/`.
//!
//! All writes use atomic sibling temp-file + `sync_all` + rename (`DEC-016`), and all
//! project-relative paths enforce strict segment sanitization and path-traversal guards.

use crate::error::IoError;
use crate::project_io::PROJECT_SPECS_DIR;
use crate::safe_write::write_bytes_atomic_sibling;
use havex_domain::{
    ContourSpec, CutFillSpec, FormSpecEnvelope, FormSpecPayload, MultiSeamSrSpec, OverdigSpec,
    SelectionFilterSpec, SelectionSetSpec, FORM_SPEC_SCHEMA_VERSION, SPEC_FORM_CONTOUR,
    SPEC_FORM_MULTI_SEAM_SR, SPEC_FORM_OVERDIG, SPEC_FORM_SELECTION_FILTER,
    SPEC_FORM_SELECTION_SET, SPEC_FORM_VOLUME_CUT_FILL,
};
use serde::Deserialize;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// File extension (without leading dot) for Havex form specification files.
pub const FORM_SPEC_EXTENSION: &str = "hvxspec";

#[derive(Deserialize)]
struct RawSchemaProbe {
    schema_version: u32,
}

#[derive(Deserialize)]
struct RawFormSpecEnvelope {
    schema_version: u32,
    subcategory: String,
    form: String,
    name: String,
    saved_at_utc: String,
    payload: serde_json::Value,
}

/// Validate a single path segment (`subcategory`, `form`, or `name` stem).
///
/// Rejects empty strings, leading/trailing spaces or dots, `..`, path separators (`/`, `\`),
/// Windows illegal characters (`<>:"|?*`), and control characters.
fn validate_spec_segment<'a>(kind: &str, value: &'a str) -> Result<&'a str, IoError> {
    if value.is_empty() {
        return Err(IoError::InvalidConfig(format!(
            "spec {kind} must not be empty"
        )));
    }
    if value != value.trim() {
        return Err(IoError::InvalidConfig(format!(
            "spec {kind} '{value}' must not have leading or trailing whitespace"
        )));
    }
    if value.starts_with('.') || value.ends_with('.') || value.contains("..") {
        return Err(IoError::InvalidConfig(format!(
            "spec {kind} '{value}' must not start/end with '.' or contain '..'"
        )));
    }
    for ch in value.chars() {
        if matches!(ch, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*') || ch.is_control() {
            return Err(IoError::InvalidConfig(format!(
                "spec {kind} '{value}' contains illegal character '{ch}'"
            )));
        }
    }
    Ok(value)
}

/// Strip an optional case-insensitive `.hvxspec` suffix and validate the resulting stem.
fn normalize_spec_stem(name: &str) -> Result<&str, IoError> {
    let trimmed_suffix = if name.len() > FORM_SPEC_EXTENSION.len() + 1 {
        let split_at = name.len() - (FORM_SPEC_EXTENSION.len() + 1);
        if name.is_char_boundary(split_at) {
            let (stem, ext) = name.split_at(split_at);
            if ext.eq_ignore_ascii_case(&format!(".{FORM_SPEC_EXTENSION}")) {
                stem
            } else {
                name
            }
        } else {
            name
        }
    } else {
        name
    };
    validate_spec_segment("name", trimmed_suffix)
}

/// Resolve and guard `<project_root>/specs/<subcategory>/<form>/<name>.hvxspec`.
fn resolve_spec_file_path(
    project_root: &Path,
    subcategory: &str,
    form: &str,
    name: &str,
) -> Result<PathBuf, IoError> {
    let sub = validate_spec_segment("subcategory", subcategory)?;
    let frm = validate_spec_segment("form", form)?;
    let stem = normalize_spec_stem(name)?;

    let rel = PathBuf::from(sub)
        .join(frm)
        .join(format!("{stem}.{FORM_SPEC_EXTENSION}"));
    for comp in rel.components() {
        if !matches!(comp, Component::Normal(_)) {
            return Err(IoError::InvalidConfig(format!(
                "invalid spec relative path '{}'",
                rel.display()
            )));
        }
    }

    let specs_root = project_root.join(PROJECT_SPECS_DIR);
    let target = specs_root.join(&rel);
    verify_inside_specs_root(&specs_root, &target)?;
    Ok(target)
}

/// Verify that `target` stays strictly inside `specs_root` when both paths can be canonicalized.
fn verify_inside_specs_root(specs_root: &Path, target: &Path) -> Result<(), IoError> {
    if let Ok(canon_root) = fs::canonicalize(specs_root) {
        if let Some(parent) = target.parent() {
            if let Ok(canon_parent) = fs::canonicalize(parent) {
                if !canon_parent.starts_with(&canon_root) {
                    return Err(IoError::InvalidConfig(format!(
                        "spec path '{}' escapes project specs directory",
                        target.display()
                    )));
                }
            }
        }
    }
    Ok(())
}

fn validate_envelope_for_save(envelope: &FormSpecEnvelope) -> Result<(), IoError> {
    if envelope.schema_version != FORM_SPEC_SCHEMA_VERSION {
        return Err(IoError::UnsupportedSchemaVersion {
            context: ".hvxspec",
            found: envelope.schema_version,
            supported: FORM_SPEC_SCHEMA_VERSION,
        });
    }
    let expected_form = envelope.payload.form_id();
    if envelope.form != expected_form {
        return Err(IoError::InvalidConfig(format!(
            "form spec envelope form '{}' does not match payload form '{}'",
            envelope.form, expected_form
        )));
    }
    Ok(())
}

/// Save a [`FormSpecEnvelope`] to `<project_root>/specs/<subcategory>/<form>/<name>.hvxspec`
/// using an atomic write.
pub fn save_form_spec_to_project(
    project_root: &Path,
    envelope: &FormSpecEnvelope,
) -> Result<PathBuf, IoError> {
    validate_envelope_for_save(envelope)?;
    let target = resolve_spec_file_path(
        project_root,
        &envelope.subcategory,
        &envelope.form,
        &envelope.name,
    )?;
    save_form_spec_to_path(&target, envelope)?;
    let specs_root = project_root.join(PROJECT_SPECS_DIR);
    verify_inside_specs_root(&specs_root, &target)?;
    Ok(target)
}

/// Save a [`FormSpecEnvelope`] to an arbitrary `.hvxspec` path using an atomic sibling write.
pub fn save_form_spec_to_path(path: &Path, envelope: &FormSpecEnvelope) -> Result<(), IoError> {
    validate_envelope_for_save(envelope)?;
    let mut json = serde_json::to_string_pretty(envelope)
        .map_err(|e| IoError::InvalidConfig(format!("failed to serialize .hvxspec: {e}")))?;
    json.push('\n');
    write_bytes_atomic_sibling(path, json.as_bytes())
}

/// Load a [`FormSpecEnvelope`] from `<project_root>/specs/<subcategory>/<form>/<name>.hvxspec`.
pub fn load_form_spec_from_project(
    project_root: &Path,
    subcategory: &str,
    form: &str,
    name: &str,
) -> Result<FormSpecEnvelope, IoError> {
    let target = resolve_spec_file_path(project_root, subcategory, form, name)?;
    load_form_spec_from_path(&target)
}

/// Load a [`FormSpecEnvelope`] from an arbitrary `.hvxspec` file path.
///
/// Validates `schema_version == FORM_SPEC_SCHEMA_VERSION` before full payload deserialization.
pub fn load_form_spec_from_path(path: &Path) -> Result<FormSpecEnvelope, IoError> {
    let raw_text = fs::read_to_string(path)?;
    let text = raw_text.strip_prefix('\u{FEFF}').unwrap_or(&raw_text);

    // Check schema_version before full payload deserialization (DEC-016).
    let probe: RawSchemaProbe = serde_json::from_str(text)
        .map_err(|e| IoError::InvalidConfig(format!("invalid .hvxspec header: {e}")))?;
    if probe.schema_version != FORM_SPEC_SCHEMA_VERSION {
        return Err(IoError::UnsupportedSchemaVersion {
            context: ".hvxspec",
            found: probe.schema_version,
            supported: FORM_SPEC_SCHEMA_VERSION,
        });
    }

    let raw: RawFormSpecEnvelope = serde_json::from_str(text)
        .map_err(|e| IoError::InvalidConfig(format!("invalid .hvxspec envelope: {e}")))?;

    let payload = match raw.form.as_str() {
        SPEC_FORM_VOLUME_CUT_FILL => {
            let spec: CutFillSpec = serde_json::from_value(raw.payload).map_err(|e| {
                IoError::InvalidConfig(format!("invalid volume_cut_fill payload: {e}"))
            })?;
            FormSpecPayload::CutFill(spec)
        }
        SPEC_FORM_MULTI_SEAM_SR => {
            let spec: MultiSeamSrSpec = serde_json::from_value(raw.payload).map_err(|e| {
                IoError::InvalidConfig(format!("invalid multi_seam_sr payload: {e}"))
            })?;
            FormSpecPayload::MultiSeamSr(spec)
        }
        SPEC_FORM_OVERDIG => {
            let spec: OverdigSpec = serde_json::from_value(raw.payload)
                .map_err(|e| IoError::InvalidConfig(format!("invalid overdig payload: {e}")))?;
            FormSpecPayload::Overdig(spec)
        }
        SPEC_FORM_SELECTION_FILTER => {
            let spec: SelectionFilterSpec = serde_json::from_value(raw.payload).map_err(|e| {
                IoError::InvalidConfig(format!("invalid selection_filter payload: {e}"))
            })?;
            FormSpecPayload::SelectionFilter(spec)
        }
        SPEC_FORM_SELECTION_SET => {
            let spec: SelectionSetSpec = serde_json::from_value(raw.payload).map_err(|e| {
                IoError::InvalidConfig(format!("invalid selection_set payload: {e}"))
            })?;
            FormSpecPayload::SelectionSet(spec)
        }
        SPEC_FORM_CONTOUR => {
            let spec: ContourSpec = serde_json::from_value(raw.payload)
                .map_err(|e| IoError::InvalidConfig(format!("invalid contour payload: {e}")))?;
            FormSpecPayload::Contour(spec)
        }
        other => {
            return Err(IoError::InvalidConfig(format!(
                "unknown .hvxspec form '{other}'"
            )));
        }
    };

    Ok(FormSpecEnvelope {
        schema_version: raw.schema_version,
        subcategory: raw.subcategory,
        form: raw.form,
        name: raw.name,
        saved_at_utc: raw.saved_at_utc,
        payload,
    })
}

/// List sorted subcategory directory names under `<project_root>/specs/`.
///
/// Returns an empty `Vec` if the `specs/` directory does not exist yet.
pub fn list_spec_subcategories(project_root: &Path) -> Result<Vec<String>, IoError> {
    let specs_root = project_root.join(PROJECT_SPECS_DIR);
    list_sorted_subdirs(&specs_root)
}

/// List sorted form directory names under `<project_root>/specs/<subcategory>/`.
///
/// Returns an empty `Vec` if the subcategory directory does not exist yet.
pub fn list_spec_forms(project_root: &Path, subcategory: &str) -> Result<Vec<String>, IoError> {
    let sub = validate_spec_segment("subcategory", subcategory)?;
    let dir = project_root.join(PROJECT_SPECS_DIR).join(sub);
    list_sorted_subdirs(&dir)
}

/// List sorted `.hvxspec` stem names (without extension) under
/// `<project_root>/specs/<subcategory>/<form>/`.
///
/// Returns an empty `Vec` if the directory does not exist yet.
pub fn list_form_specs(
    project_root: &Path,
    subcategory: &str,
    form: &str,
) -> Result<Vec<String>, IoError> {
    let sub = validate_spec_segment("subcategory", subcategory)?;
    let frm = validate_spec_segment("form", form)?;
    let dir = project_root.join(PROJECT_SPECS_DIR).join(sub).join(frm);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }

    let mut names = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_spec = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case(FORM_SPEC_EXTENSION));
        if !is_spec {
            continue;
        }
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            names.push(stem.to_string());
        }
    }
    names.sort();
    Ok(names)
}

fn list_sorted_subdirs(dir: &Path) -> Result<Vec<String>, IoError> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut dirs = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                dirs.push(name.to_string());
            }
        }
    }
    dirs.sort();
    Ok(dirs)
}
