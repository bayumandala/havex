//! Folder-based `.havex/` project persistence (`project.json`, `diagnostics/`, `layers/*.hvxbin`).

use crate::diagnostics::DiagnosticReport;
use crate::error::IoError;
use crate::hvxbin::{
    read_hvxbin_file, write_hvxbin_writer, HvxGeometry, HvxGeometryKind, DEFAULT_ZSTD_LEVEL,
};
use havex_domain::{LayerKind, Project};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

/// Manifest filename inside a `.havex/` project directory.
pub const PROJECT_MANIFEST_FILE: &str = "project.json";
/// Subdirectory storing `.hvxbin` geometry files.
pub const PROJECT_LAYERS_DIR: &str = "layers";
/// Subdirectory storing diagnostic reports.
pub const PROJECT_DIAGNOSTICS_DIR: &str = "diagnostics";

/// Complete in-memory representation of a `.havex/` project folder.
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

/// Save a `ProjectBundle` into a `.havex/` folder with safe atomic writes.
pub fn save_project(project_dir: &Path, bundle: &ProjectBundle) -> Result<(), IoError> {
    if bundle.project.schema_version != Project::CURRENT_SCHEMA_VERSION {
        return Err(IoError::UnsupportedSchemaVersion {
            context: "project.json",
            found: bundle.project.schema_version,
            supported: Project::CURRENT_SCHEMA_VERSION,
        });
    }

    let mut manifest = bundle.project.clone();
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

        let geom = bundle.geometries.get(&layer.id).ok_or_else(|| {
            IoError::InvalidProject(format!(
                "missing geometry payload in bundle for layer '{}'",
                layer.id
            ))
        })?;
        ensure_layer_geometry_compatible(&layer.id, layer.kind, geom.kind())?;
    }

    fs::create_dir_all(project_dir)?;
    fs::create_dir_all(project_dir.join(PROJECT_LAYERS_DIR))?;

    for layer in &manifest.layers {
        let geom = bundle.geometries.get(&layer.id).ok_or_else(|| {
            IoError::InvalidProject(format!("missing geometry for layer '{}'", layer.id))
        })?;
        let target_path = project_dir.join(&layer.data_path);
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
        let diag_path = project_dir.join(&rel_diag);
        if let Some(parent) = diag_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let diag_json = serde_json::to_vec_pretty(report).map_err(|e| {
            IoError::InvalidProject(format!("failed to serialize diagnostic report: {e}"))
        })?;
        write_bytes_atomic(&diag_path, &diag_json)?;
    }

    let manifest_json = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| IoError::InvalidProject(format!("failed to serialize project.json: {e}")))?;
    write_bytes_atomic(&project_dir.join(PROJECT_MANIFEST_FILE), &manifest_json)?;

    Ok(())
}

/// Load a `.havex/` project folder from disk with strict schema and layer validation.
pub fn load_project(project_dir: &Path) -> Result<ProjectBundle, IoError> {
    let manifest_path = project_dir.join(PROJECT_MANIFEST_FILE);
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
    if schema_version != Project::CURRENT_SCHEMA_VERSION {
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

        let layer_path = project_dir.join(&layer.data_path);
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

    let last_import_report = match &project.last_import_report_path {
        Some(rel_path) if !rel_path.trim().is_empty() => {
            validate_safe_relative_path(rel_path)?;
            let diag_path = project_dir.join(rel_path);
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
            let default_path = project_dir.join(Project::DEFAULT_DIAGNOSTICS_PATH);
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

fn validate_safe_relative_path(rel: &str) -> Result<(), IoError> {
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

fn temp_sibling_path(target: &Path) -> PathBuf {
    let mut tmp = target.as_os_str().to_os_string();
    tmp.push(".tmp");
    PathBuf::from(tmp)
}

fn write_bytes_atomic(target: &Path, bytes: &[u8]) -> Result<(), IoError> {
    let tmp = temp_sibling_path(target);
    {
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    if let Err(err) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(IoError::Io(err));
    }
    Ok(())
}

fn write_hvxbin_atomic(
    target: &Path,
    geometry: &HvxGeometry,
    origin_offset: Option<[f64; 3]>,
) -> Result<(), IoError> {
    let tmp = temp_sibling_path(target);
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
