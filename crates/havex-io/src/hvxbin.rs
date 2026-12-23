//! Binary geometry persistence format (`.hvxbin`) with `zstd` compression (PRD 7.2, `DEC-010`).
//!
//! Layout (all multi-byte integers and IEEE-754 `f64` values are little-endian):
//! - Uncompressed fixed header (73 bytes):
//!   - `magic: [u8; 8]` = `b"HVXGEOM\0"`
//!   - `schema_version: u32` = `1`
//!   - `geometry_kind: u8` (`0 = TinMesh`, `1 = PointCloud`, `2 = StringSet`, `3 = BoundaryPolygon`)
//!   - `flags: u32` (bit 0: `zstd` compressed payload, bit 1: has breaklines, bit 2: has part offsets)
//!   - `origin_offset: [f64; 3]`
//!   - `vertex_count: u64`
//!   - `index_count: u64` (triangle triplets `[u32; 3]`)
//!   - `breakline_count: u64` (edge pairs `[u32; 2]`)
//!   - `part_count: u64` (prefix-sum `part_offsets` `u32` entries)
//! - Payload (`zstd`-compressed when `FLAG_ZSTD_COMPRESSED` is set):
//!   - `vertices`: `vertex_count` × `[f64; 3]` stored relative to `origin_offset`
//!   - `indices`: `index_count` × `[u32; 3]`
//!   - `part_offsets`: `part_count` × `u32`
//!   - `breaklines`: `breakline_count` × `[u32; 2]`

use crate::error::IoError;
use havex_geom::{Aabb3, BoundaryPolygon, PointCloud, Polyline3D, StringSet, TinMesh, Vec2, Vec3};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

/// Magic header bytes for `.hvxbin` files.
pub const HVXBIN_MAGIC: [u8; 8] = *b"HVXGEOM\0";
/// Current `.hvxbin` schema version.
pub const HVXBIN_SCHEMA_VERSION: u32 = 1;
/// Fixed uncompressed header size in bytes.
pub const HVXBIN_HEADER_SIZE: usize = 8 + 4 + 1 + 4 + 24 + 8 * 4;
/// Default `zstd` compression level (fast + strong ratio for geometry buffers).
pub const DEFAULT_ZSTD_LEVEL: i32 = 3;

/// Flag bit 0: payload is compressed with `zstd`.
pub const FLAG_ZSTD_COMPRESSED: u32 = 1 << 0;
/// Flag bit 1: payload contains breakline edges (`[u32; 2]`).
pub const FLAG_HAS_BREAKLINES: u32 = 1 << 1;
/// Flag bit 2: payload contains `part_offsets` (`u32`).
pub const FLAG_HAS_PART_OFFSETS: u32 = 1 << 2;

const KNOWN_FLAGS_MASK: u32 = FLAG_ZSTD_COMPRESSED | FLAG_HAS_BREAKLINES | FLAG_HAS_PART_OFFSETS;

/// Discriminant stored in `.hvxbin` header `geometry_kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum HvxGeometryKind {
    TinMesh = 0,
    PointCloud = 1,
    StringSet = 2,
    BoundaryPolygon = 3,
}

impl HvxGeometryKind {
    pub fn from_u8(raw: u8) -> Result<Self, IoError> {
        match raw {
            0 => Ok(Self::TinMesh),
            1 => Ok(Self::PointCloud),
            2 => Ok(Self::StringSet),
            3 => Ok(Self::BoundaryPolygon),
            other => Err(IoError::InvalidHvxBin(format!(
                "unknown geometry_kind value: {other}"
            ))),
        }
    }
}

/// Decoded `.hvxbin` header metadata.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HvxBinHeader {
    pub schema_version: u32,
    pub geometry_kind: HvxGeometryKind,
    pub flags: u32,
    pub origin_offset: [f64; 3],
    pub vertex_count: u64,
    pub index_count: u64,
    pub breakline_count: u64,
    pub part_count: u64,
}

/// Geometry payload variants supported by `.hvxbin` v1.
#[derive(Debug, Clone, PartialEq)]
pub enum HvxGeometry {
    TinMesh(TinMesh),
    PointCloud(PointCloud),
    StringSet(StringSet),
    BoundaryPolygon(BoundaryPolygon),
}

impl HvxGeometry {
    pub fn kind(&self) -> HvxGeometryKind {
        match self {
            Self::TinMesh(_) => HvxGeometryKind::TinMesh,
            Self::PointCloud(_) => HvxGeometryKind::PointCloud,
            Self::StringSet(_) => HvxGeometryKind::StringSet,
            Self::BoundaryPolygon(_) => HvxGeometryKind::BoundaryPolygon,
        }
    }
}

/// Full decoded `.hvxbin` record including its header and reconstructed world-space geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct HvxBinData {
    pub header: HvxBinHeader,
    pub geometry: HvxGeometry,
}

/// Write geometry to a `.hvxbin` file on disk using default `zstd` compression.
pub fn write_hvxbin_file(path: &Path, geometry: &HvxGeometry) -> Result<HvxBinHeader, IoError> {
    write_hvxbin_file_with_options(path, geometry, None, DEFAULT_ZSTD_LEVEL)
}

/// Write geometry to a `.hvxbin` file on disk atomically with optional explicit `origin_offset`
/// and `zstd` level (sibling temp file + `sync_all` + rename).
pub fn write_hvxbin_file_with_options(
    path: &Path,
    geometry: &HvxGeometry,
    origin_offset: Option<[f64; 3]>,
    zstd_level: i32,
) -> Result<HvxBinHeader, IoError> {
    let tmp = crate::safe_write::build_sibling_temp_path(path);
    let write_res = (|| -> Result<HvxBinHeader, IoError> {
        let file = File::create(&tmp)?;
        let mut writer = BufWriter::new(file);
        let header = write_hvxbin_writer(&mut writer, geometry, origin_offset, zstd_level)?;
        writer.flush()?;
        let inner = writer
            .into_inner()
            .map_err(|e| IoError::Io(e.into_error()))?;
        inner.sync_all()?;
        Ok(header)
    })();

    let header = match write_res {
        Ok(h) => h,
        Err(err) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
    };
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(IoError::Io(err));
    }
    Ok(header)
}

/// Write geometry to any `Write` sink in `.hvxbin` format.
pub fn write_hvxbin_writer<W: Write>(
    writer: &mut W,
    geometry: &HvxGeometry,
    explicit_origin: Option<[f64; 3]>,
    zstd_level: i32,
) -> Result<HvxBinHeader, IoError> {
    let encoded = encode_geometry_buffers(geometry, explicit_origin)?;
    let header = encoded.header;

    write_header(writer, &header)?;

    let raw_payload = build_raw_payload(
        &encoded.relative_vertices,
        &encoded.indices,
        &encoded.part_offsets,
        &encoded.breaklines,
    )?;

    let compressed = zstd::bulk::compress(&raw_payload, zstd_level)
        .map_err(|e| IoError::InvalidHvxBin(format!("zstd compression failed: {e}")))?;
    writer.write_all(&compressed)?;

    Ok(header)
}

/// Read and validate a `.hvxbin` file from disk.
pub fn read_hvxbin_file(path: &Path) -> Result<HvxBinData, IoError> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    read_hvxbin_reader(&mut reader)
}

/// Read and validate `.hvxbin` bytes from any `Read` source.
pub fn read_hvxbin_reader<R: Read>(reader: &mut R) -> Result<HvxBinData, IoError> {
    let header = read_header(reader)?;
    let expected_payload_len = compute_expected_payload_len(&header)?;

    let payload = if (header.flags & FLAG_ZSTD_COMPRESSED) != 0 {
        decompress_zstd_exact(reader, expected_payload_len)?
    } else {
        read_uncompressed_exact(reader, expected_payload_len)?
    };

    let geometry = decode_geometry_from_payload(&header, &payload)?;
    Ok(HvxBinData { header, geometry })
}

struct EncodedBuffers {
    header: HvxBinHeader,
    relative_vertices: Vec<[f64; 3]>,
    indices: Vec<[u32; 3]>,
    part_offsets: Vec<u32>,
    breaklines: Vec<[u32; 2]>,
}

fn compute_auto_origin<I>(points: I) -> Result<[f64; 3], IoError>
where
    I: IntoIterator<Item = [f64; 3]>,
{
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut min_z = f64::INFINITY;
    let mut has_any = false;

    for p in points {
        if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
            return Err(IoError::InvalidHvxBin(
                "cannot encode non-finite vertex coordinate".to_string(),
            ));
        }
        has_any = true;
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        min_z = min_z.min(p[2]);
    }

    if !has_any {
        return Ok([0.0, 0.0, 0.0]);
    }

    // Integer-floored minimum keeps offsets small and preserves Sterbenz exactness on UTM coordinates.
    Ok([min_x.floor(), min_y.floor(), min_z.floor()])
}

fn validate_origin(origin: [f64; 3]) -> Result<[f64; 3], IoError> {
    if !origin[0].is_finite() || !origin[1].is_finite() || !origin[2].is_finite() {
        return Err(IoError::InvalidHvxBin(
            "origin_offset must contain finite f64 values".to_string(),
        ));
    }
    Ok(origin)
}

fn shift_to_relative(pt: [f64; 3], origin: [f64; 3]) -> Result<[f64; 3], IoError> {
    if !pt[0].is_finite() || !pt[1].is_finite() || !pt[2].is_finite() {
        return Err(IoError::InvalidHvxBin(
            "cannot encode non-finite vertex coordinate".to_string(),
        ));
    }
    Ok([pt[0] - origin[0], pt[1] - origin[1], pt[2] - origin[2]])
}

fn encode_geometry_buffers(
    geometry: &HvxGeometry,
    explicit_origin: Option<[f64; 3]>,
) -> Result<EncodedBuffers, IoError> {
    match geometry {
        HvxGeometry::TinMesh(mesh) => {
            let origin = match explicit_origin {
                Some(o) => validate_origin(o)?,
                None => compute_auto_origin(mesh.vertices.iter().copied())?,
            };
            let v_count = mesh.vertices.len();
            let mut relative_vertices = Vec::with_capacity(v_count);
            for &v in &mesh.vertices {
                relative_vertices.push(shift_to_relative(v, origin)?);
            }
            for &[a, b, c] in &mesh.triangles {
                if (a as usize) >= v_count || (b as usize) >= v_count || (c as usize) >= v_count {
                    return Err(IoError::InvalidHvxBin(
                        "triangle vertex index out of bounds".to_string(),
                    ));
                }
            }
            for &[u, v] in &mesh.breakline_edges {
                if (u as usize) >= v_count || (v as usize) >= v_count {
                    return Err(IoError::InvalidHvxBin(
                        "breakline vertex index out of bounds".to_string(),
                    ));
                }
            }

            let mut flags = FLAG_ZSTD_COMPRESSED;
            if !mesh.breakline_edges.is_empty() {
                flags |= FLAG_HAS_BREAKLINES;
            }

            let header = HvxBinHeader {
                schema_version: HVXBIN_SCHEMA_VERSION,
                geometry_kind: HvxGeometryKind::TinMesh,
                flags,
                origin_offset: origin,
                vertex_count: relative_vertices.len() as u64,
                index_count: mesh.triangles.len() as u64,
                breakline_count: mesh.breakline_edges.len() as u64,
                part_count: 0,
            };

            Ok(EncodedBuffers {
                header,
                relative_vertices,
                indices: mesh.triangles.clone(),
                part_offsets: Vec::new(),
                breaklines: mesh.breakline_edges.clone(),
            })
        }
        HvxGeometry::PointCloud(cloud) => {
            let origin = match explicit_origin {
                Some(o) => validate_origin(o)?,
                None => compute_auto_origin(cloud.points.iter().map(|p| p.to_array()))?,
            };
            let mut relative_vertices = Vec::with_capacity(cloud.points.len());
            for p in &cloud.points {
                relative_vertices.push(shift_to_relative(p.to_array(), origin)?);
            }
            let header = HvxBinHeader {
                schema_version: HVXBIN_SCHEMA_VERSION,
                geometry_kind: HvxGeometryKind::PointCloud,
                flags: FLAG_ZSTD_COMPRESSED,
                origin_offset: origin,
                vertex_count: relative_vertices.len() as u64,
                index_count: 0,
                breakline_count: 0,
                part_count: 0,
            };
            Ok(EncodedBuffers {
                header,
                relative_vertices,
                indices: Vec::new(),
                part_offsets: Vec::new(),
                breaklines: Vec::new(),
            })
        }
        HvxGeometry::StringSet(strings) => {
            let origin = match explicit_origin {
                Some(o) => validate_origin(o)?,
                None => compute_auto_origin(
                    strings
                        .polylines
                        .iter()
                        .flat_map(|pl| pl.vertices.iter().map(|v| v.to_array())),
                )?,
            };

            let total_vertices = strings.total_vertices();
            let mut relative_vertices = Vec::with_capacity(total_vertices);
            let mut part_offsets = Vec::new();

            if !strings.polylines.is_empty() {
                part_offsets.reserve(strings.polylines.len() + 1);
                part_offsets.push(0u32);
                for pl in &strings.polylines {
                    for v in &pl.vertices {
                        relative_vertices.push(shift_to_relative(v.to_array(), origin)?);
                    }
                    let offset = u32::try_from(relative_vertices.len()).map_err(|_| {
                        IoError::InvalidHvxBin("StringSet vertex count exceeds u32::MAX".into())
                    })?;
                    part_offsets.push(offset);
                }
            }

            let mut flags = FLAG_ZSTD_COMPRESSED;
            if !part_offsets.is_empty() {
                flags |= FLAG_HAS_PART_OFFSETS;
            }

            let header = HvxBinHeader {
                schema_version: HVXBIN_SCHEMA_VERSION,
                geometry_kind: HvxGeometryKind::StringSet,
                flags,
                origin_offset: origin,
                vertex_count: relative_vertices.len() as u64,
                index_count: 0,
                breakline_count: 0,
                part_count: part_offsets.len() as u64,
            };

            Ok(EncodedBuffers {
                header,
                relative_vertices,
                indices: Vec::new(),
                part_offsets,
                breaklines: Vec::new(),
            })
        }
        HvxGeometry::BoundaryPolygon(poly) => {
            let origin = match explicit_origin {
                Some(o) => validate_origin(o)?,
                None => {
                    let iter = poly
                        .exterior
                        .iter()
                        .chain(poly.holes.iter().flat_map(|h| h.iter()))
                        .map(|p| [p.x, p.y, 0.0]);
                    compute_auto_origin(iter)?
                }
            };

            let mut relative_vertices = Vec::new();
            let mut part_offsets = Vec::new();

            if !poly.exterior.is_empty() || !poly.holes.is_empty() {
                part_offsets.reserve(1 + poly.holes.len() + 1);
                part_offsets.push(0u32);

                for p in &poly.exterior {
                    relative_vertices.push(shift_to_relative([p.x, p.y, 0.0], origin)?);
                }
                let ext_end = u32::try_from(relative_vertices.len()).map_err(|_| {
                    IoError::InvalidHvxBin("BoundaryPolygon vertex count exceeds u32::MAX".into())
                })?;
                part_offsets.push(ext_end);

                for hole in &poly.holes {
                    for p in hole {
                        relative_vertices.push(shift_to_relative([p.x, p.y, 0.0], origin)?);
                    }
                    let hole_end = u32::try_from(relative_vertices.len()).map_err(|_| {
                        IoError::InvalidHvxBin(
                            "BoundaryPolygon vertex count exceeds u32::MAX".into(),
                        )
                    })?;
                    part_offsets.push(hole_end);
                }
            }

            let mut flags = FLAG_ZSTD_COMPRESSED;
            if !part_offsets.is_empty() {
                flags |= FLAG_HAS_PART_OFFSETS;
            }

            let header = HvxBinHeader {
                schema_version: HVXBIN_SCHEMA_VERSION,
                geometry_kind: HvxGeometryKind::BoundaryPolygon,
                flags,
                origin_offset: origin,
                vertex_count: relative_vertices.len() as u64,
                index_count: 0,
                breakline_count: 0,
                part_count: part_offsets.len() as u64,
            };

            Ok(EncodedBuffers {
                header,
                relative_vertices,
                indices: Vec::new(),
                part_offsets,
                breaklines: Vec::new(),
            })
        }
    }
}

fn write_header<W: Write>(writer: &mut W, header: &HvxBinHeader) -> Result<(), IoError> {
    let mut buf = [0u8; HVXBIN_HEADER_SIZE];
    buf[0..8].copy_from_slice(&HVXBIN_MAGIC);
    buf[8..12].copy_from_slice(&header.schema_version.to_le_bytes());
    buf[12] = header.geometry_kind as u8;
    buf[13..17].copy_from_slice(&header.flags.to_le_bytes());
    buf[17..25].copy_from_slice(&header.origin_offset[0].to_le_bytes());
    buf[25..33].copy_from_slice(&header.origin_offset[1].to_le_bytes());
    buf[33..41].copy_from_slice(&header.origin_offset[2].to_le_bytes());
    buf[41..49].copy_from_slice(&header.vertex_count.to_le_bytes());
    buf[49..57].copy_from_slice(&header.index_count.to_le_bytes());
    buf[57..65].copy_from_slice(&header.breakline_count.to_le_bytes());
    buf[65..73].copy_from_slice(&header.part_count.to_le_bytes());
    writer.write_all(&buf)?;
    Ok(())
}

fn read_header<R: Read>(reader: &mut R) -> Result<HvxBinHeader, IoError> {
    let mut buf = [0u8; HVXBIN_HEADER_SIZE];
    reader
        .read_exact(&mut buf)
        .map_err(|_| IoError::InvalidHvxBin("truncated header (expected 73 bytes)".to_string()))?;

    if buf[0..8] != HVXBIN_MAGIC {
        return Err(IoError::InvalidHvxBin(
            "invalid magic header (expected HVXGEOM\\0)".to_string(),
        ));
    }

    let schema_version = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);
    if schema_version != HVXBIN_SCHEMA_VERSION {
        return Err(IoError::UnsupportedSchemaVersion {
            context: "hvxbin",
            found: schema_version,
            supported: HVXBIN_SCHEMA_VERSION,
        });
    }

    let geometry_kind = HvxGeometryKind::from_u8(buf[12])?;
    let flags = u32::from_le_bytes([buf[13], buf[14], buf[15], buf[16]]);
    if (flags & !KNOWN_FLAGS_MASK) != 0 {
        return Err(IoError::InvalidHvxBin(format!(
            "unknown header flags: 0x{flags:08x}"
        )));
    }

    let origin_offset = [
        f64::from_le_bytes([
            buf[17], buf[18], buf[19], buf[20], buf[21], buf[22], buf[23], buf[24],
        ]),
        f64::from_le_bytes([
            buf[25], buf[26], buf[27], buf[28], buf[29], buf[30], buf[31], buf[32],
        ]),
        f64::from_le_bytes([
            buf[33], buf[34], buf[35], buf[36], buf[37], buf[38], buf[39], buf[40],
        ]),
    ];
    validate_origin(origin_offset)?;

    let vertex_count = u64::from_le_bytes([
        buf[41], buf[42], buf[43], buf[44], buf[45], buf[46], buf[47], buf[48],
    ]);
    let index_count = u64::from_le_bytes([
        buf[49], buf[50], buf[51], buf[52], buf[53], buf[54], buf[55], buf[56],
    ]);
    let breakline_count = u64::from_le_bytes([
        buf[57], buf[58], buf[59], buf[60], buf[61], buf[62], buf[63], buf[64],
    ]);
    let part_count = u64::from_le_bytes([
        buf[65], buf[66], buf[67], buf[68], buf[69], buf[70], buf[71], buf[72],
    ]);

    validate_header_invariants(
        geometry_kind,
        flags,
        vertex_count,
        index_count,
        breakline_count,
        part_count,
    )?;

    Ok(HvxBinHeader {
        schema_version,
        geometry_kind,
        flags,
        origin_offset,
        vertex_count,
        index_count,
        breakline_count,
        part_count,
    })
}

fn validate_header_invariants(
    kind: HvxGeometryKind,
    flags: u32,
    vertex_count: u64,
    index_count: u64,
    breakline_count: u64,
    part_count: u64,
) -> Result<(), IoError> {
    if breakline_count > 0 && (flags & FLAG_HAS_BREAKLINES) == 0 {
        return Err(IoError::InvalidHvxBin(
            "breakline_count > 0 without FLAG_HAS_BREAKLINES".to_string(),
        ));
    }
    if part_count > 0 && (flags & FLAG_HAS_PART_OFFSETS) == 0 {
        return Err(IoError::InvalidHvxBin(
            "part_count > 0 without FLAG_HAS_PART_OFFSETS".to_string(),
        ));
    }

    match kind {
        HvxGeometryKind::TinMesh => {
            if part_count != 0 {
                return Err(IoError::InvalidHvxBin(
                    "TinMesh must not have part_offsets".to_string(),
                ));
            }
        }
        HvxGeometryKind::PointCloud => {
            if index_count != 0 || breakline_count != 0 || part_count != 0 {
                return Err(IoError::InvalidHvxBin(
                    "PointCloud must have zero indices, breaklines, and part_offsets".to_string(),
                ));
            }
        }
        HvxGeometryKind::StringSet | HvxGeometryKind::BoundaryPolygon => {
            if index_count != 0 || breakline_count != 0 {
                return Err(IoError::InvalidHvxBin(
                    "StringSet/BoundaryPolygon must have zero indices and breaklines".to_string(),
                ));
            }
            if part_count == 1 || (part_count == 0 && vertex_count > 0) {
                return Err(IoError::InvalidHvxBin(format!(
                    "invalid part_count ({part_count}) for vertex_count ({vertex_count})"
                )));
            }
        }
    }
    Ok(())
}

fn compute_expected_payload_len(header: &HvxBinHeader) -> Result<usize, IoError> {
    let v_bytes = header
        .vertex_count
        .checked_mul(24)
        .ok_or_else(|| IoError::InvalidHvxBin("vertex byte size overflow".to_string()))?;
    let i_bytes = header
        .index_count
        .checked_mul(12)
        .ok_or_else(|| IoError::InvalidHvxBin("index byte size overflow".to_string()))?;
    let p_bytes = header
        .part_count
        .checked_mul(4)
        .ok_or_else(|| IoError::InvalidHvxBin("part_offsets byte size overflow".to_string()))?;
    let b_bytes = header
        .breakline_count
        .checked_mul(8)
        .ok_or_else(|| IoError::InvalidHvxBin("breaklines byte size overflow".to_string()))?;

    let total = v_bytes
        .checked_add(i_bytes)
        .and_then(|x| x.checked_add(p_bytes))
        .and_then(|x| x.checked_add(b_bytes))
        .ok_or_else(|| IoError::InvalidHvxBin("total payload byte size overflow".to_string()))?;

    const MAX_HVXBIN_PAYLOAD_BYTES: u64 = 512 * 1024 * 1024;
    if total > MAX_HVXBIN_PAYLOAD_BYTES {
        return Err(IoError::InvalidHvxBin(format!(
            "payload size ({total} bytes) exceeds maximum allowed ({MAX_HVXBIN_PAYLOAD_BYTES} bytes)"
        )));
    }

    usize::try_from(total)
        .map_err(|_| IoError::InvalidHvxBin("payload size exceeds platform usize".to_string()))
}

fn build_raw_payload(
    relative_vertices: &[[f64; 3]],
    indices: &[[u32; 3]],
    part_offsets: &[u32],
    breaklines: &[[u32; 2]],
) -> Result<Vec<u8>, IoError> {
    let total_len = relative_vertices
        .len()
        .checked_mul(24)
        .and_then(|a| indices.len().checked_mul(12).and_then(|b| a.checked_add(b)))
        .and_then(|a| {
            part_offsets
                .len()
                .checked_mul(4)
                .and_then(|b| a.checked_add(b))
        })
        .and_then(|a| {
            breaklines
                .len()
                .checked_mul(8)
                .and_then(|b| a.checked_add(b))
        })
        .ok_or_else(|| IoError::InvalidHvxBin("payload size overflow".to_string()))?;

    let mut out = Vec::with_capacity(total_len);
    for v in relative_vertices {
        out.extend_from_slice(&v[0].to_le_bytes());
        out.extend_from_slice(&v[1].to_le_bytes());
        out.extend_from_slice(&v[2].to_le_bytes());
    }
    for tri in indices {
        out.extend_from_slice(&tri[0].to_le_bytes());
        out.extend_from_slice(&tri[1].to_le_bytes());
        out.extend_from_slice(&tri[2].to_le_bytes());
    }
    for &off in part_offsets {
        out.extend_from_slice(&off.to_le_bytes());
    }
    for edge in breaklines {
        out.extend_from_slice(&edge[0].to_le_bytes());
        out.extend_from_slice(&edge[1].to_le_bytes());
    }
    Ok(out)
}

fn decompress_zstd_exact<R: Read>(reader: &mut R, expected_len: usize) -> Result<Vec<u8>, IoError> {
    let mut decoder = zstd::stream::read::Decoder::new(reader)
        .map_err(|e| IoError::InvalidHvxBin(format!("zstd decoder init failed: {e}")))?;

    let limit = (expected_len as u64).saturating_add(1);
    let mut decompressed = Vec::with_capacity(expected_len.min(16 * 1024 * 1024));
    decoder
        .by_ref()
        .take(limit)
        .read_to_end(&mut decompressed)
        .map_err(|e| IoError::InvalidHvxBin(format!("corrupt zstd payload: {e}")))?;

    if decompressed.len() != expected_len {
        return Err(IoError::InvalidHvxBin(format!(
            "decompressed payload size mismatch: expected {expected_len} bytes, got {} bytes",
            decompressed.len()
        )));
    }
    Ok(decompressed)
}

fn read_uncompressed_exact<R: Read>(
    reader: &mut R,
    expected_len: usize,
) -> Result<Vec<u8>, IoError> {
    let limit = (expected_len as u64).saturating_add(1);
    let mut buf = Vec::with_capacity(expected_len.min(16 * 1024 * 1024));
    reader
        .take(limit)
        .read_to_end(&mut buf)
        .map_err(|e| IoError::InvalidHvxBin(format!("failed reading raw payload: {e}")))?;
    if buf.len() != expected_len {
        return Err(IoError::InvalidHvxBin(format!(
            "raw payload size mismatch: expected {expected_len} bytes, got {} bytes",
            buf.len()
        )));
    }
    Ok(buf)
}

fn read_f64_le(bytes: &[u8], cursor: &mut usize) -> Result<f64, IoError> {
    let end = cursor
        .checked_add(8)
        .ok_or_else(|| IoError::InvalidHvxBin("cursor overflow".to_string()))?;
    let slice = bytes
        .get(*cursor..end)
        .ok_or_else(|| IoError::InvalidHvxBin("unexpected EOF reading f64".to_string()))?;
    *cursor = end;
    Ok(f64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn read_u32_le(bytes: &[u8], cursor: &mut usize) -> Result<u32, IoError> {
    let end = cursor
        .checked_add(4)
        .ok_or_else(|| IoError::InvalidHvxBin("cursor overflow".to_string()))?;
    let slice = bytes
        .get(*cursor..end)
        .ok_or_else(|| IoError::InvalidHvxBin("unexpected EOF reading u32".to_string()))?;
    *cursor = end;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn decode_geometry_from_payload(
    header: &HvxBinHeader,
    payload: &[u8],
) -> Result<HvxGeometry, IoError> {
    let mut cursor = 0usize;
    let origin = header.origin_offset;

    let vertex_count = usize::try_from(header.vertex_count)
        .map_err(|_| IoError::InvalidHvxBin("vertex_count exceeds usize".to_string()))?;
    let index_count = usize::try_from(header.index_count)
        .map_err(|_| IoError::InvalidHvxBin("index_count exceeds usize".to_string()))?;
    let part_count = usize::try_from(header.part_count)
        .map_err(|_| IoError::InvalidHvxBin("part_count exceeds usize".to_string()))?;
    let breakline_count = usize::try_from(header.breakline_count)
        .map_err(|_| IoError::InvalidHvxBin("breakline_count exceeds usize".to_string()))?;

    let mut world_vertices = Vec::with_capacity(vertex_count);
    for _ in 0..vertex_count {
        let rx = read_f64_le(payload, &mut cursor)?;
        let ry = read_f64_le(payload, &mut cursor)?;
        let rz = read_f64_le(payload, &mut cursor)?;
        let wx = rx + origin[0];
        let wy = ry + origin[1];
        let wz = rz + origin[2];
        if !wx.is_finite() || !wy.is_finite() || !wz.is_finite() {
            return Err(IoError::InvalidHvxBin(
                "decoded non-finite vertex coordinate".to_string(),
            ));
        }
        world_vertices.push([wx, wy, wz]);
    }

    let mut indices = Vec::with_capacity(index_count);
    for _ in 0..index_count {
        let a = read_u32_le(payload, &mut cursor)?;
        let b = read_u32_le(payload, &mut cursor)?;
        let c = read_u32_le(payload, &mut cursor)?;
        if (a as usize) >= vertex_count
            || (b as usize) >= vertex_count
            || (c as usize) >= vertex_count
        {
            return Err(IoError::InvalidHvxBin(
                "triangle index out of vertex bounds".to_string(),
            ));
        }
        indices.push([a, b, c]);
    }

    let mut part_offsets = Vec::with_capacity(part_count);
    for _ in 0..part_count {
        part_offsets.push(read_u32_le(payload, &mut cursor)?);
    }

    let mut breaklines = Vec::with_capacity(breakline_count);
    for _ in 0..breakline_count {
        let u = read_u32_le(payload, &mut cursor)?;
        let v = read_u32_le(payload, &mut cursor)?;
        if (u as usize) >= vertex_count || (v as usize) >= vertex_count {
            return Err(IoError::InvalidHvxBin(
                "breakline index out of vertex bounds".to_string(),
            ));
        }
        breaklines.push([u, v]);
    }

    if cursor != payload.len() {
        return Err(IoError::InvalidHvxBin(
            "trailing unconsumed bytes in payload".to_string(),
        ));
    }

    match header.geometry_kind {
        HvxGeometryKind::TinMesh => {
            let aabb = Aabb3::from_points(
                &world_vertices
                    .iter()
                    .copied()
                    .map(Vec3::from_array)
                    .collect::<Vec<_>>(),
            )
            .unwrap_or_else(|| Aabb3::new(Vec3::ZERO, Vec3::ZERO));
            Ok(HvxGeometry::TinMesh(TinMesh {
                vertices: world_vertices,
                triangles: indices,
                aabb,
                breakline_edges: breaklines,
            }))
        }
        HvxGeometryKind::PointCloud => {
            let points = world_vertices
                .into_iter()
                .map(Vec3::from_array)
                .collect::<Vec<_>>();
            let layers = vec![String::new(); points.len()];
            Ok(HvxGeometry::PointCloud(PointCloud { points, layers }))
        }
        HvxGeometryKind::StringSet => {
            validate_part_offsets(&part_offsets, vertex_count)?;
            let mut polylines = Vec::new();
            for pair in part_offsets.windows(2) {
                let start = pair[0] as usize;
                let end = pair[1] as usize;
                let verts = world_vertices[start..end]
                    .iter()
                    .copied()
                    .map(Vec3::from_array)
                    .collect::<Vec<_>>();
                polylines.push(Polyline3D {
                    vertices: verts,
                    closed: false,
                    layer: String::new(),
                    string_id: None,
                });
            }
            Ok(HvxGeometry::StringSet(StringSet { polylines }))
        }
        HvxGeometryKind::BoundaryPolygon => {
            validate_part_offsets(&part_offsets, vertex_count)?;
            if part_offsets.is_empty() {
                return Ok(HvxGeometry::BoundaryPolygon(BoundaryPolygon::default()));
            }
            let mut rings = part_offsets.windows(2).map(|pair| {
                let start = pair[0] as usize;
                let end = pair[1] as usize;
                world_vertices[start..end]
                    .iter()
                    .map(|v| Vec2::new(v[0], v[1]))
                    .collect::<Vec<_>>()
            });
            let exterior = rings.next().unwrap_or_default();
            let holes = rings.collect::<Vec<_>>();
            Ok(HvxGeometry::BoundaryPolygon(BoundaryPolygon {
                exterior,
                holes,
            }))
        }
    }
}

fn validate_part_offsets(part_offsets: &[u32], vertex_count: usize) -> Result<(), IoError> {
    if part_offsets.is_empty() {
        if vertex_count == 0 {
            return Ok(());
        }
        return Err(IoError::InvalidHvxBin(
            "non-empty geometry missing part_offsets".to_string(),
        ));
    }
    if part_offsets.len() < 2 {
        return Err(IoError::InvalidHvxBin(
            "part_offsets must have at least 2 entries when non-empty".to_string(),
        ));
    }
    if part_offsets[0] != 0 {
        return Err(IoError::InvalidHvxBin(format!(
            "part_offsets[0] must be 0, got {}",
            part_offsets[0]
        )));
    }
    for pair in part_offsets.windows(2) {
        if pair[1] < pair[0] {
            return Err(IoError::InvalidHvxBin(
                "part_offsets must be monotonically non-decreasing".to_string(),
            ));
        }
    }
    let last = part_offsets[part_offsets.len() - 1] as usize;
    if last != vertex_count {
        return Err(IoError::InvalidHvxBin(format!(
            "part_offsets last entry ({last}) does not match vertex_count ({vertex_count})"
        )));
    }
    Ok(())
}
