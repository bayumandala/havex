//! Local persistence for named GPS calibration presets (`%LOCALAPPDATA%\Havex\gps_presets.json`).
//!
//! Presets are stored per-machine outside `.havex/` project folders so sensitive
//! site coordinate offsets are never accidentally bundled when sharing projects.

use crate::error::IoError;
use crate::safe_write::write_bytes_atomic_sibling;
use havex_domain::{GpsPresetStore, GPS_PRESET_STORE_SCHEMA_VERSION};
use std::fs;
use std::path::{Path, PathBuf};

/// Return the default per-machine path for `gps_presets.json`.
///
/// Uses `%LOCALAPPDATA%\Havex\gps_presets.json` on Windows (when `LOCALAPPDATA` is set
/// and non-empty), falling back to `.local/gps_presets.json`.
pub fn default_gps_presets_path() -> PathBuf {
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        if !local_app_data.is_empty() {
            return PathBuf::from(local_app_data)
                .join("Havex")
                .join("gps_presets.json");
        }
    }
    PathBuf::from(".local").join("gps_presets.json")
}

/// Load `GpsPresetStore` from `path`. Returns an empty default store if `path` does not exist.
pub fn load_gps_presets(path: &Path) -> Result<GpsPresetStore, IoError> {
    if !path.exists() {
        return Ok(GpsPresetStore::default());
    }
    let raw = fs::read_to_string(path)?;
    let store: GpsPresetStore = serde_json::from_str(&raw).map_err(|e| {
        IoError::InvalidConfig(format!(
            "failed to parse GPS presets JSON '{}': {e}",
            path.display()
        ))
    })?;
    if store.schema_version != GPS_PRESET_STORE_SCHEMA_VERSION {
        return Err(IoError::UnsupportedSchemaVersion {
            context: "gps_presets",
            found: store.schema_version,
            supported: GPS_PRESET_STORE_SCHEMA_VERSION,
        });
    }
    for entry in &store.presets {
        if entry.name.trim().is_empty() {
            return Err(IoError::InvalidConfig(
                "GPS preset entry has empty name".to_string(),
            ));
        }
        entry.calibration.validate().map_err(|e| {
            IoError::InvalidConfig(format!("invalid GPS preset '{}': {e}", entry.name))
        })?;
    }
    Ok(store)
}

/// Atomically persist `GpsPresetStore` to `path` via temp sibling + `sync_all` + rename.
pub fn save_gps_presets(path: &Path, store: &GpsPresetStore) -> Result<(), IoError> {
    if store.schema_version != GPS_PRESET_STORE_SCHEMA_VERSION {
        return Err(IoError::UnsupportedSchemaVersion {
            context: "gps_presets",
            found: store.schema_version,
            supported: GPS_PRESET_STORE_SCHEMA_VERSION,
        });
    }
    for entry in &store.presets {
        if entry.name.trim().is_empty() {
            return Err(IoError::InvalidConfig(
                "GPS preset entry has empty name".to_string(),
            ));
        }
        entry.calibration.validate().map_err(|e| {
            IoError::InvalidConfig(format!("invalid GPS preset '{}': {e}", entry.name))
        })?;
    }
    let bytes = serde_json::to_vec_pretty(store)
        .map_err(|e| IoError::InvalidConfig(format!("failed to serialize GPS presets: {e}")))?;
    write_bytes_atomic_sibling(path, &bytes)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use havex_domain::GeoRefCalibration;

    #[test]
    fn load_missing_returns_empty_store() {
        let dir = std::env::temp_dir().join(format!("havex_gps_missing_{}", std::process::id()));
        let path = dir.join("nonexistent_gps_presets.json");
        let store = load_gps_presets(&path).unwrap();
        assert_eq!(store, GpsPresetStore::default());
    }

    #[test]
    fn save_and_reload_round_trip() {
        let dir = std::env::temp_dir().join(format!("havex_gps_rt_{}", std::process::id()));
        let path = dir.join("gps_presets.json");
        let mut store = GpsPresetStore::default();
        store
            .upsert(
                "site_a",
                GeoRefCalibration {
                    utm_zone: 50,
                    hemisphere: 'S',
                    dx_m: -12.3456,
                    dy_m: 45.6789,
                    calibration_method: "benchmark_translation".to_string(),
                    max_residual_m: 0.08,
                    control_points_count: 3,
                },
            )
            .unwrap();
        store.active_preset = Some("site_a".to_string());

        save_gps_presets(&path, &store).unwrap();
        let loaded = load_gps_presets(&path).unwrap();
        assert_eq!(loaded, store);

        let _ = fs::remove_dir_all(&dir);
    }
}
