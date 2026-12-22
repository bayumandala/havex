//! Native multi-layer compressed group container format (`.hvxgrp`) for Havex.
//!
//! Inspired by Mincom `.dgn` (one file = one group with indexed, lazily-loaded layers),
//! upgraded with full `f64` UTM precision (relative to an integer-floored `origin`),
//! independent per-layer `zstd` compression, full CAD visual style preservation, and
//! 3-layer safe atomic writes.
//!
//! ## File Layout (v1, all integers and IEEE-754 floats little-endian)
//! - Fixed uncompressed header (60 bytes):
//!   - `magic: [u8; 8]` = `b"HVXGRP\0\0"`
//!   - `schema_version: u32` = `1`
//!   - `flags: u32` (bit 0: `zstd`-compressed payloads & TOC)
//!   - `origin: [f64; 3]` (24 bytes, UTM `f64` origin)
//!   - `toc_offset: u64` (8 bytes, file offset where compressed TOC begins)
//!   - `toc_len: u64` (8 bytes, byte length of compressed TOC)
//!   - `layer_count: u32` (4 bytes)
//! - Per-layer compressed chunks (sequential immediately after header):
//!   - Each chunk decompresses to:
//!     - `meta_json_len: u32` + `meta_json` (`HvxGrpLayerMeta`: styles, entity colors, layer tags, texts)
//!     - `point_count: u64` + `point_count * [f64; 3]` (relative to `origin`)
//!     - `polyline_vertex_count: u64` + `polyline_vertex_count * [f64; 3]` (relative to `origin`)
//!     - `mesh_vertex_count: u64` + `mesh_vertex_count * [f64; 3]` (relative to `origin`)
//!     - `mesh_triangle_count: u64` + `mesh_triangle_count * [u32; 3]`
//! - Compressed TOC (`zstd` JSON of `HvxGrpToc`) at `toc_offset..toc_offset + toc_len`.

use crate::cad_style::{CadEntityStyle, CadLayerStyle};
use crate::dgn_reader::{index_dgn_file, read_dgn_layer_from_index};
use crate::diagnostics::DiagnosticReport;
use crate::dxf_reader::{read_dxf_file, DxfReadOptions, RawImportData};
use crate::error::IoError;
use crate::hvxbin::DEFAULT_ZSTD_LEVEL;
use crate::project_io::{compute_bytes_sha256, compute_file_sha256};
use crate::safe_write::{safe_write_bytes_with_backup, FileFingerprint, SafeWriteOptions};
use havex_geom::{Aabb3, PointCloud, Polyline3D, RawTriangleMesh, StringSet, TextAnnotation, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Magic header bytes for `.hvxgrp` files.
pub const HVXGRP_MAGIC: [u8; 8] = *b"HVXGRP\0\0";
/// Current `.hvxgrp` schema version.
pub const HVXGRP_SCHEMA_VERSION: u32 = 1;
/// Fixed uncompressed header size in bytes (`8 + 4 + 4 + 24 + 8 + 8 + 4`).
pub const HVXGRP_HEADER_SIZE: usize = 60;
/// Flag bit 0: layer chunks and TOC are compressed with `zstd`.
pub const HVXGRP_FLAG_ZSTD: u32 = 1 << 0;

const KNOWN_FLAGS_MASK: u32 = HVXGRP_FLAG_ZSTD;
const MAX_TOC_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const MAX_LAYER_DECOMPRESSED_BYTES: usize = 512 * 1024 * 1024;

/// Conflict resolution policy when importing a layer whose name already exists in a `.hvxgrp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerConflictPolicy {
    /// Automatically append ` (2)`, ` (3)`, ... to keep both layers.
    #[default]
    AutoRename,
    /// Replace the existing layer with the newly imported layer.
    Overwrite,
    /// Append the newly imported geometry, styles, and text into the existing layer.
    Merge,
}

/// Summary of a single layer inside a `.hvxgrp` container, stored in the TOC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HvxGrpLayerEntry {
    pub name: String,
    pub byte_offset: u64,
    pub compressed_len: u64,
    pub uncompressed_len: u64,
    pub sha256: String,
    pub point_count: usize,
    pub line_count: usize,
    pub triangle_count: usize,
    pub text_count: usize,
    #[serde(default)]
    pub aabb: Option<Aabb3>,
    #[serde(default)]
    pub source_file: Option<String>,
    #[serde(default)]
    pub source_sha256: Option<String>,
    #[serde(default)]
    pub imported_at_unix: Option<u64>,
}

impl HvxGrpLayerEntry {
    /// Total entity count across points, polylines, triangles, and texts.
    #[must_use]
    pub fn total_entities(&self) -> usize {
        self.point_count + self.line_count + self.triangle_count + self.text_count
    }
}

/// Lightweight index of a `.hvxgrp` file loaded from its header + TOC without decompressing layers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HvxGrpIndex {
    pub schema_version: u32,
    pub origin: [f64; 3],
    pub layers: Vec<HvxGrpLayerEntry>,
}

/// Input payload for inserting or updating a layer inside a `.hvxgrp` file.
#[derive(Debug, Clone)]
pub struct HvxGrpLayerInput {
    pub name: String,
    pub data: RawImportData,
    pub source_file: Option<String>,
    pub source_sha256: Option<String>,
}

/// Per-layer entity count summary extracted from an ASCII DXF file for the import checklist dialog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DxfLayerSummary {
    pub name: String,
    pub point_count: usize,
    pub line_count: usize,
    pub triangle_count: usize,
    pub text_count: usize,
}

impl DxfLayerSummary {
    #[must_use]
    pub fn total_entities(&self) -> usize {
        self.point_count + self.line_count + self.triangle_count + self.text_count
    }
}

#[derive(Debug, Clone, Copy)]
struct HvxGrpHeader {
    schema_version: u32,
    flags: u32,
    origin: [f64; 3],
    toc_offset: u64,
    toc_len: u64,
    layer_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HvxGrpPolylineMeta {
    closed: bool,
    layer: String,
    #[serde(default)]
    string_id: Option<String>,
    vertex_count: u64,
    #[serde(default)]
    style: Option<CadEntityStyle>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct HvxGrpLayerMeta {
    #[serde(default)]
    layer_styles: BTreeMap<String, CadLayerStyle>,
    #[serde(default)]
    point_layers: Vec<String>,
    #[serde(default)]
    point_colors: Vec<Option<[f32; 4]>>,
    #[serde(default)]
    polylines: Vec<HvxGrpPolylineMeta>,
    #[serde(default)]
    mesh_layers: Vec<String>,
    #[serde(default)]
    mesh_triangle_colors: Vec<Option<[f32; 4]>>,
    #[serde(default)]
    texts: Vec<TextAnnotation>,
}

fn current_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn write_u32_le(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn write_u64_le(buf: &mut Vec<u8>, v: u64) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn write_f64_le(buf: &mut Vec<u8>, v: f64) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn read_u32_le(slice: &[u8], pos: &mut usize) -> Result<u32, IoError> {
    let end = pos
        .checked_add(4)
        .ok_or_else(|| IoError::InvalidHvxGrp("integer overflow reading u32".to_string()))?;
    let bytes: [u8; 4] = slice
        .get(*pos..end)
        .ok_or_else(|| IoError::InvalidHvxGrp("unexpected EOF reading u32".to_string()))?
        .try_into()
        .map_err(|_| IoError::InvalidHvxGrp("failed to decode u32".to_string()))?;
    *pos = end;
    Ok(u32::from_le_bytes(bytes))
}

fn read_u64_le(slice: &[u8], pos: &mut usize) -> Result<u64, IoError> {
    let end = pos
        .checked_add(8)
        .ok_or_else(|| IoError::InvalidHvxGrp("integer overflow reading u64".to_string()))?;
    let bytes: [u8; 8] = slice
        .get(*pos..end)
        .ok_or_else(|| IoError::InvalidHvxGrp("unexpected EOF reading u64".to_string()))?
        .try_into()
        .map_err(|_| IoError::InvalidHvxGrp("failed to decode u64".to_string()))?;
    *pos = end;
    Ok(u64::from_le_bytes(bytes))
}

fn read_f64_le(slice: &[u8], pos: &mut usize) -> Result<f64, IoError> {
    let end = pos
        .checked_add(8)
        .ok_or_else(|| IoError::InvalidHvxGrp("integer overflow reading f64".to_string()))?;
    let bytes: [u8; 8] = slice
        .get(*pos..end)
        .ok_or_else(|| IoError::InvalidHvxGrp("unexpected EOF reading f64".to_string()))?
        .try_into()
        .map_err(|_| IoError::InvalidHvxGrp("failed to decode f64".to_string()))?;
    *pos = end;
    Ok(f64::from_le_bytes(bytes))
}

fn decode_header(buf: &[u8]) -> Result<HvxGrpHeader, IoError> {
    if buf.len() < HVXGRP_HEADER_SIZE {
        return Err(IoError::InvalidHvxGrp(format!(
            "file too short for header: {} bytes (expected at least {HVXGRP_HEADER_SIZE})",
            buf.len()
        )));
    }
    if buf[0..8] != HVXGRP_MAGIC {
        return Err(IoError::InvalidHvxGrp(
            "invalid magic bytes (expected HVXGRP)".to_string(),
        ));
    }
    let mut pos = 8;
    let schema_version = read_u32_le(buf, &mut pos)?;
    if schema_version != HVXGRP_SCHEMA_VERSION {
        return Err(IoError::UnsupportedSchemaVersion {
            context: ".hvxgrp",
            found: schema_version,
            supported: HVXGRP_SCHEMA_VERSION,
        });
    }
    let flags = read_u32_le(buf, &mut pos)?;
    if (flags & !KNOWN_FLAGS_MASK) != 0 {
        return Err(IoError::InvalidHvxGrp(format!(
            "unknown header flags: 0x{flags:08x}"
        )));
    }
    let ox = read_f64_le(buf, &mut pos)?;
    let oy = read_f64_le(buf, &mut pos)?;
    let oz = read_f64_le(buf, &mut pos)?;
    if !ox.is_finite() || !oy.is_finite() || !oz.is_finite() {
        return Err(IoError::InvalidHvxGrp(
            "non-finite origin in header".to_string(),
        ));
    }
    let toc_offset = read_u64_le(buf, &mut pos)?;
    let toc_len = read_u64_le(buf, &mut pos)?;
    let layer_count = read_u32_le(buf, &mut pos)?;

    Ok(HvxGrpHeader {
        schema_version,
        flags,
        origin: [ox, oy, oz],
        toc_offset,
        toc_len,
        layer_count,
    })
}

fn encode_header(header: &HvxGrpHeader) -> Vec<u8> {
    let mut out = Vec::with_capacity(HVXGRP_HEADER_SIZE);
    out.extend_from_slice(&HVXGRP_MAGIC);
    write_u32_le(&mut out, header.schema_version);
    write_u32_le(&mut out, header.flags);
    write_f64_le(&mut out, header.origin[0]);
    write_f64_le(&mut out, header.origin[1]);
    write_f64_le(&mut out, header.origin[2]);
    write_u64_le(&mut out, header.toc_offset);
    write_u64_le(&mut out, header.toc_len);
    write_u32_le(&mut out, header.layer_count);
    out
}

fn compress_zstd(raw: &[u8]) -> Result<Vec<u8>, IoError> {
    zstd::stream::encode_all(Cursor::new(raw), DEFAULT_ZSTD_LEVEL)
        .map_err(|e| IoError::InvalidHvxGrp(format!("zstd compress failed: {e}")))
}

fn decompress_zstd_bounded(compressed: &[u8], max_bytes: usize) -> Result<Vec<u8>, IoError> {
    let decoder = zstd::stream::read::Decoder::new(Cursor::new(compressed))
        .map_err(|e| IoError::InvalidHvxGrp(format!("zstd decoder init failed: {e}")))?;
    let mut out = Vec::new();
    let mut limited = decoder.take((max_bytes as u64).saturating_add(1));
    limited
        .read_to_end(&mut out)
        .map_err(|e| IoError::InvalidHvxGrp(format!("zstd decompress failed: {e}")))?;
    if out.len() > max_bytes {
        return Err(IoError::InvalidHvxGrp(format!(
            "decompressed payload exceeds safety limit of {max_bytes} bytes"
        )));
    }
    Ok(out)
}

fn compute_raw_aabb(data: &RawImportData) -> Option<Aabb3> {
    let mut acc: Option<Aabb3> = None;
    let mut expand = |p: Vec3| {
        if !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite() {
            return;
        }
        match &mut acc {
            Some(aabb) => aabb.expand_point(p),
            None => acc = Some(Aabb3::new(p, p)),
        }
    };
    for &p in &data.points.points {
        expand(p);
    }
    for poly in &data.strings.polylines {
        for &v in &poly.vertices {
            expand(v);
        }
    }
    for &v in &data.mesh.vertices {
        expand(v);
    }
    for t in &data.texts {
        expand(t.position);
    }
    acc
}

fn compute_integer_origin(inputs: &[HvxGrpLayerInput]) -> [f64; 3] {
    let mut acc: Option<Aabb3> = None;
    for input in inputs {
        if let Some(aabb) = compute_raw_aabb(&input.data) {
            match &mut acc {
                Some(total) => total.expand_aabb(aabb),
                None => acc = Some(aabb),
            }
        }
    }
    match acc {
        Some(aabb) => [aabb.min.x.floor(), aabb.min.y.floor(), aabb.min.z.floor()],
        None => [0.0, 0.0, 0.0],
    }
}

fn encode_layer_payload(data: &RawImportData, origin: [f64; 3]) -> Result<Vec<u8>, IoError> {
    let [ox, oy, oz] = origin;

    let mut rel_texts = Vec::with_capacity(data.texts.len());
    for t in &data.texts {
        let mut cloned = t.clone();
        cloned.position = Vec3::new(t.position.x - ox, t.position.y - oy, t.position.z - oz);
        rel_texts.push(cloned);
    }

    let mut polylines_meta = Vec::with_capacity(data.strings.polylines.len());
    let mut total_poly_vertices: u64 = 0;
    for (idx, poly) in data.strings.polylines.iter().enumerate() {
        let vcount = poly.vertices.len() as u64;
        total_poly_vertices = total_poly_vertices
            .checked_add(vcount)
            .ok_or_else(|| IoError::InvalidHvxGrp("polyline vertex count overflow".to_string()))?;
        polylines_meta.push(HvxGrpPolylineMeta {
            closed: poly.closed,
            layer: poly.layer.clone(),
            string_id: poly.string_id.clone(),
            vertex_count: vcount,
            style: data.polyline_styles.get(idx).cloned().flatten(),
        });
    }

    let meta = HvxGrpLayerMeta {
        layer_styles: data.layer_styles.clone(),
        point_layers: data.points.layers.clone(),
        point_colors: data.point_colors.clone(),
        polylines: polylines_meta,
        mesh_layers: data.mesh.layers.clone(),
        mesh_triangle_colors: data.mesh_triangle_colors.clone(),
        texts: rel_texts,
    };

    let meta_json = serde_json::to_vec(&meta)
        .map_err(|e| IoError::InvalidHvxGrp(format!("failed to serialize layer metadata: {e}")))?;
    let meta_len = u32::try_from(meta_json.len())
        .map_err(|_| IoError::InvalidHvxGrp("layer metadata exceeds u32::MAX bytes".to_string()))?;

    let point_count = data.points.points.len() as u64;
    let mesh_vtx_count = data.mesh.vertices.len() as u64;
    let mesh_tri_count = data.mesh.triangles.len() as u64;

    let est_size = 4
        + meta_json.len()
        + 32
        + (data.points.points.len() + total_poly_vertices as usize + data.mesh.vertices.len()) * 24
        + data.mesh.triangles.len() * 12;
    let mut raw = Vec::with_capacity(est_size);

    write_u32_le(&mut raw, meta_len);
    raw.extend_from_slice(&meta_json);

    write_u64_le(&mut raw, point_count);
    for p in &data.points.points {
        write_f64_le(&mut raw, p.x - ox);
        write_f64_le(&mut raw, p.y - oy);
        write_f64_le(&mut raw, p.z - oz);
    }

    write_u64_le(&mut raw, total_poly_vertices);
    for poly in &data.strings.polylines {
        for v in &poly.vertices {
            write_f64_le(&mut raw, v.x - ox);
            write_f64_le(&mut raw, v.y - oy);
            write_f64_le(&mut raw, v.z - oz);
        }
    }

    write_u64_le(&mut raw, mesh_vtx_count);
    for v in &data.mesh.vertices {
        write_f64_le(&mut raw, v.x - ox);
        write_f64_le(&mut raw, v.y - oy);
        write_f64_le(&mut raw, v.z - oz);
    }

    write_u64_le(&mut raw, mesh_tri_count);
    for tri in &data.mesh.triangles {
        write_u32_le(&mut raw, tri[0]);
        write_u32_le(&mut raw, tri[1]);
        write_u32_le(&mut raw, tri[2]);
    }

    Ok(raw)
}

fn decode_layer_payload(raw: &[u8], origin: [f64; 3]) -> Result<RawImportData, IoError> {
    let [ox, oy, oz] = origin;
    let mut pos = 0usize;

    let meta_len = read_u32_le(raw, &mut pos)? as usize;
    let meta_end = pos
        .checked_add(meta_len)
        .ok_or_else(|| IoError::InvalidHvxGrp("metadata length overflow".to_string()))?;
    let meta_slice = raw
        .get(pos..meta_end)
        .ok_or_else(|| IoError::InvalidHvxGrp("truncated layer metadata".to_string()))?;
    pos = meta_end;

    let meta: HvxGrpLayerMeta = serde_json::from_slice(meta_slice)
        .map_err(|e| IoError::InvalidHvxGrp(format!("invalid layer metadata JSON: {e}")))?;

    let point_count = read_u64_le(raw, &mut pos)? as usize;
    let mut points = Vec::with_capacity(point_count);
    for _ in 0..point_count {
        let x = read_f64_le(raw, &mut pos)? + ox;
        let y = read_f64_le(raw, &mut pos)? + oy;
        let z = read_f64_le(raw, &mut pos)? + oz;
        points.push(Vec3::new(x, y, z));
    }

    let total_poly_vertices = read_u64_le(raw, &mut pos)? as usize;
    let mut read_poly_vertices = 0usize;
    let mut polylines = Vec::with_capacity(meta.polylines.len());
    let mut polyline_styles = Vec::with_capacity(meta.polylines.len());
    for pm in meta.polylines {
        let vcount = pm.vertex_count as usize;
        read_poly_vertices = read_poly_vertices
            .checked_add(vcount)
            .ok_or_else(|| IoError::InvalidHvxGrp("polyline vertex sum overflow".to_string()))?;
        if read_poly_vertices > total_poly_vertices {
            return Err(IoError::InvalidHvxGrp(
                "polyline vertex counts exceed buffer".to_string(),
            ));
        }
        let mut vertices = Vec::with_capacity(vcount);
        for _ in 0..vcount {
            let x = read_f64_le(raw, &mut pos)? + ox;
            let y = read_f64_le(raw, &mut pos)? + oy;
            let z = read_f64_le(raw, &mut pos)? + oz;
            vertices.push(Vec3::new(x, y, z));
        }
        polylines.push(Polyline3D {
            vertices,
            closed: pm.closed,
            layer: pm.layer,
            string_id: pm.string_id,
        });
        polyline_styles.push(pm.style);
    }

    let mesh_vtx_count = read_u64_le(raw, &mut pos)? as usize;
    let mut mesh_vertices = Vec::with_capacity(mesh_vtx_count);
    for _ in 0..mesh_vtx_count {
        let x = read_f64_le(raw, &mut pos)? + ox;
        let y = read_f64_le(raw, &mut pos)? + oy;
        let z = read_f64_le(raw, &mut pos)? + oz;
        mesh_vertices.push(Vec3::new(x, y, z));
    }

    let mesh_tri_count = read_u64_le(raw, &mut pos)? as usize;
    let mut mesh_triangles = Vec::with_capacity(mesh_tri_count);
    for _ in 0..mesh_tri_count {
        let a = read_u32_le(raw, &mut pos)?;
        let b = read_u32_le(raw, &mut pos)?;
        let c = read_u32_le(raw, &mut pos)?;
        mesh_triangles.push([a, b, c]);
    }

    let mut texts = Vec::with_capacity(meta.texts.len());
    for mut t in meta.texts {
        t.position = Vec3::new(t.position.x + ox, t.position.y + oy, t.position.z + oz);
        texts.push(t);
    }

    let mut point_layers = meta.point_layers;
    point_layers.resize(point_count, String::new());
    let mut point_colors = meta.point_colors;
    point_colors.resize(point_count, None);

    let mut mesh_layers = meta.mesh_layers;
    mesh_layers.resize(mesh_tri_count, String::new());
    let mut mesh_triangle_colors = meta.mesh_triangle_colors;
    mesh_triangle_colors.resize(mesh_tri_count, None);

    Ok(RawImportData {
        points: PointCloud {
            points,
            layers: point_layers,
        },
        strings: StringSet { polylines },
        mesh: RawTriangleMesh {
            vertices: mesh_vertices,
            triangles: mesh_triangles,
            layers: mesh_layers,
        },
        texts,
        layer_styles: meta.layer_styles,
        polyline_styles,
        point_colors,
        mesh_triangle_colors,
    })
}

fn assemble_hvxgrp_bytes(
    origin: [f64; 3],
    chunks: Vec<(HvxGrpLayerEntry, Vec<u8>)>,
) -> Result<(Vec<u8>, HvxGrpIndex), IoError> {
    let mut body = Vec::new();
    let mut entries = Vec::with_capacity(chunks.len());
    let mut cursor = HVXGRP_HEADER_SIZE as u64;

    for (mut entry, compressed_bytes) in chunks {
        entry.byte_offset = cursor;
        entry.compressed_len = compressed_bytes.len() as u64;
        cursor = cursor
            .checked_add(entry.compressed_len)
            .ok_or_else(|| IoError::InvalidHvxGrp("file size overflow".to_string()))?;
        body.extend_from_slice(&compressed_bytes);
        entries.push(entry);
    }

    let index = HvxGrpIndex {
        schema_version: HVXGRP_SCHEMA_VERSION,
        origin,
        layers: entries,
    };

    let toc_json = serde_json::to_vec(&index)
        .map_err(|e| IoError::InvalidHvxGrp(format!("failed to serialize TOC: {e}")))?;
    let toc_compressed = compress_zstd(&toc_json)?;

    let header = HvxGrpHeader {
        schema_version: HVXGRP_SCHEMA_VERSION,
        flags: HVXGRP_FLAG_ZSTD,
        origin,
        toc_offset: cursor,
        toc_len: toc_compressed.len() as u64,
        layer_count: u32::try_from(index.layers.len())
            .map_err(|_| IoError::InvalidHvxGrp("layer count exceeds u32::MAX".to_string()))?,
    };

    let mut out = Vec::with_capacity(HVXGRP_HEADER_SIZE + body.len() + toc_compressed.len());
    out.extend_from_slice(&encode_header(&header));
    out.extend_from_slice(&body);
    out.extend_from_slice(&toc_compressed);
    Ok((out, index))
}

fn build_layer_chunk(
    input: &HvxGrpLayerInput,
    origin: [f64; 3],
    imported_at_unix: u64,
) -> Result<(HvxGrpLayerEntry, Vec<u8>), IoError> {
    let raw = encode_layer_payload(&input.data, origin)?;
    let uncompressed_len = raw.len() as u64;
    let compressed = compress_zstd(&raw)?;
    let sha256 = compute_bytes_sha256(&compressed);
    let entry = HvxGrpLayerEntry {
        name: input.name.clone(),
        byte_offset: 0,
        compressed_len: compressed.len() as u64,
        uncompressed_len,
        sha256,
        point_count: input.data.points.points.len(),
        line_count: input.data.strings.polylines.len(),
        triangle_count: input.data.mesh.triangles.len(),
        text_count: input.data.texts.len(),
        aabb: compute_raw_aabb(&input.data),
        source_file: input.source_file.clone(),
        source_sha256: input.source_sha256.clone(),
        imported_at_unix: Some(imported_at_unix),
    };
    Ok((entry, compressed))
}

fn read_raw_chunk_from_file(file: &mut File, entry: &HvxGrpLayerEntry) -> Result<Vec<u8>, IoError> {
    file.seek(SeekFrom::Start(entry.byte_offset))?;
    let len = usize::try_from(entry.compressed_len)
        .map_err(|_| IoError::InvalidHvxGrp("compressed layer length overflow".to_string()))?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

/// Create an empty `.hvxgrp` container file atomically on disk.
pub fn create_empty_hvxgrp_file(
    path: &Path,
    origin: [f64; 3],
    safe_opts: &SafeWriteOptions,
) -> Result<(HvxGrpIndex, FileFingerprint), IoError> {
    if !origin[0].is_finite() || !origin[1].is_finite() || !origin[2].is_finite() {
        return Err(IoError::InvalidHvxGrp(
            "origin coordinates must be finite".to_string(),
        ));
    }
    let (bytes, index) = assemble_hvxgrp_bytes(origin, Vec::new())?;
    let fp = safe_write_bytes_with_backup(path, &bytes, safe_opts)?;
    Ok((index, fp))
}

/// Inspect a `.hvxgrp` file by reading ONLY its 60-byte header and compressed TOC.
///
/// Layer geometry payloads are never decompressed during inspection.
pub fn inspect_hvxgrp_file(path: &Path) -> Result<HvxGrpIndex, IoError> {
    let mut file = File::open(path)?;
    let file_len = file.metadata()?.len();
    let mut header_buf = [0u8; HVXGRP_HEADER_SIZE];
    file.read_exact(&mut header_buf)
        .map_err(|e| IoError::InvalidHvxGrp(format!("failed to read header: {e}")))?;
    let header = decode_header(&header_buf)?;

    let toc_end = header
        .toc_offset
        .checked_add(header.toc_len)
        .ok_or_else(|| IoError::InvalidHvxGrp("TOC offset+len overflow".to_string()))?;
    if header.toc_offset < HVXGRP_HEADER_SIZE as u64 || toc_end > file_len {
        return Err(IoError::InvalidHvxGrp(format!(
            "TOC range {}..{} out of file bounds ({file_len})",
            header.toc_offset, toc_end
        )));
    }

    file.seek(SeekFrom::Start(header.toc_offset))?;
    let toc_len = usize::try_from(header.toc_len)
        .map_err(|_| IoError::InvalidHvxGrp("TOC length overflow".to_string()))?;
    let mut toc_buf = vec![0u8; toc_len];
    file.read_exact(&mut toc_buf)?;

    let toc_bytes = if (header.flags & HVXGRP_FLAG_ZSTD) != 0 {
        decompress_zstd_bounded(&toc_buf, MAX_TOC_DECOMPRESSED_BYTES)?
    } else {
        toc_buf
    };

    let index: HvxGrpIndex = serde_json::from_slice(&toc_bytes)
        .map_err(|e| IoError::InvalidHvxGrp(format!("corrupt TOC JSON: {e}")))?;

    if index.layers.len() != header.layer_count as usize {
        return Err(IoError::InvalidHvxGrp(format!(
            "TOC layer count mismatch: header={}, toc={}",
            header.layer_count,
            index.layers.len()
        )));
    }
    for entry in &index.layers {
        let end = entry
            .byte_offset
            .checked_add(entry.compressed_len)
            .ok_or_else(|| IoError::InvalidHvxGrp("layer byte range overflow".to_string()))?;
        if entry.byte_offset < HVXGRP_HEADER_SIZE as u64 || end > header.toc_offset {
            return Err(IoError::InvalidHvxGrp(format!(
                "layer '{}' byte range {}..{} overlaps header or TOC",
                entry.name, entry.byte_offset, end
            )));
        }
    }

    Ok(index)
}

/// Lazily load and decompress a single layer by name from a `.hvxgrp` file.
pub fn read_hvxgrp_layer_by_name(
    path: &Path,
    index: &HvxGrpIndex,
    layer_name: &str,
) -> Result<RawImportData, IoError> {
    let entry = index
        .layers
        .iter()
        .find(|l| l.name == layer_name)
        .ok_or_else(|| {
            IoError::InvalidHvxGrp(format!(
                "layer '{layer_name}' not found in '{}'",
                path.display()
            ))
        })?;

    let mut file = File::open(path)?;
    let compressed = read_raw_chunk_from_file(&mut file, entry)?;
    let raw = decompress_zstd_bounded(&compressed, MAX_LAYER_DECOMPRESSED_BYTES)?;
    decode_layer_payload(&raw, index.origin)
}

/// Load the TOC and all layers from a `.hvxgrp` file.
pub fn read_hvxgrp_all_layers(
    path: &Path,
) -> Result<(HvxGrpIndex, Vec<(String, RawImportData)>), IoError> {
    let index = inspect_hvxgrp_file(path)?;
    let mut file = File::open(path)?;
    let mut out = Vec::with_capacity(index.layers.len());
    for entry in &index.layers {
        let compressed = read_raw_chunk_from_file(&mut file, entry)?;
        let raw = decompress_zstd_bounded(&compressed, MAX_LAYER_DECOMPRESSED_BYTES)?;
        let data = decode_layer_payload(&raw, index.origin)?;
        out.push((entry.name.clone(), data));
    }
    Ok((index, out))
}

fn append_raw_import_data(dst: &mut RawImportData, src: &RawImportData) {
    dst.points.points.extend_from_slice(&src.points.points);
    dst.points.layers.extend(src.points.layers.iter().cloned());
    dst.point_colors.extend_from_slice(&src.point_colors);
    dst.point_colors.resize(dst.points.points.len(), None);

    dst.strings
        .polylines
        .extend(src.strings.polylines.iter().cloned());
    dst.polyline_styles
        .extend(src.polyline_styles.iter().cloned());
    dst.polyline_styles
        .resize(dst.strings.polylines.len(), None);

    let vtx_offset = dst.mesh.vertices.len() as u32;
    dst.mesh.vertices.extend_from_slice(&src.mesh.vertices);
    for tri in &src.mesh.triangles {
        dst.mesh.triangles.push([
            tri[0] + vtx_offset,
            tri[1] + vtx_offset,
            tri[2] + vtx_offset,
        ]);
    }
    dst.mesh.layers.extend(src.mesh.layers.iter().cloned());
    dst.mesh_triangle_colors
        .extend_from_slice(&src.mesh_triangle_colors);
    dst.mesh_triangle_colors
        .resize(dst.mesh.triangles.len(), None);

    dst.texts.extend(src.texts.iter().cloned());
    for (k, v) in &src.layer_styles {
        dst.layer_styles
            .entry(k.clone())
            .or_insert_with(|| v.clone());
    }
}

fn unique_layer_name(desired: &str, used: &HashSet<String>) -> String {
    let base = if desired.trim().is_empty() {
        "LAYER"
    } else {
        desired.trim()
    };
    if !used.contains(&base.to_ascii_lowercase()) {
        return base.to_string();
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{base} ({n})");
        if !used.contains(&candidate.to_ascii_lowercase()) {
            return candidate;
        }
        n += 1;
    }
}

/// Insert or update layers in an existing or new `.hvxgrp` file.
///
/// Untouched existing layers are copied as raw compressed bytes without recompression.
/// Returns `(updated_index, final_layer_names_for_inputs, new_fingerprint)`.
pub fn upsert_layers_into_hvxgrp(
    path: &Path,
    new_layers: &[HvxGrpLayerInput],
    conflict_policy: LayerConflictPolicy,
    safe_opts: &SafeWriteOptions,
) -> Result<(HvxGrpIndex, Vec<String>, FileFingerprint), IoError> {
    let now = current_unix_seconds();

    let (origin, mut chunks): ([f64; 3], Vec<(HvxGrpLayerEntry, Vec<u8>)>) = if path.is_file() {
        let existing_index = inspect_hvxgrp_file(path)?;
        let mut file = File::open(path)?;
        let mut existing_chunks = Vec::with_capacity(existing_index.layers.len());
        for entry in existing_index.layers {
            let compressed = read_raw_chunk_from_file(&mut file, &entry)?;
            existing_chunks.push((entry, compressed));
        }
        let origin = if existing_chunks.is_empty()
            && existing_index.origin == [0.0, 0.0, 0.0]
            && !new_layers.is_empty()
        {
            compute_integer_origin(new_layers)
        } else {
            existing_index.origin
        };
        (origin, existing_chunks)
    } else {
        (compute_integer_origin(new_layers), Vec::new())
    };

    let mut used_lower: HashSet<String> = chunks
        .iter()
        .map(|(e, _)| e.name.to_ascii_lowercase())
        .collect();
    let mut final_names = Vec::with_capacity(new_layers.len());

    for input in new_layers {
        let desired_name = if input.name.trim().is_empty() {
            "LAYER".to_string()
        } else {
            input.name.trim().to_string()
        };
        let desired_lower = desired_name.to_ascii_lowercase();
        let existing_pos = chunks
            .iter()
            .position(|(e, _)| e.name.eq_ignore_ascii_case(&desired_name));

        match (existing_pos, conflict_policy) {
            (None, _) => {
                let mut adjusted = input.clone();
                adjusted.name = desired_name.clone();
                let chunk = build_layer_chunk(&adjusted, origin, now)?;
                used_lower.insert(desired_lower);
                chunks.push(chunk);
                final_names.push(desired_name);
            }
            (Some(_), LayerConflictPolicy::AutoRename) => {
                let unique = unique_layer_name(&desired_name, &used_lower);
                let mut adjusted = input.clone();
                adjusted.name = unique.clone();
                let chunk = build_layer_chunk(&adjusted, origin, now)?;
                used_lower.insert(unique.to_ascii_lowercase());
                chunks.push(chunk);
                final_names.push(unique);
            }
            (Some(pos), LayerConflictPolicy::Overwrite) => {
                let mut adjusted = input.clone();
                adjusted.name = chunks[pos].0.name.clone();
                let chunk = build_layer_chunk(&adjusted, origin, now)?;
                let kept_name = chunk.0.name.clone();
                chunks[pos] = chunk;
                final_names.push(kept_name);
            }
            (Some(pos), LayerConflictPolicy::Merge) => {
                let existing_compressed = &chunks[pos].1;
                let existing_raw =
                    decompress_zstd_bounded(existing_compressed, MAX_LAYER_DECOMPRESSED_BYTES)?;
                let mut merged_data = decode_layer_payload(&existing_raw, origin)?;
                append_raw_import_data(&mut merged_data, &input.data);
                let kept_name = chunks[pos].0.name.clone();
                let merged_input = HvxGrpLayerInput {
                    name: kept_name.clone(),
                    data: merged_data,
                    source_file: input
                        .source_file
                        .clone()
                        .or_else(|| chunks[pos].0.source_file.clone()),
                    source_sha256: input
                        .source_sha256
                        .clone()
                        .or_else(|| chunks[pos].0.source_sha256.clone()),
                };
                chunks[pos] = build_layer_chunk(&merged_input, origin, now)?;
                final_names.push(kept_name);
            }
        }
    }

    let (bytes, index) = assemble_hvxgrp_bytes(origin, chunks)?;
    let fp = safe_write_bytes_with_backup(path, &bytes, safe_opts)?;
    Ok((index, final_names, fp))
}

/// Remove a layer by name from a `.hvxgrp` file without recompressing remaining layers.
pub fn delete_layer_from_hvxgrp(
    path: &Path,
    layer_name: &str,
    safe_opts: &SafeWriteOptions,
) -> Result<(HvxGrpIndex, FileFingerprint), IoError> {
    let existing_index = inspect_hvxgrp_file(path)?;
    let mut file = File::open(path)?;
    let mut kept = Vec::with_capacity(existing_index.layers.len());
    let mut removed = false;
    for entry in existing_index.layers {
        if entry.name == layer_name {
            removed = true;
            continue;
        }
        let compressed = read_raw_chunk_from_file(&mut file, &entry)?;
        kept.push((entry, compressed));
    }
    drop(file);
    if !removed {
        return Err(IoError::InvalidHvxGrp(format!(
            "layer '{layer_name}' not found in '{}'",
            path.display()
        )));
    }
    let (bytes, index) = assemble_hvxgrp_bytes(existing_index.origin, kept)?;
    let fp = safe_write_bytes_with_backup(path, &bytes, safe_opts)?;
    Ok((index, fp))
}

/// Rename a layer inside a `.hvxgrp` file without recompressing any layer payload.
pub fn rename_layer_in_hvxgrp(
    path: &Path,
    old_name: &str,
    new_name: &str,
    safe_opts: &SafeWriteOptions,
) -> Result<(HvxGrpIndex, FileFingerprint), IoError> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Err(IoError::InvalidHvxGrp(
            "new layer name cannot be empty".to_string(),
        ));
    }
    let existing_index = inspect_hvxgrp_file(path)?;
    if existing_index
        .layers
        .iter()
        .any(|l| l.name != old_name && l.name.eq_ignore_ascii_case(trimmed))
    {
        return Err(IoError::InvalidHvxGrp(format!(
            "layer '{trimmed}' already exists in '{}'",
            path.display()
        )));
    }

    let mut file = File::open(path)?;
    let mut chunks = Vec::with_capacity(existing_index.layers.len());
    let mut renamed = false;
    for mut entry in existing_index.layers {
        let compressed = read_raw_chunk_from_file(&mut file, &entry)?;
        if entry.name == old_name {
            entry.name = trimmed.to_string();
            renamed = true;
        }
        chunks.push((entry, compressed));
    }
    drop(file);
    if !renamed {
        return Err(IoError::InvalidHvxGrp(format!(
            "layer '{old_name}' not found in '{}'",
            path.display()
        )));
    }
    let (bytes, index) = assemble_hvxgrp_bytes(existing_index.origin, chunks)?;
    let fp = safe_write_bytes_with_backup(path, &bytes, safe_opts)?;
    Ok((index, fp))
}

/// Summarize per-layer entity counts inside a parsed `RawImportData`.
#[must_use]
pub fn summarize_raw_import_layers(raw: &RawImportData) -> Vec<DxfLayerSummary> {
    let mut map: BTreeMap<String, DxfLayerSummary> = BTreeMap::new();
    fn entry_for<'a>(
        map: &'a mut BTreeMap<String, DxfLayerSummary>,
        layer: &str,
    ) -> &'a mut DxfLayerSummary {
        let key = if layer.trim().is_empty() {
            "0".to_string()
        } else {
            layer.trim().to_string()
        };
        map.entry(key.clone()).or_insert(DxfLayerSummary {
            name: key,
            point_count: 0,
            line_count: 0,
            triangle_count: 0,
            text_count: 0,
        })
    }

    for layer in &raw.points.layers {
        entry_for(&mut map, layer).point_count += 1;
    }
    for poly in &raw.strings.polylines {
        entry_for(&mut map, &poly.layer).line_count += 1;
    }
    for layer in &raw.mesh.layers {
        entry_for(&mut map, layer).triangle_count += 1;
    }
    for t in &raw.texts {
        entry_for(&mut map, &t.layer).text_count += 1;
    }

    map.into_values().collect()
}

/// Parse an ASCII DXF file once and return its raw data, per-layer summary, and diagnostics.
pub fn inspect_dxf_layers(
    path: &Path,
    options: &DxfReadOptions,
) -> Result<(RawImportData, Vec<DxfLayerSummary>, DiagnosticReport), IoError> {
    let (raw, report) = read_dxf_file(path, options)?;
    let summary = summarize_raw_import_layers(&raw);
    Ok((raw, summary, report))
}

fn canonical_layer_name(raw_layer: &str) -> String {
    let trimmed = raw_layer.trim();
    if trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

fn filter_raw_import_by_layer_set(
    raw: &RawImportData,
    allowed_lower: Option<&HashSet<String>>,
) -> RawImportData {
    let mut out = RawImportData::default();
    let matches = |layer: &str| -> bool {
        match allowed_lower {
            None => true,
            Some(set) => set.contains(&canonical_layer_name(layer).to_ascii_lowercase()),
        }
    };

    for (idx, &pt) in raw.points.points.iter().enumerate() {
        let layer = raw
            .points
            .layers
            .get(idx)
            .map(String::as_str)
            .unwrap_or("0");
        if matches(layer) {
            out.points.push(pt, layer);
            out.point_colors
                .push(raw.point_colors.get(idx).copied().flatten());
        }
    }

    for (idx, poly) in raw.strings.polylines.iter().enumerate() {
        if matches(&poly.layer) {
            out.strings.polylines.push(poly.clone());
            out.polyline_styles
                .push(raw.polyline_styles.get(idx).cloned().flatten());
        }
    }

    // Remap mesh vertices cleanly for the filtered triangles.
    let mut vtx_remap: BTreeMap<u32, u32> = BTreeMap::new();
    for (idx, tri) in raw.mesh.triangles.iter().enumerate() {
        let layer = raw.mesh.layers.get(idx).map(String::as_str).unwrap_or("0");
        if matches(layer) {
            let mut mapped = [0u32; 3];
            let mut valid = true;
            for (slot, &old_v) in tri.iter().enumerate() {
                if let Some(&new_v) = vtx_remap.get(&old_v) {
                    mapped[slot] = new_v;
                } else if let Some(&pos) = raw.mesh.vertices.get(old_v as usize) {
                    let new_v = out.mesh.vertices.len() as u32;
                    out.mesh.vertices.push(pos);
                    vtx_remap.insert(old_v, new_v);
                    mapped[slot] = new_v;
                } else {
                    valid = false;
                    break;
                }
            }
            if valid {
                out.mesh.triangles.push(mapped);
                out.mesh.layers.push(layer.to_string());
                out.mesh_triangle_colors
                    .push(raw.mesh_triangle_colors.get(idx).copied().flatten());
            }
        }
    }

    for t in &raw.texts {
        if matches(&t.layer) {
            out.texts.push(t.clone());
        }
    }

    for (k, v) in &raw.layer_styles {
        if matches(k) {
            out.layer_styles.insert(k.clone(), v.clone());
        }
    }

    out
}

/// Partition a parsed `RawImportData` into `.hvxgrp` layer inputs according to user selection.
///
/// - When `merge_single_layer` is `Some(target_name)`: merges all selected layers (or all layers
///   if `selected_layers` is empty) into a single layer named `target_name`, preserving every
///   source `layer_styles` entry and per-entity override so rendering stays 100% identical.
/// - When `merge_single_layer` is `None`: creates one `.hvxgrp` layer per selected DXF layer
///   (or all DXF layers if `selected_layers` is empty).
#[must_use]
pub fn partition_raw_import_for_hvxgrp(
    raw: &RawImportData,
    merge_single_layer: Option<&str>,
    selected_layers: &[String],
    source_file: Option<String>,
    source_sha256: Option<String>,
) -> Vec<HvxGrpLayerInput> {
    if let Some(single_name) = merge_single_layer {
        let allowed = if selected_layers.is_empty() {
            None
        } else {
            Some(
                selected_layers
                    .iter()
                    .map(|s| canonical_layer_name(s).to_ascii_lowercase())
                    .collect::<HashSet<_>>(),
            )
        };
        let filtered = filter_raw_import_by_layer_set(raw, allowed.as_ref());
        return vec![HvxGrpLayerInput {
            name: single_name.trim().to_string(),
            data: filtered,
            source_file,
            source_sha256,
        }];
    }

    let targets: Vec<String> = if selected_layers.is_empty() {
        summarize_raw_import_layers(raw)
            .into_iter()
            .map(|s| s.name)
            .collect()
    } else {
        selected_layers.to_vec()
    };

    let mut inputs = Vec::with_capacity(targets.len());
    for layer_name in targets {
        let mut set = HashSet::with_capacity(1);
        set.insert(canonical_layer_name(&layer_name).to_ascii_lowercase());
        let data = filter_raw_import_by_layer_set(raw, Some(&set));
        inputs.push(HvxGrpLayerInput {
            name: layer_name,
            data,
            source_file: source_file.clone(),
            source_sha256: source_sha256.clone(),
        });
    }
    inputs
}

/// Convert an entire Mincom `.dgn` file into a native compressed `.hvxgrp` container.
///
/// Preserves every layer, its name, `f64` coordinates (promoted from `.dgn`), texts, and
/// entity styles, while leaving the source `.dgn` completely untouched (read-only).
pub fn convert_dgn_file_to_hvxgrp(
    dgn_path: &Path,
    hvxgrp_path: &Path,
    safe_opts: &SafeWriteOptions,
) -> Result<(HvxGrpIndex, FileFingerprint), IoError> {
    let dgn_index = index_dgn_file(dgn_path)?;
    let source_file = dgn_path
        .file_name()
        .and_then(|s| s.to_str())
        .map(ToOwned::to_owned);
    let source_sha256 = compute_file_sha256(dgn_path).ok();
    let now = current_unix_seconds();

    let mut chunks = Vec::with_capacity(dgn_index.layers.len());
    for layer_idx in &dgn_index.layers {
        let (data, _report) = read_dgn_layer_from_index(
            dgn_path,
            dgn_index.origin,
            &layer_idx.summary.name,
            &layer_idx.records,
        )?;
        let input = HvxGrpLayerInput {
            name: layer_idx.summary.name.clone(),
            data,
            source_file: source_file.clone(),
            source_sha256: source_sha256.clone(),
        };
        chunks.push(build_layer_chunk(&input, dgn_index.origin, now)?);
    }

    let (bytes, index) = assemble_hvxgrp_bytes(dgn_index.origin, chunks)?;
    let fp = safe_write_bytes_with_backup(hvxgrp_path, &bytes, safe_opts)?;
    Ok((index, fp))
}
