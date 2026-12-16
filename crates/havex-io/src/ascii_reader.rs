use crate::diagnostics::{DiagnosticReport, Severity};
use crate::dxf_reader::RawImportData;
use crate::error::IoError;
use havex_geom::{Polyline3D, Vec3};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

/// Field delimiter mode for ASCII/CSV/`.dat` parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delimiter {
    Auto,
    Comma,
    Semicolon,
    Tab,
    Whitespace,
}

/// Zero-based column indices for ASCII/CSV/`.dat` parsing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsciiColumnMap {
    pub x_col: usize,
    pub y_col: usize,
    pub z_col: usize,
    pub layer_col: Option<usize>,
    pub string_id_col: Option<usize>,
}

/// Configuration for flexible ASCII/CSV and mining `.dat` survey presets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsciiFormatConfig {
    pub delimiter: Delimiter,
    pub columns: AsciiColumnMap,
    /// Skip the first non-comment, non-empty line as header (if `None`, auto-detects non-numeric header).
    pub has_header: Option<bool>,
    pub comment_prefixes: Vec<String>,
    /// Recognize mining `.dat` string breaks (`END` or `0,0,0` / `0 0 0`).
    pub dat_string_break: bool,
    pub default_layer: String,
}

impl AsciiFormatConfig {
    /// Standard CSV XYZ preset (`X, Y, Z[, Code/Layer[, StringID]]`).
    pub fn csv_xyz() -> Self {
        Self {
            delimiter: Delimiter::Auto,
            columns: AsciiColumnMap {
                x_col: 0,
                y_col: 1,
                z_col: 2,
                layer_col: None,
                string_id_col: None,
            },
            has_header: None,
            comment_prefixes: vec!["#".to_string(), "//".to_string(), "!".to_string()],
            dat_string_break: false,
            default_layer: "ASCII".to_string(),
        }
    }

    /// Mining `.dat` survey preset (`StringID, X, Y, Z[, Code]`) with `END` and `0,0,0` string breaks.
    pub fn dat_survey() -> Self {
        Self {
            delimiter: Delimiter::Auto,
            columns: AsciiColumnMap {
                x_col: 1,
                y_col: 2,
                z_col: 3,
                layer_col: Some(4),
                string_id_col: Some(0),
            },
            has_header: None,
            comment_prefixes: vec!["#".to_string(), "//".to_string(), "!".to_string()],
            dat_string_break: true,
            default_layer: "DAT".to_string(),
        }
    }
}

/// Read an ASCII/CSV/`.dat` file from disk.
pub fn read_ascii_file(
    path: &Path,
    config: &AsciiFormatConfig,
) -> Result<(RawImportData, DiagnosticReport), IoError> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    read_ascii_reader(reader, config)
}

/// Read an ASCII/CSV/`.dat` stream using `BufRead`.
pub fn read_ascii_reader<R: BufRead>(
    mut reader: R,
    config: &AsciiFormatConfig,
) -> Result<(RawImportData, DiagnosticReport), IoError> {
    let format_label = if config.dat_string_break {
        "Mining DAT"
    } else {
        "ASCII/CSV"
    };
    let mut data = RawImportData::default();
    let mut report = DiagnosticReport::new(format_label);

    let mut line_buf = String::new();
    let mut line_num: usize = 0;
    let mut saw_first_data_candidate = false;

    // Active polyline accumulation when `string_id_col` or `dat_string_break` is enabled.
    let mut active_string: Option<(String, Option<String>, Vec<Vec3>)> = None;

    let flush_string = |active: &mut Option<(String, Option<String>, Vec<Vec3>)>,
                        data: &mut RawImportData,
                        report: &mut DiagnosticReport| {
        if let Some((layer, sid, verts)) = active.take() {
            if verts.len() >= 2 {
                data.strings.polylines.push(Polyline3D {
                    vertices: verts,
                    closed: false,
                    layer: layer.clone(),
                    string_id: sid,
                });
                report.layers.entry(layer).or_default().polylines += 1;
            } else if let Some(&pt) = verts.first() {
                data.points.push(pt, layer.clone());
                report.layers.entry(layer).or_default().points += 1;
            }
        }
    };

    loop {
        line_buf.clear();
        let n = reader.read_line(&mut line_buf)?;
        if n == 0 {
            break;
        }
        line_num += 1;

        let mut line = line_buf.trim_end_matches(['\r', '\n']);
        if line_num == 1 {
            if let Some(stripped) = line.strip_prefix('\u{FEFF}') {
                line = stripped;
            }
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if config
            .comment_prefixes
            .iter()
            .any(|p| !p.is_empty() && trimmed.starts_with(p))
        {
            continue;
        }

        if config.dat_string_break && trimmed.eq_ignore_ascii_case("END") {
            flush_string(&mut active_string, &mut data, &mut report);
            continue;
        }

        let fields = split_fields(trimmed, config.delimiter);

        if !saw_first_data_candidate {
            saw_first_data_candidate = true;
            match config.has_header {
                Some(true) => continue,
                None if is_header_row(&fields, &config.columns) => continue,
                _ => {}
            }
        }

        if config.dat_string_break && is_zero_string_break(&fields) {
            flush_string(&mut active_string, &mut data, &mut report);
            continue;
        }

        let max_req = config
            .columns
            .x_col
            .max(config.columns.y_col)
            .max(config.columns.z_col);
        if fields.len() <= max_req {
            report.malformed_rows += 1;
            report.push_issue(
                Severity::Warning,
                "ASCII_MALFORMED_ROW",
                format!(
                    "line {line_num}: expected at least {} columns, found {}",
                    max_req + 1,
                    fields.len()
                ),
                None,
                None,
            );
            continue;
        }

        let x = fields[config.columns.x_col].parse::<f64>();
        let y = fields[config.columns.y_col].parse::<f64>();
        let z = fields[config.columns.z_col].parse::<f64>();
        let (Ok(x), Ok(y), Ok(z)) = (x, y, z) else {
            report.malformed_rows += 1;
            report.push_issue(
                Severity::Warning,
                "ASCII_PARSE_FLOAT",
                format!("line {line_num}: failed to parse X/Y/Z numeric values"),
                None,
                None,
            );
            continue;
        };

        let layer = config
            .columns
            .layer_col
            .and_then(|c| fields.get(c))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| config.default_layer.clone());

        let string_id = config
            .columns
            .string_id_col
            .and_then(|c| fields.get(c))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let pt = Vec3::new(x, y, z);

        if config.columns.string_id_col.is_some() || config.dat_string_break {
            let same_group = match &active_string {
                Some((cur_layer, cur_sid, _)) => {
                    if config.columns.string_id_col.is_some() {
                        cur_sid == &string_id
                    } else {
                        cur_layer == &layer
                    }
                }
                None => false,
            };
            if !same_group {
                flush_string(&mut active_string, &mut data, &mut report);
                active_string = Some((layer, string_id, vec![pt]));
            } else if let Some((_, _, verts)) = active_string.as_mut() {
                verts.push(pt);
            }
        } else {
            data.points.push(pt, layer.clone());
            report.layers.entry(layer).or_default().points += 1;
        }
    }

    flush_string(&mut active_string, &mut data, &mut report);

    report.total_points_in = data.points.len();
    report.total_polylines_in = data.strings.polylines.len();
    report.total_triangles_in = data.mesh.triangle_count();

    Ok((data, report))
}

fn split_fields(line: &str, delimiter: Delimiter) -> Vec<&str> {
    match delimiter {
        Delimiter::Comma => line.split(',').map(str::trim).collect(),
        Delimiter::Semicolon => line.split(';').map(str::trim).collect(),
        Delimiter::Tab => line.split('\t').map(str::trim).collect(),
        Delimiter::Whitespace => line.split_whitespace().collect(),
        Delimiter::Auto => {
            if line.contains(',') {
                line.split(',').map(str::trim).collect()
            } else if line.contains(';') {
                line.split(';').map(str::trim).collect()
            } else if line.contains('\t') {
                line.split('\t').map(str::trim).collect()
            } else {
                line.split_whitespace().collect()
            }
        }
    }
}

fn is_header_row(fields: &[&str], cols: &AsciiColumnMap) -> bool {
    let check = |idx: usize| -> bool {
        fields
            .get(idx)
            .map(|s| s.parse::<f64>().is_err())
            .unwrap_or(false)
    };
    check(cols.x_col) || check(cols.y_col) || check(cols.z_col)
}

/// Detect Surpac/MineScape `.dat` string break rows (`0, 0, 0` or `0, 0, 0, 0`).
fn is_zero_string_break(fields: &[&str]) -> bool {
    if fields.len() < 3 {
        return false;
    }
    let mut all_zero = true;
    for f in fields.iter().take(4) {
        match f.parse::<f64>() {
            Ok(0.0) => {}
            _ => {
                all_zero = false;
                break;
            }
        }
    }
    all_zero
}
