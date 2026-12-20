//! Project storage v2 (`<Project>/.havex/`), legacy v1 fallback (`*.havex/`),
//! non-destructive MineScape sidecar support, asset resolution, adopt, and workspace scanning.

use crate::diagnostics::DiagnosticReport;
use crate::error::IoError;
use crate::hvxbin::{
    read_hvxbin_file, write_hvxbin_writer, HvxGeometry, HvxGeometryKind, DEFAULT_ZSTD_LEVEL,
};
use crate::mnsproject::parse_mnsproject_file;
use crate::safe_write::{build_sibling_temp_path, write_bytes_atomic_sibling};
use havex_domain::{
    AssetOrigin, CrsInfo, ExternalLinkStatus, LayerKind, LengthUnit, Project, ProjectMode,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

/// Internal Havex metadata/cache directory inside a v2 project root.
pub const HAVEX_INTERNAL_DIR: &str = ".havex";
/// Manifest filename inside `.havex/` (v2) or project root (legacy v1).
pub const PROJECT_MANIFEST_FILE: &str = "project.json";
/// Subdirectory storing `.hvxbin` geometry files.
pub const PROJECT_LAYERS_DIR: &str = "layers";
/// Subdirectory storing diagnostic reports.
pub const PROJECT_DIAGNOSTICS_DIR: &str = "diagnostics";
/// On-demand working folder for `.hvxgrp` group containers and `.dgn` design files.
pub const PROJECT_GROUP_DIR: &str = "group";
/// On-demand working folder for `.hvxsfc` surface containers.
pub const PROJECT_SURFACE_DIR: &str = "surface";
/// On-demand folder for adopted raw survey/CAD inputs (`.dxf`, `.dat`, `.csv`).
pub const PROJECT_IMPORTS_DIR: &str = "imports";
/// On-demand default output folder for spatial/CAD exports (`.dxf`).
pub const PROJECT_EXPORTS_DIR: &str = "exports";
/// On-demand default output folder for calculation reports (`.csv`, `.xlsx`).
pub const PROJECT_REPORTS_DIR: &str = "reports";
/// Rolling backup directory inside `.havex/` for protected `.dgn` writes.
pub const PROJECT_BACKUPS_DIR: &str = "backups";
/// MineScape project metadata marker file.
pub const MINESCAPE_PROJECT_FILE: &str = ".mnsproject";
/// File extension for the project launcher file (`<project_name>.havex`) in the project root.
pub const HAVEX_LAUNCHER_EXT: &str = "havex";

/// Lightweight launcher file (`<project_name>.havex`) placed inside the project root
/// so double-clicking or passing it to `havex-app` opens the project directly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HavexProjectLauncher {
    pub schema_version: u32,
    pub project_name: String,
    pub manifest: String,
}

/// Build a safe `<project_name>.havex` launcher filename for the project root.
pub fn project_launcher_filename(project_name: &str) -> String {
    let mut sanitized = String::with_capacity(project_name.len());
    for ch in project_name.trim().chars() {
        let invalid =
            matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || ch.is_control();
        if invalid {
            sanitized.push('_');
        } else {
            sanitized.push(ch);
        }
    }
    let stem = sanitized.trim().trim_matches('.');
    let stem = if stem.is_empty() { "project" } else { stem };
    format!("{stem}.{HAVEX_LAUNCHER_EXT}")
}

/// Resolve a project root directory from either a project folder, a `<name>.havex` launcher file,
/// or a `<project_root>/.havex` internal directory.
pub fn resolve_project_dir_from_path(path: &Path) -> PathBuf {
    let is_havex_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(HAVEX_LAUNCHER_EXT));
    if path.is_file() && is_havex_ext {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                return parent.to_path_buf();
            }
        }
    }
    if path.is_dir()
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n == HAVEX_INTERNAL_DIR)
        && path.join(PROJECT_MANIFEST_FILE).is_file()
    {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                return parent.to_path_buf();
            }
        }
    }
    path.to_path_buf()
}

/// Detection result when opening a candidate project folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectOpenKind {
    /// `<dir>/.havex/project.json` exists (v2 Native or MinescapeSidecar).
    HavexV2,
    /// `<dir>/project.json` exists (legacy v0.1 `*.havex/` layout).
    HavexV1Legacy,
    /// `<dir>/.mnsproject` exists without `.havex/` (non-destructive sidecar).
    MinescapeSidecarNew,
    /// Neither `.havex/project.json`, `project.json`, nor `.mnsproject` exists.
    UninitializedFolder,
}

/// Export routing category for on-demand project output directories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportCategory {
    CadDxf,
    ReportCsvOrExcel,
}

/// Target workspace folder when adopting an external asset into the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdoptTargetFolder {
    Group,
    Surface,
    Imports,
}

/// Physical filesystem entry returned for the Project Explorer tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFsEntry {
    pub name: String,
    /// Relative path from `project_root` using `/` separators.
    pub rel_path: String,
    pub is_dir: bool,
    pub size_bytes: Option<u64>,
    pub children: Vec<ProjectFsEntry>,
}

/// Complete in-memory representation of a Havex project.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectBundle {
    pub project: Project,
    /// Geometry payload per `LayerMeta::id`.
    pub geometries: BTreeMap<String, HvxGeometry>,
    /// Optional diagnostic report persisted to `diagnostics/last_import_report.json`.
    pub last_import_report: Option<DiagnosticReport>,
}

impl ProjectBundle {
    pub fn new(project: Project) -> Self {
        Self {
            project,
            geometries: BTreeMap::new(),
            last_import_report: None,
        }
    }
}

/// Compute lowercase hex SHA-256 digest of an in-memory byte slice (for audit recipes).
pub fn compute_bytes_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Compute lowercase hex SHA-256 digest of a file on disk using streaming buffered I/O.
pub fn compute_file_sha256(path: &Path) -> Result<String, IoError> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    Ok(out)
}

/// Inspect `dir` without modifying disk to classify how Havex should open it.
pub fn detect_project_folder(dir: &Path) -> ProjectOpenKind {
    if dir
        .join(HAVEX_INTERNAL_DIR)
        .join(PROJECT_MANIFEST_FILE)
        .is_file()
    {
        ProjectOpenKind::HavexV2
    } else if dir.join(PROJECT_MANIFEST_FILE).is_file() {
        ProjectOpenKind::HavexV1Legacy
    } else if dir.join(MINESCAPE_PROJECT_FILE).is_file() {
        ProjectOpenKind::MinescapeSidecarNew
    } else {
        ProjectOpenKind::UninitializedFolder
    }
}

/// Save a `ProjectBundle` into `<project_dir>/.havex/` (schema v2) with atomic writes.
pub fn save_project(project_dir: &Path, bundle: &ProjectBundle) -> Result<(), IoError> {
    if !(Project::MIN_SUPPORTED_SCHEMA_VERSION..=Project::CURRENT_SCHEMA_VERSION)
        .contains(&bundle.project.schema_version)
    {
        return Err(IoError::UnsupportedSchemaVersion {
            context: "project.json",
            found: bundle.project.schema_version,
            supported: Project::CURRENT_SCHEMA_VERSION,
        });
    }

    let mut manifest = bundle.project.clone();
    manifest.schema_version = Project::CURRENT_SCHEMA_VERSION;
    let mut seen_ids = BTreeSet::new();

    for layer in &mut manifest.layers {
        validate_layer_id(&layer.id)?;
        if !seen_ids.insert(layer.id.clone()) {
            return Err(IoError::InvalidProject(format!(
                "duplicate layer id '{}'",
                layer.id
            )));
        }

        if layer.data_path.trim().is_empty() {
            layer.data_path = format!("{PROJECT_LAYERS_DIR}/{}.hvxbin", layer.id);
        }
        validate_safe_relative_path(&layer.data_path)?;

        if let Some(AssetOrigin::Internal { rel_path }) = &layer.source_origin {
            validate_safe_relative_path(rel_path)?;
        }

        let geom = bundle.geometries.get(&layer.id).ok_or_else(|| {
            IoError::InvalidProject(format!(
                "missing geometry payload in bundle for layer '{}'",
                layer.id
            ))
        })?;
        ensure_layer_geometry_compatible(&layer.id, layer.kind, geom.kind())?;
    }

    for link in &manifest.external_links {
        if let AssetOrigin::Internal { rel_path } = &link.origin {
            validate_safe_relative_path(rel_path)?;
        }
    }

    let internal_dir = project_dir.join(HAVEX_INTERNAL_DIR);
    fs::create_dir_all(internal_dir.join(PROJECT_LAYERS_DIR))?;

    for layer in &manifest.layers {
        let geom = bundle.geometries.get(&layer.id).ok_or_else(|| {
            IoError::InvalidProject(format!("missing geometry for layer '{}'", layer.id))
        })?;
        let target_path = internal_dir.join(&layer.data_path);
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_hvxbin_atomic(&target_path, geom, manifest.project_origin)?;
    }

    if let Some(report) = &bundle.last_import_report {
        let rel_diag = match &manifest.last_import_report_path {
            Some(p) if !p.trim().is_empty() => p.clone(),
            _ => {
                let default_path = Project::DEFAULT_DIAGNOSTICS_PATH.to_string();
                manifest.last_import_report_path = Some(default_path.clone());
                default_path
            }
        };
        validate_safe_relative_path(&rel_diag)?;
        let diag_path = internal_dir.join(&rel_diag);
        if let Some(parent) = diag_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let diag_json = serde_json::to_vec_pretty(report).map_err(|e| {
            IoError::InvalidProject(format!("failed to serialize diagnostic report: {e}"))
        })?;
        write_bytes_atomic_sibling(&diag_path, &diag_json)?;
    }

    let manifest_json = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| IoError::InvalidProject(format!("failed to serialize project.json: {e}")))?;
    write_bytes_atomic_sibling(&internal_dir.join(PROJECT_MANIFEST_FILE), &manifest_json)?;

    // Write lightweight `<project_name>.havex` launcher in project root so double-clicking
    // or passing it on the CLI opens this project directly in Havex.
    let launcher = HavexProjectLauncher {
        schema_version: manifest.schema_version,
        project_name: manifest.name.clone(),
        manifest: format!("{HAVEX_INTERNAL_DIR}/{PROJECT_MANIFEST_FILE}"),
    };
    let launcher_json = serde_json::to_vec_pretty(&launcher)
        .map_err(|e| IoError::InvalidProject(format!("failed to serialize launcher: {e}")))?;
    let launcher_path = project_dir.join(project_launcher_filename(&manifest.name));
    write_bytes_atomic_sibling(&launcher_path, &launcher_json)?;

    Ok(())
}

/// Load a Havex v2 project, legacy v1 `.havex/` project, or non-destructive MineScape sidecar
/// folder from disk without mutating any files on disk.
pub fn load_project(project_dir: &Path) -> Result<ProjectBundle, IoError> {
    match detect_project_folder(project_dir) {
        ProjectOpenKind::HavexV2 => load_manifest_dir(&project_dir.join(HAVEX_INTERNAL_DIR)),
        ProjectOpenKind::HavexV1Legacy => load_manifest_dir(project_dir),
        ProjectOpenKind::MinescapeSidecarNew => load_minescape_sidecar_readonly(project_dir),
        ProjectOpenKind::UninitializedFolder => Err(IoError::InvalidProject(format!(
            "no Havex or MineScape project found in '{}'",
            project_dir.display()
        ))),
    }
}

fn load_minescape_sidecar_readonly(project_dir: &Path) -> Result<ProjectBundle, IoError> {
    let mns_path = project_dir.join(MINESCAPE_PROJECT_FILE);
    let mns = parse_mnsproject_file(&mns_path)?;

    let name = project_dir
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "MineScape Project".to_string());

    let mut project = Project::new(name, CrsInfo::default());
    project.mode = ProjectMode::MinescapeSidecar;
    project.project_origin = mns.origin;
    project.minescape_description = mns.description;
    if let Some(unit) = mns.dgn_unit.as_deref() {
        let lower = unit.trim().to_ascii_lowercase();
        if lower.contains("foot") || lower.contains("feet") || lower == "ft" {
            project.settings.units.length = LengthUnit::Foot;
        } else if lower.contains("millimet") || lower == "mm" {
            project.settings.units.length = LengthUnit::Millimeter;
        } else if lower.contains("metr") || lower.contains("meter") || lower == "m" {
            project.settings.units.length = LengthUnit::Meter;
        }
    }

    Ok(ProjectBundle::new(project))
}

fn load_manifest_dir(internal_dir: &Path) -> Result<ProjectBundle, IoError> {
    let manifest_path = internal_dir.join(PROJECT_MANIFEST_FILE);
    let raw_manifest = fs::read_to_string(&manifest_path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            IoError::InvalidProject(format!("missing manifest '{}'", manifest_path.display()))
        } else {
            IoError::Io(e)
        }
    })?;

    let probe: serde_json::Value = serde_json::from_str(&raw_manifest)
        .map_err(|e| IoError::InvalidProject(format!("malformed project.json: {e}")))?;

    let schema_version_u64 = probe
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            IoError::InvalidProject("project.json missing integer 'schema_version'".to_string())
        })?;
    let schema_version = u32::try_from(schema_version_u64).map_err(|_| {
        IoError::InvalidProject(format!(
            "project.json schema_version out of u32 range: {schema_version_u64}"
        ))
    })?;
    if !(Project::MIN_SUPPORTED_SCHEMA_VERSION..=Project::CURRENT_SCHEMA_VERSION)
        .contains(&schema_version)
    {
        return Err(IoError::UnsupportedSchemaVersion {
            context: "project.json",
            found: schema_version,
            supported: Project::CURRENT_SCHEMA_VERSION,
        });
    }

    let project: Project = serde_json::from_value(probe)
        .map_err(|e| IoError::InvalidProject(format!("invalid project.json schema: {e}")))?;

    let mut seen_ids = BTreeSet::new();
    let mut geometries = BTreeMap::new();

    for layer in &project.layers {
        validate_layer_id(&layer.id)?;
        if !seen_ids.insert(layer.id.clone()) {
            return Err(IoError::InvalidProject(format!(
                "duplicate layer id '{}'",
                layer.id
            )));
        }

        if layer.data_path.trim().is_empty() {
            return Err(IoError::InvalidProject(format!(
                "layer '{}' has empty data_path",
                layer.id
            )));
        }
        validate_safe_relative_path(&layer.data_path)?;

        if let Some(AssetOrigin::Internal { rel_path }) = &layer.source_origin {
            validate_safe_relative_path(rel_path)?;
        }

        let layer_path = internal_dir.join(&layer.data_path);
        if !layer_path.exists() {
            return Err(IoError::MissingLayerFile {
                layer_id: layer.id.clone(),
                path: layer.data_path.clone(),
            });
        }

        let bin = read_hvxbin_file(&layer_path)?;
        ensure_layer_geometry_compatible(&layer.id, layer.kind, bin.header.geometry_kind)?;
        geometries.insert(layer.id.clone(), bin.geometry);
    }

    for link in &project.external_links {
        if let AssetOrigin::Internal { rel_path } = &link.origin {
            validate_safe_relative_path(rel_path)?;
        }
    }

    let last_import_report = match &project.last_import_report_path {
        Some(rel_path) if !rel_path.trim().is_empty() => {
            validate_safe_relative_path(rel_path)?;
            let diag_path = internal_dir.join(rel_path);
            let raw = fs::read_to_string(&diag_path).map_err(|e| {
                IoError::InvalidProject(format!(
                    "failed to read diagnostic report '{}': {e}",
                    diag_path.display()
                ))
            })?;
            let report: DiagnosticReport = serde_json::from_str(&raw).map_err(|e| {
                IoError::InvalidProject(format!("malformed diagnostic report JSON: {e}"))
            })?;
            Some(report)
        }
        _ => {
            let default_path = internal_dir.join(Project::DEFAULT_DIAGNOSTICS_PATH);
            if default_path.exists() {
                let raw = fs::read_to_string(&default_path)?;
                let report: DiagnosticReport = serde_json::from_str(&raw).map_err(|e| {
                    IoError::InvalidProject(format!("malformed diagnostic report JSON: {e}"))
                })?;
                Some(report)
            } else {
                None
            }
        }
    };

    Ok(ProjectBundle {
        project,
        geometries,
        last_import_report,
    })
}

/// Resolve an `AssetOrigin` against `project_root`.
///
/// - `AssetOrigin::Internal`: strictly enforces path-traversal guards.
/// - `AssetOrigin::External`: checks `abs_path`, then falls back to `rel_path_hint`;
///   returns `ExternalLinkStatus::Missing` without error if absent on disk.
pub fn resolve_asset_path(
    project_root: &Path,
    origin: &AssetOrigin,
) -> Result<(PathBuf, ExternalLinkStatus), IoError> {
    match origin {
        AssetOrigin::Internal { rel_path } => {
            validate_safe_relative_path(rel_path)?;
            let resolved = project_root.join(rel_path);
            let status = if resolved.exists() {
                ExternalLinkStatus::Available
            } else {
                ExternalLinkStatus::Missing
            };
            Ok((resolved, status))
        }
        AssetOrigin::External {
            abs_path,
            rel_path_hint,
            ..
        } => {
            if !abs_path.trim().is_empty() {
                let abs = PathBuf::from(abs_path);
                if abs.exists() {
                    return Ok((abs, ExternalLinkStatus::Available));
                }
            }
            if let Some(hint) = rel_path_hint {
                if !hint.trim().is_empty() {
                    let candidate = project_root.join(hint);
                    if candidate.exists() {
                        return Ok((candidate, ExternalLinkStatus::Available));
                    }
                }
            }
            Ok((PathBuf::from(abs_path), ExternalLinkStatus::Missing))
        }
    }
}

/// Adopt (copy) an external file into `group/` or `imports/` (with optional subfolder)
/// on-demand using an atomic write. Never modifies `source_path` and never overwrites an
/// existing destination file silently.
pub fn adopt_external_asset(
    project_root: &Path,
    source_path: &Path,
    target_folder: AdoptTargetFolder,
    subfolder: Option<&str>,
    file_name_override: Option<&str>,
) -> Result<AssetOrigin, IoError> {
    if !source_path.is_file() {
        return Err(IoError::InvalidProject(format!(
            "source asset '{}' does not exist or is not a file",
            source_path.display()
        )));
    }

    let base_dir = match target_folder {
        AdoptTargetFolder::Group => PROJECT_GROUP_DIR,
        AdoptTargetFolder::Surface => PROJECT_SURFACE_DIR,
        AdoptTargetFolder::Imports => PROJECT_IMPORTS_DIR,
    };

    let mut rel_parts: Vec<String> = vec![base_dir.to_string()];

    if let Some(sub) = subfolder {
        let trimmed = sub.trim();
        if !trimmed.is_empty() {
            validate_safe_relative_path(trimmed)?;
            for seg in trimmed.split(['/', '\\']) {
                if !seg.is_empty() && seg != "." {
                    rel_parts.push(seg.to_string());
                }
            }
        }
    }

    let file_name = match file_name_override {
        Some(name) if !name.trim().is_empty() => {
            let trimmed = name.trim();
            validate_single_file_name(trimmed)?;
            trimmed.to_string()
        }
        _ => {
            let raw = source_path
                .file_name()
                .ok_or_else(|| {
                    IoError::InvalidProject(format!(
                        "source asset '{}' has no filename",
                        source_path.display()
                    ))
                })?
                .to_string_lossy()
                .into_owned();
            validate_single_file_name(&raw)?;
            raw
        }
    };

    rel_parts.push(file_name);
    let rel_path = rel_parts.join("/");
    validate_safe_relative_path(&rel_path)?;

    let dest_path = project_root.join(&rel_path);
    if dest_path.exists() {
        return Err(IoError::InvalidProject(format!(
            "target asset '{rel_path}' already exists in project"
        )));
    }

    let bytes = fs::read(source_path)?;
    write_bytes_atomic_sibling(&dest_path, &bytes)?;

    Ok(AssetOrigin::Internal { rel_path })
}

/// Adopt an external Mincom `.dgn` file into `group/` by converting it into a native
/// compressed `.hvxgrp` container (never modifying the source `.dgn`).
pub fn adopt_dgn_as_hvxgrp(
    project_root: &Path,
    source_dgn_path: &Path,
    subfolder: Option<&str>,
    file_name_override: Option<&str>,
) -> Result<(AssetOrigin, crate::hvxgrp::HvxGrpIndex), IoError> {
    if !source_dgn_path.is_file() {
        return Err(IoError::InvalidProject(format!(
            "source .dgn '{}' does not exist or is not a file",
            source_dgn_path.display()
        )));
    }

    let mut rel_parts: Vec<String> = vec![PROJECT_GROUP_DIR.to_string()];
    if let Some(sub) = subfolder {
        let trimmed = sub.trim();
        if !trimmed.is_empty() {
            validate_safe_relative_path(trimmed)?;
            for seg in trimmed.split(['/', '\\']) {
                if !seg.is_empty() && seg != "." {
                    rel_parts.push(seg.to_string());
                }
            }
        }
    }

    let raw_name = match file_name_override {
        Some(name) if !name.trim().is_empty() => {
            let trimmed = name.trim();
            validate_single_file_name(trimmed)?;
            trimmed.to_string()
        }
        _ => {
            let stem = source_dgn_path
                .file_stem()
                .ok_or_else(|| {
                    IoError::InvalidProject(format!(
                        "source .dgn '{}' has no filename",
                        source_dgn_path.display()
                    ))
                })?
                .to_string_lossy()
                .into_owned();
            validate_single_file_name(&stem)?;
            stem
        }
    };

    let hvxgrp_name = if raw_name.to_ascii_lowercase().ends_with(".hvxgrp") {
        raw_name
    } else if raw_name.to_ascii_lowercase().ends_with(".dgn") {
        format!("{}.hvxgrp", &raw_name[..raw_name.len() - 4])
    } else {
        format!("{raw_name}.hvxgrp")
    };
    validate_single_file_name(&hvxgrp_name)?;

    rel_parts.push(hvxgrp_name);
    let rel_path = rel_parts.join("/");
    validate_safe_relative_path(&rel_path)?;

    let dest_path = project_root.join(&rel_path);
    if dest_path.exists() {
        return Err(IoError::InvalidProject(format!(
            "target group '{rel_path}' already exists in project"
        )));
    }

    let backup_dir = project_root
        .join(HAVEX_INTERNAL_DIR)
        .join(PROJECT_BACKUPS_DIR);
    let safe_opts = crate::safe_write::SafeWriteOptions {
        backup_dir: Some(backup_dir),
        max_backups: crate::safe_write::DEFAULT_MAX_BACKUPS,
        expected_fingerprint: None,
    };
    let (index, _fp) =
        crate::hvxgrp::convert_dgn_file_to_hvxgrp(source_dgn_path, &dest_path, &safe_opts)?;

    Ok((AssetOrigin::Internal { rel_path }, index))
}

/// Ensure the on-demand export directory (`exports/` or `reports/`) exists and return its path.
pub fn ensure_export_dir(
    project_root: &Path,
    category: ExportCategory,
) -> Result<PathBuf, IoError> {
    let sub = match category {
        ExportCategory::CadDxf => PROJECT_EXPORTS_DIR,
        ExportCategory::ReportCsvOrExcel => PROJECT_REPORTS_DIR,
    };
    let dir = project_root.join(sub);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Scan the physical project workspace tree for Project Explorer, ignoring `.havex/`, `.git/`,
/// hidden dot-entries, and temporary `*.tmp` files.
pub fn list_project_workspace_entries(
    project_root: &Path,
    _mode: ProjectMode,
) -> Result<Vec<ProjectFsEntry>, IoError> {
    if !project_root.is_dir() {
        return Err(IoError::InvalidProject(format!(
            "project root '{}' is not a directory",
            project_root.display()
        )));
    }
    scan_dir_recursive(project_root, "")
}

fn scan_dir_recursive(dir: &Path, rel_prefix: &str) -> Result<Vec<ProjectFsEntry>, IoError> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if should_skip_workspace_entry(&name) {
            continue;
        }
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let rel_path = if rel_prefix.is_empty() {
            name.clone()
        } else {
            format!("{rel_prefix}/{name}")
        };

        if file_type.is_dir() {
            let children = scan_dir_recursive(&entry.path(), &rel_path)?;
            entries.push(ProjectFsEntry {
                name,
                rel_path,
                is_dir: true,
                size_bytes: None,
                children,
            });
        } else if file_type.is_file() {
            let size_bytes = entry.metadata().ok().map(|m| m.len());
            entries.push(ProjectFsEntry {
                name,
                rel_path,
                is_dir: false,
                size_bytes,
                children: Vec::new(),
            });
        }
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

fn should_skip_workspace_entry(name: &str) -> bool {
    name == HAVEX_INTERNAL_DIR
        || name == ".git"
        || name == MINESCAPE_PROJECT_FILE
        || name.starts_with('.')
        || name.ends_with(".tmp")
        || Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case(HAVEX_LAUNCHER_EXT))
}

fn validate_layer_id(id: &str) -> Result<(), IoError> {
    if id.trim().is_empty() {
        return Err(IoError::InvalidProject(
            "layer id must not be empty".to_string(),
        ));
    }
    if id.contains('/') || id.contains('\\') || id.contains("..") {
        return Err(IoError::InvalidProject(format!(
            "layer id '{id}' contains disallowed path characters"
        )));
    }
    Ok(())
}

fn validate_single_file_name(name: &str) -> Result<(), IoError> {
    if name.trim().is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || has_windows_drive_prefix(name)
    {
        return Err(IoError::InvalidProject(format!(
            "invalid file name '{name}'"
        )));
    }
    Ok(())
}

/// Strictly validate that `rel` is a safe relative path within the project root.
/// Rejects empty paths, NUL bytes, leading `/` or `\`, Windows drive prefixes (`C:...`),
/// and any `..` traversal component across both `/` and `\` separators.
pub(crate) fn validate_safe_relative_path(rel: &str) -> Result<(), IoError> {
    if rel.trim().is_empty() || rel.contains('\0') {
        return Err(IoError::InvalidProject(format!(
            "path '{rel}' must be a non-empty relative path"
        )));
    }
    if rel.starts_with('/') || rel.starts_with('\\') || has_windows_drive_prefix(rel) {
        return Err(IoError::InvalidProject(format!(
            "path '{rel}' must be relative to project folder"
        )));
    }
    for segment in rel.split(['/', '\\']) {
        if segment == ".." {
            return Err(IoError::InvalidProject(format!(
                "path '{rel}' escapes project directory"
            )));
        }
    }

    let p = Path::new(rel);
    if p.is_absolute() {
        return Err(IoError::InvalidProject(format!(
            "path '{rel}' must be relative to project folder"
        )));
    }
    for comp in p.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(IoError::InvalidProject(format!(
                    "path '{rel}' escapes project directory"
                )));
            }
        }
    }
    Ok(())
}

fn has_windows_drive_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn ensure_layer_geometry_compatible(
    layer_id: &str,
    layer_kind: LayerKind,
    geom_kind: HvxGeometryKind,
) -> Result<(), IoError> {
    let expected = match layer_kind {
        LayerKind::SurfaceTin | LayerKind::RawMesh => HvxGeometryKind::TinMesh,
        LayerKind::PointCloud => HvxGeometryKind::PointCloud,
        LayerKind::StringSet => HvxGeometryKind::StringSet,
        LayerKind::BoundaryPolygon => HvxGeometryKind::BoundaryPolygon,
    };
    if expected != geom_kind {
        return Err(IoError::InvalidProject(format!(
            "layer '{layer_id}' kind {layer_kind:?} incompatible with .hvxbin geometry_kind {geom_kind:?}"
        )));
    }
    Ok(())
}

fn write_hvxbin_atomic(
    target: &Path,
    geometry: &HvxGeometry,
    origin_offset: Option<[f64; 3]>,
) -> Result<(), IoError> {
    let tmp = build_sibling_temp_path(target);
    let write_res = (|| -> Result<(), IoError> {
        let file = File::create(&tmp)?;
        let mut writer = BufWriter::new(file);
        write_hvxbin_writer(&mut writer, geometry, origin_offset, DEFAULT_ZSTD_LEVEL)?;
        writer.flush()?;
        let inner = writer
            .into_inner()
            .map_err(|e| IoError::Io(e.into_error()))?;
        inner.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(IoError::Io(err));
    }
    Ok(())
}
