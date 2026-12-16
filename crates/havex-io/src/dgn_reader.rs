//! Native binary parser for MineScape / Mincom Design Files (`.dgn`).
//!
//! Mincom `.dgn` files store a paged record directory (page 1 lists index blocks containing
//! 16-byte `(offset, length, prev_id, next_id)` descriptors), a design header record (`0x81`)
//! carrying the `f64` UTM origin, layer table records (`0x86`), and typed geometry records
//! (`1 = POINTS`, `2 = LINES`, `3 = POLYGON`, `4 = TEXT`) whose relative `f32` SoA coordinates
//! are promoted to full `f64` UTM coordinates on load.

use crate::diagnostics::{DiagnosticReport, Severity, UnsupportedEntityCount};
use crate::dxf_reader::RawImportData;
use crate::error::IoError;
use havex_geom::{Polyline3D, TextAnnotation, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;

/// ASCII signature embedded in Mincom Design File headers at offset `0x3c`.
pub const MINCOM_DGN_SIGNATURE: &[u8] = b"MINCOM DESIGN FILE";

const HEADER_SIGNATURE_OFFSET: usize = 0x3c;
const HEADER_PAGE_SIZE_OFFSET: usize = 0x14;
const ORIGIN_RECORD_TAG: u8 = 0x81;
const ORIGIN_OFFSET_IN_RECORD: usize = 0x5f;
const LAYER_RECORD_TAG: u8 = 0x86;
const LAYER_RECORD_MIN_LEN: usize = 19;

const ETYPE_POINTS: u16 = 1;
const ETYPE_LINES: u16 = 2;
const ETYPE_POLYGON: u16 = 3;
const ETYPE_TEXT: u16 = 4;

/// Options controlling how a Mincom `.dgn` file is read.
#[derive(Debug, Clone, Default)]
pub struct DgnReadOptions {
    /// Optional case-insensitive list of layer names to include (`None` imports all layers).
    pub layer_filter: Option<Vec<String>>,
}

/// Summary of a single layer inside a Mincom `.dgn` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DgnLayerSummary {
    pub id: u16,
    pub name: String,
    pub point_count: usize,
    pub line_count: usize,
    pub polygon_count: usize,
    pub text_count: usize,
}

impl DgnLayerSummary {
    /// Total number of geometric and text entities in this layer.
    #[must_use]
    pub fn total_entities(&self) -> usize {
        self.point_count + self.line_count + self.polygon_count + self.text_count
    }
}

/// High-level metadata and layer inventory of a Mincom `.dgn` file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DgnFileSummary {
    pub origin: [f64; 3],
    pub layers: Vec<DgnLayerSummary>,
}

#[derive(Debug, Clone, Copy)]
struct RecordSlice {
    offset: usize,
    length: usize,
}

fn read_u16_le(buf: &[u8], offset: usize) -> Option<u16> {
    let bytes: [u8; 2] = buf.get(offset..offset.checked_add(2)?)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn read_u32_le(buf: &[u8], offset: usize) -> Option<u32> {
    let bytes: [u8; 4] = buf.get(offset..offset.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_f32_le(buf: &[u8], offset: usize) -> Option<f32> {
    let bytes: [u8; 4] = buf.get(offset..offset.checked_add(4)?)?.try_into().ok()?;
    Some(f32::from_le_bytes(bytes))
}

fn read_f64_le(buf: &[u8], offset: usize) -> Option<f64> {
    let bytes: [u8; 8] = buf.get(offset..offset.checked_add(8)?)?.try_into().ok()?;
    Some(f64::from_le_bytes(bytes))
}

fn parse_directory(data: &[u8]) -> Result<Vec<RecordSlice>, IoError> {
    let sig_end = HEADER_SIGNATURE_OFFSET + MINCOM_DGN_SIGNATURE.len();
    let Some(sig) = data.get(HEADER_SIGNATURE_OFFSET..sig_end) else {
        return Err(IoError::InvalidDgn(
            "file too small to contain Mincom Design File header".to_string(),
        ));
    };
    if sig != MINCOM_DGN_SIGNATURE {
        return Err(IoError::InvalidDgn(
            "missing 'MINCOM DESIGN FILE' signature (MicroStation DGN is not supported; only MineScape/Mincom .dgn)".to_string(),
        ));
    }

    let page_size = read_u32_le(data, HEADER_PAGE_SIZE_OFFSET)
        .ok_or_else(|| IoError::InvalidDgn("missing page size in header".to_string()))?
        as usize;
    if !(512..=65536).contains(&page_size) || data.len() < page_size * 2 {
        return Err(IoError::InvalidDgn(format!(
            "invalid page size {page_size} for file length {}",
            data.len()
        )));
    }

    // Page 1 lists index block offsets as u32s terminated by 0.
    let mut index_blocks = Vec::new();
    let mut seen_blocks = HashSet::new();
    let mut off = page_size;
    while off + 4 <= page_size * 2 {
        let blk = read_u32_le(data, off).unwrap_or(0) as usize;
        if blk == 0 {
            break;
        }
        if blk + 8 > data.len() {
            return Err(IoError::InvalidDgn(format!(
                "index block offset 0x{blk:x} exceeds file size {}",
                data.len()
            )));
        }
        if seen_blocks.insert(blk) {
            index_blocks.push(blk);
        }
        off += 4;
    }

    let max_entries = (page_size.saturating_sub(8)) / 16;
    let mut records = Vec::new();
    let mut seen_offsets = HashSet::new();

    for blk in index_blocks {
        for slot in 0..max_entries {
            let entry_off = blk + 8 + slot * 16;
            if entry_off + 16 > data.len() {
                break;
            }
            let rec_off = read_u32_le(data, entry_off).unwrap_or(0) as usize;
            let rec_len = read_u32_le(data, entry_off + 4).unwrap_or(0) as usize;
            if rec_off == 0 || rec_len == 0 {
                continue;
            }
            let Some(rec_end) = rec_off.checked_add(rec_len) else {
                continue;
            };
            if rec_end > data.len() {
                continue;
            }
            if seen_offsets.insert(rec_off) {
                records.push(RecordSlice {
                    offset: rec_off,
                    length: rec_len,
                });
            }
        }
    }

    Ok(records)
}

fn extract_origin_and_layers(
    data: &[u8],
    records: &[RecordSlice],
) -> Result<([f64; 3], BTreeMap<u16, String>), IoError> {
    let mut origin = [0.0_f64; 3];
    let mut layers: BTreeMap<u16, String> = BTreeMap::new();

    for r in records {
        let Some(rec) = data.get(r.offset..r.offset + r.length) else {
            continue;
        };
        if rec.is_empty() {
            continue;
        }
        match rec[0] {
            ORIGIN_RECORD_TAG if rec.len() >= ORIGIN_OFFSET_IN_RECORD + 24 => {
                let ox = read_f64_le(rec, ORIGIN_OFFSET_IN_RECORD).unwrap_or(0.0);
                let oy = read_f64_le(rec, ORIGIN_OFFSET_IN_RECORD + 8).unwrap_or(0.0);
                let oz = read_f64_le(rec, ORIGIN_OFFSET_IN_RECORD + 16).unwrap_or(0.0);
                if ox.is_finite() && oy.is_finite() && oz.is_finite() {
                    origin = [ox, oy, oz];
                }
            }
            LAYER_RECORD_TAG if rec.len() >= LAYER_RECORD_MIN_LEN => {
                if let Some(layer_id) = read_u16_le(rec, 1) {
                    let raw_name = &rec[3..19];
                    let trimmed = raw_name.split(|&b| b == 0).next().unwrap_or(raw_name);
                    let name = String::from_utf8_lossy(trimmed).trim().to_string();
                    let label = if name.is_empty() {
                        format!("LAYER_{layer_id}")
                    } else {
                        name
                    };
                    layers.insert(layer_id, label);
                }
            }
            _ => {}
        }
    }

    Ok((origin, layers))
}

fn decode_soa_vertices(rec: &[u8], origin: [f64; 3]) -> Option<Vec<Vec3>> {
    if rec.len() < 28 {
        return None;
    }
    let n_pts = read_u32_le(rec, 20)? as usize;
    if n_pts == 0 {
        return None;
    }
    let coord_bytes = n_pts.checked_mul(12)?;
    let xyz_off = rec.len().checked_sub(coord_bytes)?;
    if xyz_off < 24 {
        return None;
    }

    let y_off = xyz_off + n_pts * 4;
    let z_off = xyz_off + n_pts * 8;
    let mut pts = Vec::with_capacity(n_pts);
    for i in 0..n_pts {
        let rx = f64::from(read_f32_le(rec, xyz_off + i * 4)?);
        let ry = f64::from(read_f32_le(rec, y_off + i * 4)?);
        let rz = f64::from(read_f32_le(rec, z_off + i * 4)?);
        if !rx.is_finite() || !ry.is_finite() || !rz.is_finite() {
            return None;
        }
        pts.push(Vec3::new(origin[0] + rx, origin[1] + ry, origin[2] + rz));
    }
    Some(pts)
}

fn decode_text_record(rec: &[u8], origin: [f64; 3], layer: String) -> Option<TextAnnotation> {
    // TEXT layout: position (3 x f32) at +0x18, height (f32) at +0x3a, ASCII string at +0x66 (up to 160 bytes).
    if rec.len() < 0x66 + 1 {
        return None;
    }
    let rx = f64::from(read_f32_le(rec, 0x18)?);
    let ry = f64::from(read_f32_le(rec, 0x1c)?);
    let rz = f64::from(read_f32_le(rec, 0x20)?);
    if !rx.is_finite() || !ry.is_finite() || !rz.is_finite() {
        return None;
    }
    let height = read_f32_le(rec, 0x3a)
        .map(f64::from)
        .filter(|h| h.is_finite() && *h > 0.0 && *h < 10_000.0)
        .unwrap_or(2.0);
    let text_end = (0x66 + 160).min(rec.len());
    let raw_text = &rec[0x66..text_end];
    let text_slice = raw_text.split(|&b| b == 0).next().unwrap_or(raw_text);
    let text = String::from_utf8_lossy(text_slice).trim().to_string();
    if text.is_empty() {
        return None;
    }
    Some(TextAnnotation {
        position: Vec3::new(origin[0] + rx, origin[1] + ry, origin[2] + rz),
        text,
        height,
        rotation_deg: 0.0,
        layer,
    })
}

/// Inspect a Mincom `.dgn` file on disk and return its UTM origin and layer inventory.
pub fn inspect_dgn_file(path: &Path) -> Result<DgnFileSummary, IoError> {
    let data = fs::read(path)?;
    inspect_dgn_bytes(&data)
}

/// Inspect a Mincom `.dgn` buffer in memory and return its UTM origin and layer inventory.
pub fn inspect_dgn_bytes(data: &[u8]) -> Result<DgnFileSummary, IoError> {
    let records = parse_directory(data)?;
    let (origin, layer_names) = extract_origin_and_layers(data, &records)?;

    let mut summaries: BTreeMap<u16, DgnLayerSummary> = layer_names
        .iter()
        .map(|(&id, name)| {
            (
                id,
                DgnLayerSummary {
                    id,
                    name: name.clone(),
                    point_count: 0,
                    line_count: 0,
                    polygon_count: 0,
                    text_count: 0,
                },
            )
        })
        .collect();

    for r in &records {
        let Some(rec) = data.get(r.offset..r.offset + r.length) else {
            continue;
        };
        if rec.len() < 4 || rec[0] >= 0x70 {
            continue;
        }
        let Some(etype) = read_u16_le(rec, 0) else {
            continue;
        };
        let Some(layer_id) = read_u16_le(rec, 2) else {
            continue;
        };
        let entry = summaries
            .entry(layer_id)
            .or_insert_with(|| DgnLayerSummary {
                id: layer_id,
                name: format!("LAYER_{layer_id}"),
                point_count: 0,
                line_count: 0,
                polygon_count: 0,
                text_count: 0,
            });
        match etype {
            ETYPE_POINTS => entry.point_count += 1,
            ETYPE_LINES => entry.line_count += 1,
            ETYPE_POLYGON => entry.polygon_count += 1,
            ETYPE_TEXT => entry.text_count += 1,
            _ => {}
        }
    }

    Ok(DgnFileSummary {
        origin,
        layers: summaries.into_values().collect(),
    })
}

/// Read a Mincom `.dgn` file on disk into [`RawImportData`] + [`DiagnosticReport`].
pub fn read_dgn_file(
    path: &Path,
    options: &DgnReadOptions,
) -> Result<(RawImportData, DiagnosticReport), IoError> {
    let data = fs::read(path)?;
    read_dgn_bytes(&data, &path.display().to_string(), options)
}

/// Read a Mincom `.dgn` byte buffer into [`RawImportData`] + [`DiagnosticReport`].
pub fn read_dgn_bytes(
    data: &[u8],
    source_label: &str,
    options: &DgnReadOptions,
) -> Result<(RawImportData, DiagnosticReport), IoError> {
    let records = parse_directory(data)?;
    let (origin, layer_names) = extract_origin_and_layers(data, &records)?;

    let filter_set: Option<HashSet<String>> = options.layer_filter.as_ref().map(|names| {
        names
            .iter()
            .map(|n| n.trim().to_ascii_uppercase())
            .collect()
    });

    let mut raw = RawImportData::default();
    let mut report = DiagnosticReport::new("Mincom DGN");
    let mut unsupported_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut malformed_records = 0usize;

    for r in &records {
        let Some(rec) = data.get(r.offset..r.offset + r.length) else {
            continue;
        };
        if rec.len() < 4 || rec[0] >= 0x70 {
            continue;
        }
        let Some(etype) = read_u16_le(rec, 0) else {
            continue;
        };
        let Some(layer_id) = read_u16_le(rec, 2) else {
            continue;
        };
        let layer_name = layer_names
            .get(&layer_id)
            .cloned()
            .unwrap_or_else(|| format!("LAYER_{layer_id}"));

        if let Some(ref allowed) = filter_set {
            if !allowed.contains(&layer_name.to_ascii_uppercase()) {
                continue;
            }
        }

        match etype {
            ETYPE_POINTS => {
                if let Some(pts) = decode_soa_vertices(rec, origin) {
                    let count = pts.len();
                    for p in pts {
                        raw.points.push(p, layer_name.clone());
                    }
                    report.total_points_in += count;
                    report.layers.entry(layer_name).or_default().points += count;
                } else {
                    malformed_records += 1;
                }
            }
            ETYPE_LINES => {
                if let Some(pts) = decode_soa_vertices(rec, origin) {
                    if pts.len() >= 2 {
                        raw.strings.polylines.push(Polyline3D {
                            vertices: pts,
                            closed: false,
                            layer: layer_name.clone(),
                            string_id: None,
                        });
                        report.total_polylines_in += 1;
                        report.layers.entry(layer_name).or_default().polylines += 1;
                    } else if let Some(p) = pts.into_iter().next() {
                        raw.points.push(p, layer_name.clone());
                        report.total_points_in += 1;
                        report.layers.entry(layer_name).or_default().points += 1;
                    }
                } else {
                    malformed_records += 1;
                }
            }
            ETYPE_POLYGON => {
                if let Some(pts) = decode_soa_vertices(rec, origin) {
                    if pts.len() >= 3 {
                        raw.strings.polylines.push(Polyline3D {
                            vertices: pts,
                            closed: true,
                            layer: layer_name.clone(),
                            string_id: None,
                        });
                        report.total_polylines_in += 1;
                        report.layers.entry(layer_name).or_default().polylines += 1;
                    }
                } else {
                    malformed_records += 1;
                }
            }
            ETYPE_TEXT => {
                if let Some(ann) = decode_text_record(rec, origin, layer_name.clone()) {
                    raw.texts.push(ann);
                    report.total_texts_in += 1;
                    report.layers.entry(layer_name).or_default().texts += 1;
                }
            }
            other => {
                *unsupported_counts
                    .entry((format!("DGN_ETYPE_{other}"), layer_name))
                    .or_insert(0) += 1;
            }
        }
    }

    for ((entity_type, layer), count) in unsupported_counts {
        report.unsupported_entities.push(UnsupportedEntityCount {
            entity_type,
            layer,
            count,
        });
    }

    if malformed_records > 0 {
        report.malformed_rows += malformed_records;
        report.push_issue(
            Severity::Warning,
            "DGN_MALFORMED_RECORD",
            format!(
                "Skipped {malformed_records} malformed or non-finite geometry record(s) in '{source_label}'"
            ),
            None,
            None,
        );
    }

    Ok((raw, report))
}
