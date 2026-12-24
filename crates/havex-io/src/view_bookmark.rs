//! Portable `.hvxview` camera bookmark file I/O (JSON, full `f64` UTM precision).

use crate::error::IoError;
use havex_domain::{CameraBookmark, ViewBookmarkFile, HVXVIEW_SCHEMA_VERSION};
use std::fs;
use std::path::Path;

/// Save camera bookmarks to a `.hvxview` JSON file.
pub fn save_view_bookmarks_hvxview(
    path: &Path,
    bookmarks: &[CameraBookmark],
) -> Result<usize, IoError> {
    let file = ViewBookmarkFile::new(bookmarks.to_vec());
    let json = serde_json::to_string_pretty(&file)
        .map_err(|e| IoError::InvalidConfig(format!("failed to serialize .hvxview: {e}")))?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(path, json)?;
    Ok(file.bookmarks.len())
}

/// Load and sanitize camera bookmarks from a `.hvxview` JSON file.
pub fn load_view_bookmarks_hvxview(path: &Path) -> Result<Vec<CameraBookmark>, IoError> {
    let text = fs::read_to_string(path)?;
    let parsed: ViewBookmarkFile = serde_json::from_str(&text)
        .map_err(|e| IoError::InvalidConfig(format!("invalid .hvxview JSON: {e}")))?;
    if parsed.schema_version > HVXVIEW_SCHEMA_VERSION {
        return Err(IoError::UnsupportedSchemaVersion {
            context: ".hvxview",
            found: parsed.schema_version,
            supported: HVXVIEW_SCHEMA_VERSION,
        });
    }
    Ok(parsed.sanitized().bookmarks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use havex_domain::ViewportProjection;

    #[test]
    fn hvxview_save_and_load_roundtrip() -> Result<(), IoError> {
        let dir = std::env::temp_dir().join(format!("havex_hvxview_test_{}", std::process::id()));
        let path = dir.join("pit_views.hvxview");
        let input = vec![CameraBookmark {
            name: "Pit South Isometric".to_string(),
            target_world: [542_000.125, 9_876_500.75, 110.5],
            distance: 450.0,
            yaw_rad: std::f64::consts::FRAC_PI_4,
            pitch_rad: std::f64::consts::FRAC_1_SQRT_2.atan(),
            projection: ViewportProjection::Perspective,
        }];

        let written = save_view_bookmarks_hvxview(&path, &input)?;
        assert_eq!(written, 1);

        let loaded = load_view_bookmarks_hvxview(&path)?;
        assert_eq!(loaded, input);

        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(&dir);
        Ok(())
    }

    #[test]
    fn hvxview_rejects_future_schema_version() -> Result<(), IoError> {
        let dir = std::env::temp_dir().join(format!("havex_hvxview_future_{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let path = dir.join("future.hvxview");
        fs::write(&path, r#"{"schema_version": 99, "bookmarks": []}"#)?;

        let result = load_view_bookmarks_hvxview(&path);
        assert!(matches!(
            result,
            Err(IoError::UnsupportedSchemaVersion {
                context: ".hvxview",
                found: 99,
                supported: HVXVIEW_SCHEMA_VERSION,
            })
        ));

        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(&dir);
        Ok(())
    }
}
