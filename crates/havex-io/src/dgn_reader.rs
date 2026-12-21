//! Native binary parser for MineScape / Mincom Design Files (`.dgn`).
//!
//! Mincom `.dgn` files store a paged record directory (page 1 lists index blocks containing
//! 16-byte `(offset, length, prev_id, next_id)` descriptors), a design header record (`0x81`)
//! carrying the `f64` UTM origin, layer table records (`0x86`), and typed geometry records
//! (`1 = POINTS`, `2 = LINES`, `3 = POLYGON`, `4 = TEXT`) whose relative `f32` SoA coordinates
//! are promoted to full `f64` UTM coordinates on load.

use crate::cad_style::{mincom_dgn_color_to_rgba, CadEntityStyle};
use crate::diagnostics::{DiagnosticReport, Severity, UnsupportedEntityCount};
use crate::dxf_reader::RawImportData;
use crate::error::IoError;
use havex_geom::{Polyline3D, TextAnnotation, TextKind, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// ASCII signature embedded in classic Mincom Design File headers at offset `0x3c`.
pub const MINCOM_DGN_SIGNATURE: &[u8] = b"MINCOM DESIGN FILE";

/// ASCII signature embedded in MineScape Extended Design File headers at offset `0x3c`.
pub const MINESCAPE_EXTENDED_DGN_SIGNATURE: &[u8] = b"MINESCAPE EXTENDED DGN";

const HEADER_SIGNATURE_OFFSET: usize = 0x3c;
const HEADER_DIR_SECTORS_OFFSET: usize = 0x10;
const HEADER_DIR_OFFSET: usize = 0x14;
const DIR_SECTOR_BYTES: usize = 512;
const MIN_DIR_OFFSET: usize = 512;
const DEFAULT_INDEX_BLOCK_SIZE: usize = 2048;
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

/// Byte offset and length of a single geometry record inside a Mincom `.dgn` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DgnRecordSlice {
    pub offset: u64,
    pub length: u32,
}

/// Lightweight per-layer byte-range index enabling on-demand loading without re-reading the whole file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DgnLayerIndex {
    pub summary: DgnLayerSummary,
    /// Geometry record byte slices sorted in ascending file-offset order for sequential reads.
    pub records: Vec<DgnRecordSlice>,
    /// Total encoded record bytes belonging to this layer on disk.
    pub total_record_bytes: u64,
}

/// Complete lightweight index of a Mincom `.dgn` file (origin + per-layer record byte ranges).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DgnFileIndex {
    pub origin: [f64; 3],
    pub layers: Vec<DgnLayerIndex>,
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
    let Some(sig_tail) = data.get(HEADER_SIGNATURE_OFFSET..) else {
        return Err(IoError::InvalidDgn(
            "file too small to contain Mincom/MineScape Design File header".to_string(),
        ));
    };
    if sig_tail.len() < MINCOM_DGN_SIGNATURE.len() {
        return Err(IoError::InvalidDgn(
            "file too small to contain Mincom/MineScape Design File header".to_string(),
        ));
    }
    let has_valid_sig = sig_tail.starts_with(MINCOM_DGN_SIGNATURE)
        || sig_tail.starts_with(MINESCAPE_EXTENDED_DGN_SIGNATURE);
    if !has_valid_sig {
        return Err(IoError::InvalidDgn(
            "missing 'MINCOM DESIGN FILE' or 'MINESCAPE EXTENDED DGN' signature (MicroStation DGN is not supported; only MineScape/Mincom .dgn)".to_string(),
        ));
    }

    let dir_offset = read_u32_le(data, HEADER_DIR_OFFSET)
        .ok_or_else(|| IoError::InvalidDgn("missing directory offset in header".to_string()))?
        as usize;
    if dir_offset < MIN_DIR_OFFSET || dir_offset.saturating_add(4) > data.len() {
        return Err(IoError::InvalidDgn(format!(
            "invalid directory offset {dir_offset} for file length {}",
            data.len()
        )));
    }

    // Small/fresh files place the directory pointer table at page 1 (offset == page size,
    // typically 2048 bytes). Larger/edited files relocate the table to a higher byte offset
    // while keeping 2048-byte index blocks.
    let index_block_size = if (512..=65536).contains(&dir_offset) && dir_offset.is_power_of_two() {
        dir_offset
    } else {
        DEFAULT_INDEX_BLOCK_SIZE
    };

    // Directory pointer table starts at `dir_offset` and lists u32 index-block offsets
    // terminated by 0. Header offset 0x10 stores the table size in 512-byte sectors
    // (small files fit in 1 sector; large files span multiple pages). Fall back to one
    // index block when the field is 0.
    let dir_sectors = read_u32_le(data, HEADER_DIR_SECTORS_OFFSET).unwrap_or(0) as usize;
    let dir_bytes = if dir_sectors > 0 {
        dir_sectors.saturating_mul(DIR_SECTOR_BYTES)
    } else {
        index_block_size
    };
    let mut dir_end = dir_offset.saturating_add(dir_bytes).min(data.len());

    let mut index_blocks = Vec::new();
    let mut seen_blocks = HashSet::new();
    let mut off = dir_offset;
    while off + 4 <= dir_end {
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
        if blk > dir_offset && blk < dir_end {
            dir_end = blk;
        }
        if seen_blocks.insert(blk) {
            index_blocks.push(blk);
        }
        off += 4;
    }

    let mut sorted_blocks = index_blocks.clone();
    sorted_blocks.sort_unstable();

    let mut records = Vec::new();
    let mut seen_offsets = HashSet::new();

    for blk in index_blocks {
        let next_idx = sorted_blocks.partition_point(|&b| b <= blk);
        let next_blk = sorted_blocks.get(next_idx).copied().unwrap_or(data.len());
        let blk_end = blk
            .saturating_add(index_block_size)
            .min(next_blk)
            .min(data.len());
        let max_entries = blk_end.saturating_sub(blk + 8) / 16;

        for slot in 0..max_entries {
            let entry_off = blk + 8 + slot * 16;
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

/// Field sizes (bytes) for Mincom/MineScape `.dgn` sparse attribute bitmask bits `0..10`.
/// Bit 0 = point color (`u16`), bit 4 = line/outline color (`u16`), bit 9 = polygon fill color (`u16`).
const ATTR_BIT_SIZES: [usize; 10] = [2, 2, 4, 4, 2, 2, 2, 2, 4, 2];

/// Known sparse attribute bitmask field sizes (bytes) for bits `0..24` in extended `.dgn` records.
/// Bit 21 = 24-byte `f32` bounding box; bits 22..23 = post-bbox header fields.
const EXTENDED_ATTR_BIT_SIZES: [Option<usize>; 24] = [
    Some(2),  // 0: point color
    Some(2),  // 1
    Some(4),  // 2
    Some(4),  // 3
    Some(2),  // 4: line/outline color
    Some(2),  // 5
    Some(2),  // 6
    Some(2),  // 7
    Some(4),  // 8
    Some(2),  // 9: fill color
    Some(2),  // 10
    Some(2),  // 11
    Some(4),  // 12
    Some(4),  // 13
    None,     // 14
    None,     // 15
    None,     // 16
    Some(2),  // 17
    Some(30), // 18
    Some(2),  // 19
    Some(4),  // 20
    Some(24), // 21: 6 x f32 bbox
    Some(2),  // 22: post-bbox field
    Some(26), // 23: post-bbox field
];

/// Extended `.dgn` records with per-vertex trailing attributes use 12 (XYZ) + 28 (attrs) = 40 bytes/vertex.
const EXTENDED_VERTEX_STRIDE_BYTES: usize = 40;

struct DecodedSoaGeometry {
    pts: Vec<Vec3>,
    mask_off: usize,
    xyz_off: usize,
    string_id: Option<String>,
}

fn decode_entity_color(
    rec: &[u8],
    etype: u16,
    mask_off: usize,
    xyz_off: usize,
) -> Option<[f32; 4]> {
    let attr_start = mask_off.checked_add(4)?;
    if xyz_off < attr_start {
        return None;
    }
    let mask = read_u32_le(rec, mask_off)?;
    let mut pos = attr_start;
    let mut point_color: Option<u16> = None;
    let mut line_color: Option<u16> = None;
    let mut fill_color: Option<u16> = None;

    for (bit, &size) in ATTR_BIT_SIZES.iter().enumerate() {
        if (mask & (1u32 << bit)) != 0 {
            let next_pos = pos.checked_add(size)?;
            if next_pos > xyz_off {
                break;
            }
            match bit {
                0 => point_color = read_u16_le(rec, pos),
                4 => line_color = read_u16_le(rec, pos),
                9 => fill_color = read_u16_le(rec, pos),
                _ => {}
            }
            pos = next_pos;
        }
    }

    let color_idx = match etype {
        ETYPE_POINTS => point_color.or(line_color),
        ETYPE_LINES => line_color.or(point_color),
        ETYPE_POLYGON => line_color.or(fill_color).or(point_color),
        _ => None,
    }?;
    mincom_dgn_color_to_rgba(color_idx)
}

fn sparse_attr_payload_bytes(mask: u32) -> Option<usize> {
    if (mask >> 24) != 0 {
        return None;
    }
    let mut total = 0usize;
    for (bit, size_opt) in EXTENDED_ATTR_BIT_SIZES.iter().enumerate() {
        if (mask & (1u32 << bit)) != 0 {
            total = total.checked_add((*size_opt)?)?;
        }
    }
    Some(total)
}

fn read_soa_points_at(
    rec: &[u8],
    xyz_off: usize,
    n_pts: usize,
    origin: [f64; 3],
) -> Option<Vec<Vec3>> {
    let coord_bytes = n_pts.checked_mul(12)?;
    if xyz_off.checked_add(coord_bytes)? > rec.len() {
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

fn extract_extended_element_name(rec: &[u8], ext_attr_len: usize) -> Option<String> {
    let end = 24usize.checked_add(ext_attr_len.min(32))?;
    let slice = rec.get(24..end)?;
    let raw = slice.split(|&b| b == 0).next().unwrap_or(slice);
    if raw.iter().any(|&b| !b.is_ascii() || b.is_ascii_control()) {
        return None;
    }
    let trimmed = std::str::from_utf8(raw).ok()?.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn decode_soa_vertices(rec: &[u8], origin: [f64; 3]) -> Option<DecodedSoaGeometry> {
    if rec.len() < 28 {
        return None;
    }

    let u4 = usize::from(read_u16_le(rec, 4)?);
    let n_pts_u16 = usize::from(read_u16_le(rec, 20)?);
    let ext_attr_len = usize::from(read_u16_le(rec, 22)?);

    // Extended MineScape DGN records with embedded element attributes store `ext_attr_len` at
    // offset 22, set `u4 == 24 + ext_attr_len`, place the sparse attribute bitmask at `u4 - 8`,
    // and may append per-vertex attribute data after the SoA XYZ block.
    if ext_attr_len > 0 && u4 == 24usize.saturating_add(ext_attr_len) && u4 <= rec.len() {
        let n_pts = n_pts_u16;
        if n_pts == 0 {
            return None;
        }
        let mask_off = u4.checked_sub(8)?;
        let mask = read_u32_le(rec, mask_off)?;
        let string_id = extract_extended_element_name(rec, ext_attr_len);

        let xyz_off = sparse_attr_payload_bytes(mask)
            .and_then(|attr_bytes| mask_off.checked_add(4)?.checked_add(attr_bytes))
            .filter(|&off| {
                n_pts
                    .checked_mul(12)
                    .and_then(|cb| off.checked_add(cb))
                    .is_some_and(|end| end <= rec.len())
            })
            .or_else(|| {
                rec.len()
                    .checked_sub(n_pts.checked_mul(EXTENDED_VERTEX_STRIDE_BYTES)?)
                    .filter(|&off| off >= mask_off + 4)
            })
            .or_else(|| {
                rec.len()
                    .checked_sub(n_pts.checked_mul(12)?)
                    .filter(|&off| off >= mask_off + 4)
            })?;

        let pts = read_soa_points_at(rec, xyz_off, n_pts, origin)?;
        return Some(DecodedSoaGeometry {
            pts,
            mask_off,
            xyz_off,
            string_id,
        });
    }

    // Standard classic Mincom / non-extended record: XYZ SoA sits at the end of the record.
    let n_pts = read_u32_le(rec, 20)? as usize;
    if n_pts == 0 {
        return None;
    }
    let coord_bytes = n_pts.checked_mul(12)?;
    let xyz_off = rec.len().checked_sub(coord_bytes)?;
    if xyz_off < 24 {
        return None;
    }
    let pts = read_soa_points_at(rec, xyz_off, n_pts, origin)?;
    Some(DecodedSoaGeometry {
        pts,
        mask_off: 24,
        xyz_off,
        string_id: None,
    })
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
        kind: TextKind::Text,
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

/// Build a lightweight per-layer byte-range index of a Mincom `.dgn` file on disk.
///
/// The temporary file buffer is dropped immediately after indexing so callers can retain
/// only the compact record offsets and hydrate individual layers on demand.
pub fn index_dgn_file(path: &Path) -> Result<DgnFileIndex, IoError> {
    let data = fs::read(path)?;
    index_dgn_bytes(&data)
}

/// Build a lightweight per-layer byte-range index from an in-memory Mincom `.dgn` buffer.
pub fn index_dgn_bytes(data: &[u8]) -> Result<DgnFileIndex, IoError> {
    let records = parse_directory(data)?;
    let (origin, layer_names) = extract_origin_and_layers(data, &records)?;

    let mut by_layer: BTreeMap<u16, DgnLayerIndex> = BTreeMap::new();
    for (&id, name) in &layer_names {
        by_layer.insert(
            id,
            DgnLayerIndex {
                summary: DgnLayerSummary {
                    id,
                    name: name.clone(),
                    point_count: 0,
                    line_count: 0,
                    polygon_count: 0,
                    text_count: 0,
                },
                records: Vec::new(),
                total_record_bytes: 0,
            },
        );
    }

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
        let entry = by_layer.entry(layer_id).or_insert_with(|| DgnLayerIndex {
            summary: DgnLayerSummary {
                id: layer_id,
                name: layer_names
                    .get(&layer_id)
                    .cloned()
                    .unwrap_or_else(|| format!("LAYER_{layer_id}")),
                point_count: 0,
                line_count: 0,
                polygon_count: 0,
                text_count: 0,
            },
            records: Vec::new(),
            total_record_bytes: 0,
        });
        match etype {
            ETYPE_POINTS => entry.summary.point_count += 1,
            ETYPE_LINES => entry.summary.line_count += 1,
            ETYPE_POLYGON => entry.summary.polygon_count += 1,
            ETYPE_TEXT => entry.summary.text_count += 1,
            _ => {}
        }
        if let (Ok(off), Ok(len)) = (u64::try_from(r.offset), u32::try_from(r.length)) {
            entry.records.push(DgnRecordSlice {
                offset: off,
                length: len,
            });
            entry.total_record_bytes = entry.total_record_bytes.saturating_add(u64::from(len));
        }
    }

    let mut layers: Vec<DgnLayerIndex> = by_layer.into_values().collect();
    for layer in &mut layers {
        layer.records.sort_unstable_by_key(|s| s.offset);
    }

    Ok(DgnFileIndex { origin, layers })
}

#[allow(clippy::too_many_arguments)]
fn decode_geometry_record(
    rec: &[u8],
    etype: u16,
    origin: [f64; 3],
    layer_name: &str,
    raw: &mut RawImportData,
    report: &mut DiagnosticReport,
    unsupported_counts: &mut BTreeMap<(String, String), usize>,
    malformed_records: &mut usize,
) {
    match etype {
        ETYPE_POINTS => {
            if let Some(decoded) = decode_soa_vertices(rec, origin) {
                let color = decode_entity_color(rec, etype, decoded.mask_off, decoded.xyz_off);
                let count = decoded.pts.len();
                for p in decoded.pts {
                    raw.points.push(p, layer_name.to_string());
                    raw.point_colors.push(color);
                }
                report.total_points_in += count;
                report
                    .layers
                    .entry(layer_name.to_string())
                    .or_default()
                    .points += count;
            } else {
                *malformed_records += 1;
            }
        }
        ETYPE_LINES => {
            if let Some(decoded) = decode_soa_vertices(rec, origin) {
                let color = decode_entity_color(rec, etype, decoded.mask_off, decoded.xyz_off);
                if decoded.pts.len() >= 2 {
                    raw.strings.polylines.push(Polyline3D {
                        vertices: decoded.pts,
                        closed: false,
                        layer: layer_name.to_string(),
                        string_id: decoded.string_id,
                    });
                    raw.polyline_styles.push(color.map(|c| CadEntityStyle {
                        color: Some(c),
                        ..CadEntityStyle::default()
                    }));
                    report.total_polylines_in += 1;
                    report
                        .layers
                        .entry(layer_name.to_string())
                        .or_default()
                        .polylines += 1;
                } else if let Some(p) = decoded.pts.into_iter().next() {
                    raw.points.push(p, layer_name.to_string());
                    raw.point_colors.push(color);
                    report.total_points_in += 1;
                    report
                        .layers
                        .entry(layer_name.to_string())
                        .or_default()
                        .points += 1;
                }
            } else {
                *malformed_records += 1;
            }
        }
        ETYPE_POLYGON => {
            if let Some(decoded) = decode_soa_vertices(rec, origin) {
                if decoded.pts.len() >= 3 {
                    let color = decode_entity_color(rec, etype, decoded.mask_off, decoded.xyz_off);
                    raw.strings.polylines.push(Polyline3D {
                        vertices: decoded.pts,
                        closed: true,
                        layer: layer_name.to_string(),
                        string_id: decoded.string_id,
                    });
                    raw.polyline_styles.push(color.map(|c| CadEntityStyle {
                        color: Some(c),
                        ..CadEntityStyle::default()
                    }));
                    report.total_polylines_in += 1;
                    report
                        .layers
                        .entry(layer_name.to_string())
                        .or_default()
                        .polylines += 1;
                }
            } else {
                *malformed_records += 1;
            }
        }
        ETYPE_TEXT => {
            if let Some(ann) = decode_text_record(rec, origin, layer_name.to_string()) {
                raw.texts.push(ann);
                report.total_texts_in += 1;
                report
                    .layers
                    .entry(layer_name.to_string())
                    .or_default()
                    .texts += 1;
            }
        }
        other => {
            *unsupported_counts
                .entry((format!("DGN_ETYPE_{other}"), layer_name.to_string()))
                .or_insert(0) += 1;
        }
    }
}

fn finalize_dgn_report(
    report: &mut DiagnosticReport,
    source_label: &str,
    unsupported_counts: BTreeMap<(String, String), usize>,
    malformed_records: usize,
) {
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
}

/// Read only a single layer's geometry records from a Mincom `.dgn` file using its precomputed
/// byte-range index, avoiding reading the entire file into RAM.
pub fn read_dgn_layer_from_index(
    path: &Path,
    origin: [f64; 3],
    layer_name: &str,
    records: &[DgnRecordSlice],
) -> Result<(RawImportData, DiagnosticReport), IoError> {
    let mut file = File::open(path)?;
    let mut scratch: Vec<u8> = Vec::new();
    let mut raw = RawImportData::default();
    let mut report = DiagnosticReport::new("Mincom DGN");
    let mut unsupported_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut malformed_records = 0usize;

    for slice in records {
        let len = slice.length as usize;
        if len < 4 {
            continue;
        }
        scratch.resize(len, 0);
        file.seek(SeekFrom::Start(slice.offset))?;
        file.read_exact(&mut scratch)?;
        if scratch[0] >= 0x70 {
            continue;
        }
        let Some(etype) = read_u16_le(&scratch, 0) else {
            continue;
        };
        decode_geometry_record(
            &scratch,
            etype,
            origin,
            layer_name,
            &mut raw,
            &mut report,
            &mut unsupported_counts,
            &mut malformed_records,
        );
    }

    finalize_dgn_report(
        &mut report,
        &path.display().to_string(),
        unsupported_counts,
        malformed_records,
    );
    Ok((raw, report))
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

        decode_geometry_record(
            rec,
            etype,
            origin,
            &layer_name,
            &mut raw,
            &mut report,
            &mut unsupported_counts,
            &mut malformed_records,
        );
    }

    finalize_dgn_report(
        &mut report,
        source_label,
        unsupported_counts,
        malformed_records,
    );

    Ok((raw, report))
}
