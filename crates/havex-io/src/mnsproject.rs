//! Read-only parser for MineScape `.mnsproject` metadata files.

use crate::error::IoError;
use std::fs;
use std::path::Path;

/// Parsed metadata from a MineScape `.mnsproject` file.
#[derive(Debug, Clone, PartialEq)]
pub struct MnsProjectMeta {
    pub description: Option<String>,
    pub version: Option<String>,
    /// Full `f64` UTM project origin `[MNS_ORIGINX, MNS_ORIGINY, MNS_ORIGINZ]`.
    pub origin: Option<[f64; 3]>,
    pub dgn_unit: Option<String>,
    pub quadrant: Option<i32>,
}

/// Parse `.mnsproject` text content in memory without touching the filesystem.
pub fn parse_mnsproject_str(content: &str) -> Result<MnsProjectMeta, IoError> {
    parse_mnsproject_with_path(content, Path::new(".mnsproject"))
}

/// Read and parse a `.mnsproject` file from disk (strictly read-only).
pub fn parse_mnsproject_file(path: &Path) -> Result<MnsProjectMeta, IoError> {
    let content = fs::read_to_string(path)?;
    parse_mnsproject_with_path(&content, path)
}

fn parse_mnsproject_with_path(content: &str, path: &Path) -> Result<MnsProjectMeta, IoError> {
    let content = content.strip_prefix('\u{FEFF}').unwrap_or(content);

    let mut description: Option<String> = None;
    let mut version: Option<String> = None;
    let mut origin_x: Option<f64> = None;
    let mut origin_y: Option<f64> = None;
    let mut origin_z: Option<f64> = None;
    let mut dgn_unit: Option<String> = None;
    let mut quadrant: Option<i32> = None;

    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let line = strip_inline_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }

        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };

        let key = raw_key.trim().to_ascii_uppercase();
        let val = unquote_value(raw_val.trim());

        match key.as_str() {
            "MNS_DESCRIPTION" => {
                if !val.is_empty() {
                    description = Some(val.to_string());
                }
            }
            "MNS_VERSION" => {
                if !val.is_empty() {
                    version = Some(val.to_string());
                }
            }
            "MNS_ORIGINX" => {
                origin_x = Some(parse_finite_f64(val, "MNS_ORIGINX", line_no, path)?);
            }
            "MNS_ORIGINY" => {
                origin_y = Some(parse_finite_f64(val, "MNS_ORIGINY", line_no, path)?);
            }
            "MNS_ORIGINZ" => {
                origin_z = Some(parse_finite_f64(val, "MNS_ORIGINZ", line_no, path)?);
            }
            "MNS_DGNUNIT" => {
                if !val.is_empty() {
                    dgn_unit = Some(val.to_string());
                }
            }
            "MNS_QUADRANT" => {
                let parsed = val.parse::<i32>().map_err(|e| IoError::InvalidMnsProject {
                    path: path.to_path_buf(),
                    reason: format!("line {line_no}: invalid MNS_QUADRANT '{val}': {e}"),
                })?;
                quadrant = Some(parsed);
            }
            _ => {}
        }
    }

    let origin = match (origin_x, origin_y, origin_z) {
        (Some(x), Some(y), z) => Some([x, y, z.unwrap_or(0.0)]),
        (None, None, None) => None,
        _ => {
            return Err(IoError::InvalidMnsProject {
                path: path.to_path_buf(),
                reason: "incomplete MNS_ORIGIN coordinates (both MNS_ORIGINX and MNS_ORIGINY are required)".to_string(),
            });
        }
    };

    Ok(MnsProjectMeta {
        description,
        version,
        origin,
        dgn_unit,
        quadrant,
    })
}

fn strip_inline_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    for (byte_idx, ch) in line.char_indices() {
        match ch {
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..byte_idx],
            _ => {}
        }
    }
    line
}

fn unquote_value(val: &str) -> &str {
    if val.len() >= 2
        && ((val.starts_with('"') && val.ends_with('"'))
            || (val.starts_with('\'') && val.ends_with('\'')))
    {
        &val[1..val.len() - 1]
    } else {
        val
    }
}

fn parse_finite_f64(val: &str, key: &str, line_no: usize, path: &Path) -> Result<f64, IoError> {
    let parsed = val.parse::<f64>().map_err(|e| IoError::InvalidMnsProject {
        path: path.to_path_buf(),
        reason: format!("line {line_no}: invalid {key} '{val}': {e}"),
    })?;
    if !parsed.is_finite() {
        return Err(IoError::InvalidMnsProject {
            path: path.to_path_buf(),
            reason: format!("line {line_no}: non-finite {key} '{val}'"),
        });
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_mnsproject_with_bom_crlf_quotes_and_comments() {
        let raw = "\u{FEFF}# MineScape project header\r\n\
                   MNS_DESCRIPTION = \"Pit 8-14 #Sep26\" # inline comment\r\n\
                   MNS_VERSION = 5.7\r\n\
                   MNS_ORIGINX = 422857.125\r\n\
                   MNS_ORIGINY = 9693835.625\r\n\
                   MNS_ORIGINZ = 12.5\r\n\
                   MNS_DGNUNIT = \"Metres\"\r\n\
                   MNS_QUADRANT = 1\r\n\
                   MNS_UNKNOWN_KEY = ignored\r\n";

        let meta = parse_mnsproject_str(raw);
        assert!(meta.is_ok(), "unexpected error: {meta:?}");
        if let Ok(meta) = meta {
            assert_eq!(meta.description.as_deref(), Some("Pit 8-14 #Sep26"));
            assert_eq!(meta.version.as_deref(), Some("5.7"));
            assert_eq!(meta.origin, Some([422_857.125, 9_693_835.625, 12.5]));
            assert_eq!(meta.dgn_unit.as_deref(), Some("Metres"));
            assert_eq!(meta.quadrant, Some(1));
        }
    }

    #[test]
    fn rejects_invalid_numeric_origin() {
        let raw = "MNS_ORIGINX = not_a_number\nMNS_ORIGINY = 9693835\n";
        let err = parse_mnsproject_str(raw);
        assert!(matches!(err, Err(IoError::InvalidMnsProject { .. })));
    }

    #[test]
    fn rejects_incomplete_origin_xy() {
        let raw = "MNS_ORIGINX = 422857\n";
        let err = parse_mnsproject_str(raw);
        assert!(matches!(err, Err(IoError::InvalidMnsProject { .. })));
    }
}
