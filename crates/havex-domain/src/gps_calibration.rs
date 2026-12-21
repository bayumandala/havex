use havex_geom::{normalize_utm_hemisphere, utm_epsg, BenchmarkFitResult};
use serde::{Deserialize, Serialize};

/// Current schema version for `%LOCALAPPDATA%\Havex\gps_presets.json`.
pub const GPS_PRESET_STORE_SCHEMA_VERSION: u32 = 1;

/// WGS84 UTM translation calibration mapping GPS coordinates to local mine coordinates:
/// `E_map = E_utm(lat, lon) + dx_m`, `N_map = N_utm(lat, lon) + dy_m`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeoRefCalibration {
    pub utm_zone: u8,
    pub hemisphere: char,
    pub dx_m: f64,
    pub dy_m: f64,
    pub calibration_method: String,
    pub max_residual_m: f64,
    pub control_points_count: usize,
}

impl Default for GeoRefCalibration {
    fn default() -> Self {
        Self {
            utm_zone: 50,
            hemisphere: 'S',
            dx_m: 0.0,
            dy_m: 0.0,
            calibration_method: "manual_offset".to_string(),
            max_residual_m: 0.0,
            control_points_count: 0,
        }
    }
}

impl GeoRefCalibration {
    /// Construct a `GeoRefCalibration` from a `havex_geom::BenchmarkFitResult`.
    pub fn from_benchmark_fit(fit: BenchmarkFitResult) -> Self {
        Self {
            utm_zone: fit.utm_zone,
            hemisphere: fit.hemisphere,
            dx_m: fit.dx_m,
            dy_m: fit.dy_m,
            calibration_method: "benchmark_translation".to_string(),
            max_residual_m: fit.max_residual_m,
            control_points_count: fit.control_points_count,
        }
    }

    /// Validate all calibration parameters, returning a descriptive error message on failure.
    pub fn validate(&self) -> Result<(), String> {
        utm_epsg(self.utm_zone, self.hemisphere).map_err(|e| e.to_string())?;
        if !self.dx_m.is_finite() || !self.dy_m.is_finite() {
            return Err("dx_m and dy_m must be finite numbers".to_string());
        }
        if !self.max_residual_m.is_finite() || self.max_residual_m < 0.0 {
            return Err("max_residual_m must be finite and >= 0".to_string());
        }
        if self.calibration_method.trim().is_empty() {
            return Err("calibration_method must not be empty".to_string());
        }
        Ok(())
    }

    /// Return the normalized uppercase hemisphere (`'N'` or `'S'`).
    pub fn normalized_hemisphere(&self) -> Result<char, String> {
        normalize_utm_hemisphere(self.hemisphere).map_err(|e| e.to_string())
    }

    /// Return the WGS84 UTM EPSG code (`326xx` for `'N'`, `327xx` for `'S'`).
    pub fn crs_epsg(&self) -> Result<u32, String> {
        self.validate()?;
        utm_epsg(self.utm_zone, self.hemisphere).map_err(|e| e.to_string())
    }
}

/// Named GPS calibration preset stored locally per machine (never inside `.havex/`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpsPresetEntry {
    pub name: String,
    pub calibration: GeoRefCalibration,
}

/// Local store of named GPS calibration presets (`%LOCALAPPDATA%\Havex\gps_presets.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpsPresetStore {
    pub schema_version: u32,
    pub active_preset: Option<String>,
    pub presets: Vec<GpsPresetEntry>,
}

impl Default for GpsPresetStore {
    fn default() -> Self {
        Self {
            schema_version: GPS_PRESET_STORE_SCHEMA_VERSION,
            active_preset: None,
            presets: Vec::new(),
        }
    }
}

impl GpsPresetStore {
    /// Look up a preset by exact name.
    pub fn get(&self, name: &str) -> Option<&GpsPresetEntry> {
        self.presets.iter().find(|p| p.name == name)
    }

    /// Return the currently active preset's calibration, if set and present.
    pub fn active_calibration(&self) -> Option<&GeoRefCalibration> {
        let active = self.active_preset.as_deref()?;
        self.get(active).map(|e| &e.calibration)
    }

    /// Insert or update a named preset after validating its calibration.
    pub fn upsert(
        &mut self,
        name: impl Into<String>,
        calibration: GeoRefCalibration,
    ) -> Result<(), String> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err("preset name must not be empty".to_string());
        }
        calibration.validate()?;
        if let Some(existing) = self.presets.iter_mut().find(|p| p.name == name) {
            existing.calibration = calibration;
        } else {
            self.presets.push(GpsPresetEntry { name, calibration });
        }
        Ok(())
    }

    /// Remove a preset by name, clearing `active_preset` if it referenced the removed entry.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.presets.len();
        self.presets.retain(|p| p.name != name);
        let removed = self.presets.len() != before;
        if removed && self.active_preset.as_deref() == Some(name) {
            self.active_preset = None;
        }
        removed
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn georef_validation_and_epsg() {
        let cal = GeoRefCalibration::default();
        assert_eq!(cal.crs_epsg().unwrap(), 32_750);

        let north = GeoRefCalibration {
            utm_zone: 49,
            hemisphere: 'n',
            ..GeoRefCalibration::default()
        };
        assert_eq!(north.crs_epsg().unwrap(), 32_649);
        assert_eq!(north.normalized_hemisphere().unwrap(), 'N');

        let bad_zone = GeoRefCalibration {
            utm_zone: 0,
            ..GeoRefCalibration::default()
        };
        assert!(bad_zone.validate().is_err());

        let bad_hemi = GeoRefCalibration {
            hemisphere: 'E',
            ..GeoRefCalibration::default()
        };
        assert!(bad_hemi.validate().is_err());

        let bad_dx = GeoRefCalibration {
            dx_m: f64::NAN,
            ..GeoRefCalibration::default()
        };
        assert!(bad_dx.validate().is_err());

        let bad_res = GeoRefCalibration {
            max_residual_m: -0.1,
            ..GeoRefCalibration::default()
        };
        assert!(bad_res.validate().is_err());
    }

    #[test]
    fn preset_store_upsert_active_and_remove() {
        let mut store = GpsPresetStore::default();
        let cal = GeoRefCalibration {
            dx_m: 12.5,
            dy_m: -4.25,
            ..GeoRefCalibration::default()
        };
        store.upsert("site_a", cal.clone()).unwrap();
        store.active_preset = Some("site_a".to_string());
        assert_eq!(store.active_calibration(), Some(&cal));

        assert!(store.remove("site_a"));
        assert!(store.active_preset.is_none());
        assert!(store.active_calibration().is_none());
    }
}
