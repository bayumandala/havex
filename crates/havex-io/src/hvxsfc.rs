//! Native compressed multi-surface group container format (`.hvxsfc`) for Havex.
//!
//! Stores multiple baked final TIN surfaces (`TinMesh`) in one indexed container with
//! full `f64` UTM precision (relative to an integer-floored `origin`), independent
//! per-surface `zstd` compression, lazy loading by surface name, raw-chunk passthrough
//! for untouched surfaces, and 3-layer safe atomic writes.
//!
//! ## File Layout (v1, all integers and IEEE-754 floats little-endian)
//! - Fixed uncompressed header (60 bytes):
//!   - `magic: [u8; 8]` = `b"HVXSFC\0\0"`
//!   - `schema_version: u32` = `1`
//!   - `flags: u32` (bit 0: `zstd`-compressed payloads & TOC)
//!   - `origin: [f64; 3]` (24 bytes, UTM `f64` origin)
//!   - `toc_offset: u64` (8 bytes, file offset where compressed TOC begins)
//!   - `toc_len: u64` (8 bytes, byte length of compressed TOC)
//!   - `surface_count: u32` (4 bytes)
//! - Per-surface independent `zstd`-compressed chunks (sequential immediately after header):
//!   - Each chunk decompresses to:
//!     - `meta_json_len: u32` + `meta_json` (`HvxSfcSurfaceMeta`)
//!     - `vertex_count: u64` + `vertex_count * [f64; 3]` (relative to `origin`)
//!     - `triangle_count: u64` + `triangle_count * [u32; 3]`
//!     - `breakline_edge_count: u64` + `breakline_edge_count * [u32; 2]`
//! - Compressed TOC (`zstd` JSON of `HvxSfcIndex`) at `toc_offset..toc_offset + toc_len`.

use crate::error::IoError;
use crate::hvxbin::DEFAULT_ZSTD_LEVEL;
use crate::project_io::compute_bytes_sha256;
use crate::safe_write::{safe_write_bytes_with_backup, FileFingerprint, SafeWriteOptions};
use havex_domain::LayerAuditRecipe;
use havex_geom::{Aabb3, TinMesh, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Magic header bytes for `.hvxsfc` files.
pub const HVXSFC_MAGIC: [u8; 8] = *b"HVXSFC\0\0";
/// Current `.hvxsfc` schema version.
pub const HVXSFC_SCHEMA_VERSION: u32 = 1;
/// Fixed uncompressed header size in bytes (`8 + 4 + 4 + 24 + 8 + 8 + 4`).
pub const HVXSFC_HEADER_SIZE: usize = 60;
/// Flag bit 0: surface chunks and TOC are compressed with `zstd`.
pub const HVXSFC_FLAG_ZSTD: u32 = 1 << 0;

const KNOWN_FLAGS_MASK: u32 = HVXSFC_FLAG_ZSTD;
const MAX_TOC_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const MAX_SURFACE_DECOMPRESSED_BYTES: usize = 512 * 1024 * 1024;

fn default_surface_color() -> [f32; 4] {
    [0.62, 0.72, 0.56, 1.0]
}

/// Conflict resolution policy when inserting a surface whose name already exists in a `.hvxsfc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceConflictPolicy {
    /// Automatically append ` (2)`, ` (3)`, ... to keep both surfaces.
    #[default]
    AutoRename,
    /// Replace the existing surface with the newly inserted surface.
    Overwrite,
}

/// Summary of a single baked TIN surface inside a `.hvxsfc` container, stored in the TOC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HvxSfcSurfaceEntry {
    pub name: String,
    pub byte_offset: u64,
    pub compressed_len: u64,
    pub uncompressed_len: u64,
    pub sha256: String,
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub breakline_count: usize,
    pub area_2d_m2: f64,
    #[serde(default)]
    pub aabb: Option<Aabb3>,
    #[serde(default = "default_surface_color")]
    pub solid_color: [f32; 4],
    #[serde(default)]
    pub source_file: Option<String>,
    #[serde(default)]
    pub source_sha256: Option<String>,
    #[serde(default)]
    pub imported_at_unix: Option<u64>,
}

/// Lightweight index of a `.hvxsfc` file loaded from its header + TOC without decompressing chunks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HvxSfcIndex {
    pub schema_version: u32,
    pub origin: [f64; 3],
    pub surfaces: Vec<HvxSfcSurfaceEntry>,
}

/// Input payload for writing or upserting a baked TIN surface inside a `.hvxsfc` file.
#[derive(Debug, Clone)]
pub struct HvxSfcSurfaceInput {
    pub name: String,
    pub tin: TinMesh,
    pub solid_color: [f32; 4],
    pub audit_recipe: Option<LayerAuditRecipe>,
    pub source_file: Option<String>,
    pub source_sha256: Option<String>,
}

/// Decoded surface payload returned by lazy-loading a surface from a `.hvxsfc` file.
#[derive(Debug, Clone, PartialEq)]
pub struct HvxSfcSurfaceData {
    pub name: String,
    pub tin: TinMesh,
    pub solid_color: [f32; 4],
    pub audit_recipe: Option<LayerAuditRecipe>,
    pub source_file: Option<String>,
    pub source_sha256: Option<String>,
    pub imported_at_unix: Option<u64>,
}

#[derive(Debug, Clone, Copy)]
struct HvxSfcHeader {
    schema_version: u32,
    flags: u32,
    origin: [f64; 3],
    toc_offset: u64,
    toc_len: u64,
    surface_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HvxSfcSurfaceMeta {
    #[serde(default = "default_surface_color")]
    solid_color: [f32; 4],
    #[serde(default)]
    audit_recipe: Option<LayerAuditRecipe>,
    #[serde(default)]
    source_file: Option<String>,
    #[serde(default)]
    source_sha256: Option<String>,
    #[serde(default)]
    imported_at_unix: Option<u64>,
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
        .ok_or_else(|| IoError::InvalidHvxSfc("integer overflow reading u32".to_string()))?;
    let bytes: [u8; 4] = slice
        .get(*pos..end)
        .ok_or_else(|| IoError::InvalidHvxSfc("unexpected EOF reading u32".to_string()))?
        .try_into()
        .map_err(|_| IoError::InvalidHvxSfc("failed to decode u32".to_string()))?;
    *pos = end;
    Ok(u32::from_le_bytes(bytes))
}

fn read_u64_le(slice: &[u8], pos: &mut usize) -> Result<u64, IoError> {
    let end = pos
        .checked_add(8)
        .ok_or_else(|| IoError::InvalidHvxSfc("integer overflow reading u64".to_string()))?;
    let bytes: [u8; 8] = slice
        .get(*pos..end)
        .ok_or_else(|| IoError::InvalidHvxSfc("unexpected EOF reading u64".to_string()))?
        .try_into()
        .map_err(|_| IoError::InvalidHvxSfc("failed to decode u64".to_string()))?;
    *pos = end;
    Ok(u64::from_le_bytes(bytes))
}

fn read_f64_le(slice: &[u8], pos: &mut usize) -> Result<f64, IoError> {
    let end = pos
        .checked_add(8)
        .ok_or_else(|| IoError::InvalidHvxSfc("integer overflow reading f64".to_string()))?;
    let bytes: [u8; 8] = slice
        .get(*pos..end)
        .ok_or_else(|| IoError::InvalidHvxSfc("unexpected EOF reading f64".to_string()))?
        .try_into()
        .map_err(|_| IoError::InvalidHvxSfc("failed to decode f64".to_string()))?;
    *pos = end;
    Ok(f64::from_le_bytes(bytes))
}

fn decode_header(buf: &[u8]) -> Result<HvxSfcHeader, IoError> {
    if buf.len() < HVXSFC_HEADER_SIZE {
        return Err(IoError::InvalidHvxSfc(format!(
            "file too short for header: {} bytes (expected at least {HVXSFC_HEADER_SIZE})",
            buf.len()
        )));
    }
    if buf[0..8] != HVXSFC_MAGIC {
        return Err(IoError::InvalidHvxSfc(
            "invalid magic bytes (expected HVXSFC)".to_string(),
        ));
    }
    let mut pos = 8;
    let schema_version = read_u32_le(buf, &mut pos)?;
    if schema_version != HVXSFC_SCHEMA_VERSION {
        return Err(IoError::UnsupportedSchemaVersion {
            context: ".hvxsfc",
            found: schema_version,
            supported: HVXSFC_SCHEMA_VERSION,
        });
    }
    let flags = read_u32_le(buf, &mut pos)?;
    if (flags & !KNOWN_FLAGS_MASK) != 0 {
        return Err(IoError::InvalidHvxSfc(format!(
            "unknown header flags: 0x{flags:08x}"
        )));
    }
    let ox = read_f64_le(buf, &mut pos)?;
    let oy = read_f64_le(buf, &mut pos)?;
    let oz = read_f64_le(buf, &mut pos)?;
    if !ox.is_finite() || !oy.is_finite() || !oz.is_finite() {
        return Err(IoError::InvalidHvxSfc(
            "non-finite origin in header".to_string(),
        ));
    }
    let toc_offset = read_u64_le(buf, &mut pos)?;
    let toc_len = read_u64_le(buf, &mut pos)?;
    let surface_count = read_u32_le(buf, &mut pos)?;

    Ok(HvxSfcHeader {
        schema_version,
        flags,
        origin: [ox, oy, oz],
        toc_offset,
        toc_len,
        surface_count,
    })
}

fn encode_header(header: &HvxSfcHeader) -> Vec<u8> {
    let mut out = Vec::with_capacity(HVXSFC_HEADER_SIZE);
    out.extend_from_slice(&HVXSFC_MAGIC);
    write_u32_le(&mut out, header.schema_version);
    write_u32_le(&mut out, header.flags);
    write_f64_le(&mut out, header.origin[0]);
    write_f64_le(&mut out, header.origin[1]);
    write_f64_le(&mut out, header.origin[2]);
    write_u64_le(&mut out, header.toc_offset);
    write_u64_le(&mut out, header.toc_len);
    write_u32_le(&mut out, header.surface_count);
    out
}

fn compress_zstd(raw: &[u8]) -> Result<Vec<u8>, IoError> {
    zstd::stream::encode_all(Cursor::new(raw), DEFAULT_ZSTD_LEVEL)
        .map_err(|e| IoError::InvalidHvxSfc(format!("zstd compress failed: {e}")))
}

fn decompress_zstd_bounded(compressed: &[u8], max_bytes: usize) -> Result<Vec<u8>, IoError> {
    let decoder = zstd::stream::read::Decoder::new(Cursor::new(compressed))
        .map_err(|e| IoError::InvalidHvxSfc(format!("zstd decoder init failed: {e}")))?;
    let mut out = Vec::new();
    let mut limited = decoder.take((max_bytes as u64).saturating_add(1));
    limited
        .read_to_end(&mut out)
        .map_err(|e| IoError::InvalidHvxSfc(format!("zstd decompress failed: {e}")))?;
    if out.len() > max_bytes {
        return Err(IoError::InvalidHvxSfc(format!(
            "decompressed payload exceeds safety limit of {max_bytes} bytes"
        )));
    }
    Ok(out)
}

fn compute_tin_aabb(tin: &TinMesh) -> Option<Aabb3> {
    let mut acc: Option<Aabb3> = None;
    for &[x, y, z] in &tin.vertices {
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            continue;
        }
        let p = Vec3::new(x, y, z);
        match &mut acc {
            Some(aabb) => aabb.expand_point(p),
            None => acc = Some(Aabb3::new(p, p)),
        }
    }
    acc
}

fn compute_integer_origin(inputs: &[HvxSfcSurfaceInput]) -> [f64; 3] {
    let mut acc: Option<Aabb3> = None;
    for input in inputs {
        if let Some(aabb) = compute_tin_aabb(&input.tin) {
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

fn encode_surface_payload(
    input: &HvxSfcSurfaceInput,
    origin: [f64; 3],
    imported_at_unix: u64,
) -> Result<Vec<u8>, IoError> {
    let [ox, oy, oz] = origin;

    let meta = HvxSfcSurfaceMeta {
        solid_color: input.solid_color,
        audit_recipe: input.audit_recipe.clone(),
        source_file: input.source_file.clone(),
        source_sha256: input.source_sha256.clone(),
        imported_at_unix: Some(imported_at_unix),
    };

    let meta_json = serde_json::to_vec(&meta).map_err(|e| {
        IoError::InvalidHvxSfc(format!("failed to serialize surface metadata: {e}"))
    })?;
    let meta_len = u32::try_from(meta_json.len()).map_err(|_| {
        IoError::InvalidHvxSfc("surface metadata exceeds u32::MAX bytes".to_string())
    })?;

    let vtx_count = input.tin.vertices.len() as u64;
    let tri_count = input.tin.triangles.len() as u64;
    let brk_count = input.tin.breakline_edges.len() as u64;

    let est_size = 4
        + meta_json.len()
        + 24
        + input.tin.vertices.len() * 24
        + input.tin.triangles.len() * 12
        + input.tin.breakline_edges.len() * 8;
    let mut raw = Vec::with_capacity(est_size);

    write_u32_le(&mut raw, meta_len);
    raw.extend_from_slice(&meta_json);

    write_u64_le(&mut raw, vtx_count);
    for &[x, y, z] in &input.tin.vertices {
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return Err(IoError::InvalidHvxSfc(
                "non-finite vertex coordinate in surface TIN".to_string(),
            ));
        }
        write_f64_le(&mut raw, x - ox);
        write_f64_le(&mut raw, y - oy);
        write_f64_le(&mut raw, z - oz);
    }

    write_u64_le(&mut raw, tri_count);
    for &[a, b, c] in &input.tin.triangles {
        write_u32_le(&mut raw, a);
        write_u32_le(&mut raw, b);
        write_u32_le(&mut raw, c);
    }

    write_u64_le(&mut raw, brk_count);
    for &[u, v] in &input.tin.breakline_edges {
        write_u32_le(&mut raw, u);
        write_u32_le(&mut raw, v);
    }

    Ok(raw)
}

fn decode_surface_payload(
    name: String,
    raw: &[u8],
    origin: [f64; 3],
) -> Result<HvxSfcSurfaceData, IoError> {
    let [ox, oy, oz] = origin;
    let mut pos = 0usize;

    let meta_len = read_u32_le(raw, &mut pos)? as usize;
    let meta_end = pos
        .checked_add(meta_len)
        .ok_or_else(|| IoError::InvalidHvxSfc("metadata length overflow".to_string()))?;
    let meta_slice = raw
        .get(pos..meta_end)
        .ok_or_else(|| IoError::InvalidHvxSfc("truncated surface metadata".to_string()))?;
    pos = meta_end;

    let meta: HvxSfcSurfaceMeta = serde_json::from_slice(meta_slice)
        .map_err(|e| IoError::InvalidHvxSfc(format!("invalid surface metadata JSON: {e}")))?;

    let vtx_count = usize::try_from(read_u64_le(raw, &mut pos)?)
        .map_err(|_| IoError::InvalidHvxSfc("vertex count overflow".to_string()))?;
    let remaining = raw.len().saturating_sub(pos);
    if vtx_count > remaining / 24 {
        return Err(IoError::InvalidHvxSfc(
            "truncated vertex buffer in surface chunk".to_string(),
        ));
    }
    let mut vertices = Vec::with_capacity(vtx_count);
    for _ in 0..vtx_count {
        let x = read_f64_le(raw, &mut pos)? + ox;
        let y = read_f64_le(raw, &mut pos)? + oy;
        let z = read_f64_le(raw, &mut pos)? + oz;
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return Err(IoError::InvalidHvxSfc(
                "non-finite vertex coordinate in surface chunk".to_string(),
            ));
        }
        vertices.push([x, y, z]);
    }

    let tri_count = usize::try_from(read_u64_le(raw, &mut pos)?)
        .map_err(|_| IoError::InvalidHvxSfc("triangle count overflow".to_string()))?;
    let remaining = raw.len().saturating_sub(pos);
    if tri_count > remaining / 12 {
        return Err(IoError::InvalidHvxSfc(
            "truncated triangle buffer in surface chunk".to_string(),
        ));
    }
    let mut triangles = Vec::with_capacity(tri_count);
    for _ in 0..tri_count {
        let a = read_u32_le(raw, &mut pos)?;
        let b = read_u32_le(raw, &mut pos)?;
        let c = read_u32_le(raw, &mut pos)?;
        if (a as usize) >= vtx_count || (b as usize) >= vtx_count || (c as usize) >= vtx_count {
            return Err(IoError::InvalidHvxSfc(
                "triangle vertex index out of bounds in surface chunk".to_string(),
            ));
        }
        triangles.push([a, b, c]);
    }

    let brk_count = usize::try_from(read_u64_le(raw, &mut pos)?)
        .map_err(|_| IoError::InvalidHvxSfc("breakline edge count overflow".to_string()))?;
    let remaining = raw.len().saturating_sub(pos);
    if brk_count > remaining / 8 {
        return Err(IoError::InvalidHvxSfc(
            "truncated breakline buffer in surface chunk".to_string(),
        ));
    }
    let mut breakline_edges = Vec::with_capacity(brk_count);
    for _ in 0..brk_count {
        let u = read_u32_le(raw, &mut pos)?;
        let v = read_u32_le(raw, &mut pos)?;
        if (u as usize) >= vtx_count || (v as usize) >= vtx_count {
            return Err(IoError::InvalidHvxSfc(
                "breakline vertex index out of bounds in surface chunk".to_string(),
            ));
        }
        breakline_edges.push([u, v]);
    }

    let mut tin = TinMesh {
        vertices,
        triangles,
        aabb: Aabb3::new(Vec3::ZERO, Vec3::ZERO),
        breakline_edges,
    };
    tin.recompute_aabb();

    Ok(HvxSfcSurfaceData {
        name,
        tin,
        solid_color: meta.solid_color,
        audit_recipe: meta.audit_recipe,
        source_file: meta.source_file,
        source_sha256: meta.source_sha256,
        imported_at_unix: meta.imported_at_unix,
    })
}

fn assemble_hvxsfc_bytes(
    origin: [f64; 3],
    chunks: Vec<(HvxSfcSurfaceEntry, Vec<u8>)>,
) -> Result<(Vec<u8>, HvxSfcIndex), IoError> {
    let mut body = Vec::new();
    let mut entries = Vec::with_capacity(chunks.len());
    let mut cursor = HVXSFC_HEADER_SIZE as u64;

    for (mut entry, compressed_bytes) in chunks {
        entry.byte_offset = cursor;
        entry.compressed_len = compressed_bytes.len() as u64;
        cursor = cursor
            .checked_add(entry.compressed_len)
            .ok_or_else(|| IoError::InvalidHvxSfc("file size overflow".to_string()))?;
        body.extend_from_slice(&compressed_bytes);
        entries.push(entry);
    }

    let index = HvxSfcIndex {
        schema_version: HVXSFC_SCHEMA_VERSION,
        origin,
        surfaces: entries,
    };

    let toc_json = serde_json::to_vec(&index)
        .map_err(|e| IoError::InvalidHvxSfc(format!("failed to serialize TOC: {e}")))?;
    let toc_compressed = compress_zstd(&toc_json)?;

    let header = HvxSfcHeader {
        schema_version: HVXSFC_SCHEMA_VERSION,
        flags: HVXSFC_FLAG_ZSTD,
        origin,
        toc_offset: cursor,
        toc_len: toc_compressed.len() as u64,
        surface_count: u32::try_from(index.surfaces.len())
            .map_err(|_| IoError::InvalidHvxSfc("surface count exceeds u32::MAX".to_string()))?,
    };

    let mut out = Vec::with_capacity(HVXSFC_HEADER_SIZE + body.len() + toc_compressed.len());
    out.extend_from_slice(&encode_header(&header));
    out.extend_from_slice(&body);
    out.extend_from_slice(&toc_compressed);
    Ok((out, index))
}

fn build_surface_chunk(
    input: &HvxSfcSurfaceInput,
    origin: [f64; 3],
    imported_at_unix: u64,
) -> Result<(HvxSfcSurfaceEntry, Vec<u8>), IoError> {
    let raw = encode_surface_payload(input, origin, imported_at_unix)?;
    let uncompressed_len = raw.len() as u64;
    let compressed = compress_zstd(&raw)?;
    let sha256 = compute_bytes_sha256(&compressed);
    let entry = HvxSfcSurfaceEntry {
        name: input.name.clone(),
        byte_offset: 0,
        compressed_len: compressed.len() as u64,
        uncompressed_len,
        sha256,
        vertex_count: input.tin.vertices.len(),
        triangle_count: input.tin.triangles.len(),
        breakline_count: input.tin.breakline_edges.len(),
        area_2d_m2: input.tin.area_2d(),
        aabb: compute_tin_aabb(&input.tin),
        solid_color: input.solid_color,
        source_file: input.source_file.clone(),
        source_sha256: input.source_sha256.clone(),
        imported_at_unix: Some(imported_at_unix),
    };
    Ok((entry, compressed))
}

fn read_raw_chunk_from_file(
    file: &mut File,
    entry: &HvxSfcSurfaceEntry,
) -> Result<Vec<u8>, IoError> {
    file.seek(SeekFrom::Start(entry.byte_offset))?;
    let len = usize::try_from(entry.compressed_len)
        .map_err(|_| IoError::InvalidHvxSfc("compressed surface length overflow".to_string()))?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

fn unique_surface_name(desired: &str, used: &HashSet<String>) -> String {
    let base = if desired.trim().is_empty() {
        "SURFACE"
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

/// Inspect a `.hvxsfc` file by reading ONLY its 60-byte header and compressed TOC.
///
/// Surface geometry payloads are never decompressed during inspection.
pub fn inspect_hvxsfc_file(path: &Path) -> Result<HvxSfcIndex, IoError> {
    let mut file = File::open(path)?;
    let file_len = file.metadata()?.len();
    let mut header_buf = [0u8; HVXSFC_HEADER_SIZE];
    file.read_exact(&mut header_buf)
        .map_err(|e| IoError::InvalidHvxSfc(format!("failed to read header: {e}")))?;
    let header = decode_header(&header_buf)?;

    let toc_end = header
        .toc_offset
        .checked_add(header.toc_len)
        .ok_or_else(|| IoError::InvalidHvxSfc("TOC offset+len overflow".to_string()))?;
    if header.toc_offset < HVXSFC_HEADER_SIZE as u64 || toc_end > file_len {
        return Err(IoError::InvalidHvxSfc(format!(
            "TOC range {}..{} out of file bounds ({file_len})",
            header.toc_offset, toc_end
        )));
    }

    file.seek(SeekFrom::Start(header.toc_offset))?;
    let toc_len = usize::try_from(header.toc_len)
        .map_err(|_| IoError::InvalidHvxSfc("TOC length overflow".to_string()))?;
    let mut toc_buf = vec![0u8; toc_len];
    file.read_exact(&mut toc_buf)?;

    let toc_bytes = if (header.flags & HVXSFC_FLAG_ZSTD) != 0 {
        decompress_zstd_bounded(&toc_buf, MAX_TOC_DECOMPRESSED_BYTES)?
    } else {
        toc_buf
    };

    let index: HvxSfcIndex = serde_json::from_slice(&toc_bytes)
        .map_err(|e| IoError::InvalidHvxSfc(format!("corrupt TOC JSON: {e}")))?;

    if index.surfaces.len() != header.surface_count as usize {
        return Err(IoError::InvalidHvxSfc(format!(
            "TOC surface count mismatch: header={}, toc={}",
            header.surface_count,
            index.surfaces.len()
        )));
    }
    for entry in &index.surfaces {
        let end = entry
            .byte_offset
            .checked_add(entry.compressed_len)
            .ok_or_else(|| IoError::InvalidHvxSfc("surface byte range overflow".to_string()))?;
        if entry.byte_offset < HVXSFC_HEADER_SIZE as u64 || end > header.toc_offset {
            return Err(IoError::InvalidHvxSfc(format!(
                "surface '{}' byte range {}..{} overlaps header or TOC",
                entry.name, entry.byte_offset, end
            )));
        }
    }

    Ok(index)
}

/// Lazily load and decompress a single baked TIN surface by name from a `.hvxsfc` file.
pub fn read_hvxsfc_surface_by_name(
    path: &Path,
    index: &HvxSfcIndex,
    surface_name: &str,
) -> Result<HvxSfcSurfaceData, IoError> {
    let entry = index
        .surfaces
        .iter()
        .find(|s| s.name == surface_name)
        .ok_or_else(|| {
            IoError::InvalidHvxSfc(format!(
                "surface '{surface_name}' not found in '{}'",
                path.display()
            ))
        })?;

    let mut file = File::open(path)?;
    let compressed = read_raw_chunk_from_file(&mut file, entry)?;
    if !entry.sha256.is_empty() {
        let actual = compute_bytes_sha256(&compressed);
        if actual != entry.sha256 {
            return Err(IoError::InvalidHvxSfc(format!(
                "surface '{}' SHA-256 mismatch (expected {}, got {actual})",
                entry.name, entry.sha256
            )));
        }
    }
    let raw = decompress_zstd_bounded(&compressed, MAX_SURFACE_DECOMPRESSED_BYTES)?;
    if raw.len() as u64 != entry.uncompressed_len {
        return Err(IoError::InvalidHvxSfc(format!(
            "surface '{}' uncompressed length mismatch: expected {}, got {}",
            entry.name,
            entry.uncompressed_len,
            raw.len()
        )));
    }
    decode_surface_payload(entry.name.clone(), &raw, index.origin)
}

/// Write a new `.hvxsfc` container file atomically on disk.
///
/// If `origin` is `None`, an integer-floored origin is automatically computed from the
/// combined bounding box of `surfaces`.
pub fn write_hvxsfc_file(
    path: &Path,
    origin: Option<[f64; 3]>,
    surfaces: &[HvxSfcSurfaceInput],
    safe_opts: &SafeWriteOptions,
) -> Result<(HvxSfcIndex, FileFingerprint), IoError> {
    let resolved_origin = match origin {
        Some(o) => {
            if !o[0].is_finite() || !o[1].is_finite() || !o[2].is_finite() {
                return Err(IoError::InvalidHvxSfc(
                    "origin coordinates must be finite".to_string(),
                ));
            }
            o
        }
        None => compute_integer_origin(surfaces),
    };

    let now = current_unix_seconds();
    let mut used_lower = HashSet::with_capacity(surfaces.len());
    let mut chunks = Vec::with_capacity(surfaces.len());

    for input in surfaces {
        let trimmed = input.name.trim();
        let name = if trimmed.is_empty() {
            "SURFACE".to_string()
        } else {
            trimmed.to_string()
        };
        if !used_lower.insert(name.to_ascii_lowercase()) {
            return Err(IoError::InvalidHvxSfc(format!(
                "duplicate surface name '{name}'"
            )));
        }
        let mut adjusted = input.clone();
        adjusted.name = name;
        chunks.push(build_surface_chunk(&adjusted, resolved_origin, now)?);
    }

    let (bytes, index) = assemble_hvxsfc_bytes(resolved_origin, chunks)?;
    let fp = safe_write_bytes_with_backup(path, &bytes, safe_opts)?;
    Ok((index, fp))
}

/// Insert or update surfaces in an existing or new `.hvxsfc` file.
///
/// Untouched existing surfaces are copied as raw compressed bytes without recompression
/// when the file already exists.
/// Returns `(updated_index, final_surface_names_for_incoming, new_fingerprint)`.
pub fn upsert_surfaces_into_hvxsfc(
    path: &Path,
    incoming: &[HvxSfcSurfaceInput],
    policy: SurfaceConflictPolicy,
    safe_opts: &SafeWriteOptions,
) -> Result<(HvxSfcIndex, Vec<String>, FileFingerprint), IoError> {
    let now = current_unix_seconds();

    let (origin, mut chunks): ([f64; 3], Vec<(HvxSfcSurfaceEntry, Vec<u8>)>) = if path.is_file() {
        let existing_index = inspect_hvxsfc_file(path)?;
        let mut file = File::open(path)?;
        let mut existing_chunks = Vec::with_capacity(existing_index.surfaces.len());
        for entry in existing_index.surfaces {
            let compressed = read_raw_chunk_from_file(&mut file, &entry)?;
            existing_chunks.push((entry, compressed));
        }
        let origin = if existing_chunks.is_empty()
            && existing_index.origin == [0.0, 0.0, 0.0]
            && !incoming.is_empty()
        {
            compute_integer_origin(incoming)
        } else {
            existing_index.origin
        };
        (origin, existing_chunks)
    } else {
        (compute_integer_origin(incoming), Vec::new())
    };

    let mut used_lower: HashSet<String> = chunks
        .iter()
        .map(|(e, _)| e.name.to_ascii_lowercase())
        .collect();
    let mut final_names = Vec::with_capacity(incoming.len());

    for input in incoming {
        let desired_name = if input.name.trim().is_empty() {
            "SURFACE".to_string()
        } else {
            input.name.trim().to_string()
        };
        let desired_lower = desired_name.to_ascii_lowercase();
        let existing_pos = chunks
            .iter()
            .position(|(e, _)| e.name.eq_ignore_ascii_case(&desired_name));

        match (existing_pos, policy) {
            (None, _) => {
                let mut adjusted = input.clone();
                adjusted.name = desired_name.clone();
                let chunk = build_surface_chunk(&adjusted, origin, now)?;
                used_lower.insert(desired_lower);
                chunks.push(chunk);
                final_names.push(desired_name);
            }
            (Some(_), SurfaceConflictPolicy::AutoRename) => {
                let unique = unique_surface_name(&desired_name, &used_lower);
                let mut adjusted = input.clone();
                adjusted.name = unique.clone();
                let chunk = build_surface_chunk(&adjusted, origin, now)?;
                used_lower.insert(unique.to_ascii_lowercase());
                chunks.push(chunk);
                final_names.push(unique);
            }
            (Some(pos), SurfaceConflictPolicy::Overwrite) => {
                let mut adjusted = input.clone();
                adjusted.name = chunks[pos].0.name.clone();
                let chunk = build_surface_chunk(&adjusted, origin, now)?;
                let kept_name = chunk.0.name.clone();
                chunks[pos] = chunk;
                final_names.push(kept_name);
            }
        }
    }

    let (bytes, index) = assemble_hvxsfc_bytes(origin, chunks)?;
    let fp = safe_write_bytes_with_backup(path, &bytes, safe_opts)?;
    Ok((index, final_names, fp))
}

fn origins_bit_exact(a: [f64; 3], b: [f64; 3]) -> bool {
    a[0].to_bits() == b[0].to_bits()
        && a[1].to_bits() == b[1].to_bits()
        && a[2].to_bits() == b[2].to_bits()
}

fn verify_surface_chunk_integrity(
    entry: &HvxSfcSurfaceEntry,
    compressed: &[u8],
) -> Result<(), IoError> {
    if !entry.sha256.is_empty() {
        let actual = compute_bytes_sha256(compressed);
        if actual != entry.sha256 {
            return Err(IoError::InvalidHvxSfc(format!(
                "surface '{}' SHA-256 mismatch (expected {}, got {actual})",
                entry.name, entry.sha256
            )));
        }
    }
    Ok(())
}

/// Create an empty `.hvxsfc` container file atomically on disk.
pub fn create_empty_hvxsfc_file(
    path: &Path,
    origin: [f64; 3],
    safe_opts: &SafeWriteOptions,
) -> Result<(HvxSfcIndex, FileFingerprint), IoError> {
    if !origin[0].is_finite() || !origin[1].is_finite() || !origin[2].is_finite() {
        return Err(IoError::InvalidHvxSfc(
            "origin coordinates must be finite".to_string(),
        ));
    }
    let (bytes, index) = assemble_hvxsfc_bytes(origin, Vec::new())?;
    let fp = safe_write_bytes_with_backup(path, &bytes, safe_opts)?;
    Ok((index, fp))
}

/// Extract a surface's container origin, TOC entry, and raw compressed chunk directly from disk
/// without decompressing or re-encoding geometry.
pub fn extract_raw_surface(
    path: &Path,
    entry_name: &str,
) -> Result<([f64; 3], HvxSfcSurfaceEntry, Vec<u8>), IoError> {
    let index = inspect_hvxsfc_file(path)?;
    let entry = index
        .surfaces
        .iter()
        .find(|s| s.name == entry_name)
        .ok_or_else(|| {
            IoError::InvalidHvxSfc(format!(
                "surface '{entry_name}' not found in '{}'",
                path.display()
            ))
        })?;
    let mut file = File::open(path)?;
    let compressed = read_raw_chunk_from_file(&mut file, entry)?;
    verify_surface_chunk_integrity(entry, &compressed)?;
    Ok((index.origin, entry.clone(), compressed))
}

/// Insert a previously extracted raw compressed surface chunk into a `.hvxsfc` container.
///
/// When the target container's `origin` is bit-exact identical to `source_origin`, the compressed
/// bytes are passed straight through without decode/re-encode. Otherwise, the chunk is safely
/// decoded using `source_origin` and re-encoded against the target container's `origin` so UTM
/// coordinates never drift.
pub fn insert_raw_surface(
    path: &Path,
    source_origin: [f64; 3],
    entry: HvxSfcSurfaceEntry,
    compressed_payload: Vec<u8>,
    policy: SurfaceConflictPolicy,
    safe_opts: &SafeWriteOptions,
) -> Result<(HvxSfcIndex, String, FileFingerprint), IoError> {
    if !source_origin[0].is_finite()
        || !source_origin[1].is_finite()
        || !source_origin[2].is_finite()
    {
        return Err(IoError::InvalidHvxSfc(
            "source origin coordinates must be finite".to_string(),
        ));
    }
    verify_surface_chunk_integrity(&entry, &compressed_payload)?;

    let (target_origin, mut chunks): ([f64; 3], Vec<(HvxSfcSurfaceEntry, Vec<u8>)>) =
        if path.is_file() {
            let existing_index = inspect_hvxsfc_file(path)?;
            let mut file = File::open(path)?;
            let mut existing_chunks = Vec::with_capacity(existing_index.surfaces.len());
            for existing_entry in existing_index.surfaces {
                let compressed = read_raw_chunk_from_file(&mut file, &existing_entry)?;
                existing_chunks.push((existing_entry, compressed));
            }
            (existing_index.origin, existing_chunks)
        } else {
            (source_origin, Vec::new())
        };

    let used_lower: HashSet<String> = chunks
        .iter()
        .map(|(e, _)| e.name.to_ascii_lowercase())
        .collect();

    let desired_name = if entry.name.trim().is_empty() {
        "SURFACE".to_string()
    } else {
        entry.name.trim().to_string()
    };
    let existing_pos = chunks
        .iter()
        .position(|(e, _)| e.name.eq_ignore_ascii_case(&desired_name));

    let build_for_target =
        |final_name: String, payload: Vec<u8>| -> Result<(HvxSfcSurfaceEntry, Vec<u8>), IoError> {
            if origins_bit_exact(target_origin, source_origin) {
                let mut passthrough_entry = entry.clone();
                passthrough_entry.name = final_name;
                passthrough_entry.byte_offset = 0;
                passthrough_entry.compressed_len = payload.len() as u64;
                if passthrough_entry.sha256.is_empty() {
                    passthrough_entry.sha256 = compute_bytes_sha256(&payload);
                }
                Ok((passthrough_entry, payload))
            } else {
                let raw = decompress_zstd_bounded(&payload, MAX_SURFACE_DECOMPRESSED_BYTES)?;
                if raw.len() as u64 != entry.uncompressed_len {
                    return Err(IoError::InvalidHvxSfc(format!(
                        "surface '{}' uncompressed length mismatch: expected {}, got {}",
                        entry.name,
                        entry.uncompressed_len,
                        raw.len()
                    )));
                }
                let decoded = decode_surface_payload(final_name.clone(), &raw, source_origin)?;
                let input = HvxSfcSurfaceInput {
                    name: final_name,
                    tin: decoded.tin,
                    solid_color: decoded.solid_color,
                    audit_recipe: decoded.audit_recipe,
                    source_file: decoded.source_file,
                    source_sha256: decoded.source_sha256,
                };
                let imported_at = decoded
                    .imported_at_unix
                    .or(entry.imported_at_unix)
                    .unwrap_or_else(current_unix_seconds);
                build_surface_chunk(&input, target_origin, imported_at)
            }
        };

    let final_name = match (existing_pos, policy) {
        (None, _) => {
            let chunk = build_for_target(desired_name.clone(), compressed_payload)?;
            chunks.push(chunk);
            desired_name
        }
        (Some(_), SurfaceConflictPolicy::AutoRename) => {
            let unique = unique_surface_name(&desired_name, &used_lower);
            let chunk = build_for_target(unique.clone(), compressed_payload)?;
            chunks.push(chunk);
            unique
        }
        (Some(pos), SurfaceConflictPolicy::Overwrite) => {
            let kept_name = chunks[pos].0.name.clone();
            let chunk = build_for_target(kept_name.clone(), compressed_payload)?;
            chunks[pos] = chunk;
            kept_name
        }
    };

    let (bytes, index) = assemble_hvxsfc_bytes(target_origin, chunks)?;
    let fp = safe_write_bytes_with_backup(path, &bytes, safe_opts)?;
    Ok((index, final_name, fp))
}

/// Remove a surface by name from a `.hvxsfc` file without recompressing remaining surfaces.
pub fn delete_surface_from_hvxsfc(
    path: &Path,
    surface_name: &str,
    safe_opts: &SafeWriteOptions,
) -> Result<(HvxSfcIndex, FileFingerprint), IoError> {
    let existing_index = inspect_hvxsfc_file(path)?;
    let mut file = File::open(path)?;
    let mut kept = Vec::with_capacity(existing_index.surfaces.len());
    let mut removed = false;
    for entry in existing_index.surfaces {
        if entry.name == surface_name {
            removed = true;
            continue;
        }
        let compressed = read_raw_chunk_from_file(&mut file, &entry)?;
        kept.push((entry, compressed));
    }
    drop(file);
    if !removed {
        return Err(IoError::InvalidHvxSfc(format!(
            "surface '{surface_name}' not found in '{}'",
            path.display()
        )));
    }
    let (bytes, index) = assemble_hvxsfc_bytes(existing_index.origin, kept)?;
    let fp = safe_write_bytes_with_backup(path, &bytes, safe_opts)?;
    Ok((index, fp))
}

/// Rename a surface inside a `.hvxsfc` file without recompressing any surface payload.
pub fn rename_surface_in_hvxsfc(
    path: &Path,
    old_name: &str,
    new_name: &str,
    safe_opts: &SafeWriteOptions,
) -> Result<(HvxSfcIndex, FileFingerprint), IoError> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Err(IoError::InvalidHvxSfc(
            "new surface name cannot be empty".to_string(),
        ));
    }
    let existing_index = inspect_hvxsfc_file(path)?;
    if existing_index
        .surfaces
        .iter()
        .any(|s| s.name != old_name && s.name.eq_ignore_ascii_case(trimmed))
    {
        return Err(IoError::InvalidHvxSfc(format!(
            "surface '{trimmed}' already exists in '{}'",
            path.display()
        )));
    }

    let mut file = File::open(path)?;
    let mut chunks = Vec::with_capacity(existing_index.surfaces.len());
    let mut renamed = false;
    for mut entry in existing_index.surfaces {
        let compressed = read_raw_chunk_from_file(&mut file, &entry)?;
        if entry.name == old_name {
            entry.name = trimmed.to_string();
            renamed = true;
        }
        chunks.push((entry, compressed));
    }
    drop(file);
    if !renamed {
        return Err(IoError::InvalidHvxSfc(format!(
            "surface '{old_name}' not found in '{}'",
            path.display()
        )));
    }
    let (bytes, index) = assemble_hvxsfc_bytes(existing_index.origin, chunks)?;
    let fp = safe_write_bytes_with_backup(path, &bytes, safe_opts)?;
    Ok((index, fp))
}
