use crate::dxf_reader::RawImportData;
use crate::error::IoError;
use havex_geom::{
    Aabb2, BatchSectionItem, BoundaryFeature, BoundaryPolygon, ContourPolyline, LocalFrame,
    Polyline3D, SurfaceSectionProfile, TextAnnotation, TinMesh, Vec2, Vec3,
};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

/// Export a `TinMesh` to an ASCII DXF R12 file containing `3DFACE` entities.
///
/// All coordinates are formatted with 6 decimal places (`{:.6}`) per `DEC-005`.
pub fn write_tin_dxf_3dface(path: &Path, mesh: &TinMesh, layer_name: &str) -> Result<(), IoError> {
    write_tin_dxf_3dface_with_breaklines(path, mesh, layer_name, None)
}

/// Export a `TinMesh` to an ASCII DXF R12 file, optionally writing `breakline_edges`
/// as `LINE` entities on `breakline_layer`.
pub fn write_tin_dxf_3dface_with_breaklines(
    path: &Path,
    mesh: &TinMesh,
    layer_name: &str,
    breakline_layer: Option<&str>,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    let writer = BufWriter::with_capacity(256 * 1024, file);
    write_tin_dxf_3dface_with_breaklines_writer(writer, mesh, layer_name, breakline_layer)
}

/// Write a `TinMesh` as ASCII DXF R12 `3DFACE` entities to any `Write` sink.
pub fn write_tin_dxf_3dface_writer<W: Write>(
    writer: W,
    mesh: &TinMesh,
    layer_name: &str,
) -> Result<(), IoError> {
    write_tin_dxf_3dface_with_breaklines_writer(writer, mesh, layer_name, None)
}

/// Write a `TinMesh` as ASCII DXF R12 `3DFACE` entities (and optional breakline `LINE` entities)
/// to any `Write` sink.
pub fn write_tin_dxf_3dface_with_breaklines_writer<W: Write>(
    mut writer: W,
    mesh: &TinMesh,
    layer_name: &str,
    breakline_layer: Option<&str>,
) -> Result<(), IoError> {
    let layer = if layer_name.trim().is_empty() {
        "HAVEX_TIN"
    } else {
        layer_name.trim()
    };

    // Standard ASCII DXF R12 HEADER section (AC1009).
    writeln!(writer, "  0\nSECTION\n  2\nHEADER")?;
    writeln!(writer, "  9\n$ACADVER\n  1\nAC1009")?;
    writeln!(writer, "  0\nENDSEC")?;

    // ENTITIES section.
    writeln!(writer, "  0\nSECTION\n  2\nENTITIES")?;

    for &[i0, i1, i2] in &mesh.triangles {
        let (Some(&v0), Some(&v1), Some(&v2)) = (
            mesh.vertices.get(i0 as usize),
            mesh.vertices.get(i1 as usize),
            mesh.vertices.get(i2 as usize),
        ) else {
            continue;
        };

        // R12 convention for triangular 3DFACE: repeat v2 in 13/23/33.
        writeln!(
            writer,
            "  0\n3DFACE\n  8\n{layer}\n 10\n{:.6}\n 20\n{:.6}\n 30\n{:.6}\n 11\n{:.6}\n 21\n{:.6}\n 31\n{:.6}\n 12\n{:.6}\n 22\n{:.6}\n 32\n{:.6}\n 13\n{:.6}\n 23\n{:.6}\n 33\n{:.6}",
            v0[0], v0[1], v0[2],
            v1[0], v1[1], v1[2],
            v2[0], v2[1], v2[2],
            v2[0], v2[1], v2[2],
        )?;
    }

    if let Some(bl_layer_raw) = breakline_layer {
        let bl_layer = if bl_layer_raw.trim().is_empty() {
            "HAVEX_BREAKLINES"
        } else {
            bl_layer_raw.trim()
        };
        for &[u, v] in &mesh.breakline_edges {
            let (Some(&p0), Some(&p1)) =
                (mesh.vertices.get(u as usize), mesh.vertices.get(v as usize))
            else {
                continue;
            };
            writeln!(
                writer,
                "  0\nLINE\n  8\n{bl_layer}\n 10\n{:.6}\n 20\n{:.6}\n 30\n{:.6}\n 11\n{:.6}\n 21\n{:.6}\n 31\n{:.6}",
                p0[0], p0[1], p0[2],
                p1[0], p1[1], p1[2],
            )?;
        }
    }

    writeln!(writer, "  0\nENDSEC\n  0\nEOF")?;
    writer.flush()?;
    Ok(())
}

/// DXF entity representation for exported elevation contours (`DEC-005`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContourDxfMode {
    /// 2D `LWPOLYLINE` with elevation in group code `38` (DXF R2000 / `AC1015`).
    #[default]
    LwPolyline,
    /// Classic 3D `POLYLINE` + `VERTEX` + `SEQEND` with explicit `Z` per vertex (DXF R12 / `AC1009`).
    Polyline3D,
}

/// Export contour polylines to an ASCII DXF file (`LWPOLYLINE` entities with group code `38`
/// elevation and major/minor layer separation, formatted to 6 decimal places per `DEC-005`).
pub fn write_contours_dxf(
    path: &Path,
    contours: &[ContourPolyline],
    major_layer: &str,
    minor_layer: &str,
) -> Result<(), IoError> {
    write_contours_dxf_with_mode(
        path,
        contours,
        major_layer,
        minor_layer,
        ContourDxfMode::LwPolyline,
    )
}

/// Export contour polylines to an ASCII DXF file using the selected [`ContourDxfMode`].
pub fn write_contours_dxf_with_mode(
    path: &Path,
    contours: &[ContourPolyline],
    major_layer: &str,
    minor_layer: &str,
    mode: ContourDxfMode,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    let writer = BufWriter::with_capacity(256 * 1024, file);
    write_contours_dxf_with_mode_writer(writer, contours, major_layer, minor_layer, mode)
}

/// Write contour polylines as ASCII DXF `LWPOLYLINE` entities to any `Write` sink.
pub fn write_contours_dxf_writer<W: Write>(
    writer: W,
    contours: &[ContourPolyline],
    major_layer: &str,
    minor_layer: &str,
) -> Result<(), IoError> {
    write_contours_dxf_with_mode_writer(
        writer,
        contours,
        major_layer,
        minor_layer,
        ContourDxfMode::LwPolyline,
    )
}

/// Write contour polylines as ASCII DXF (`LWPOLYLINE` or `3D POLYLINE`) to any `Write` sink.
pub fn write_contours_dxf_with_mode_writer<W: Write>(
    mut writer: W,
    contours: &[ContourPolyline],
    major_layer: &str,
    minor_layer: &str,
    mode: ContourDxfMode,
) -> Result<(), IoError> {
    let maj_layer = if major_layer.trim().is_empty() {
        "CONTOUR_MAJOR"
    } else {
        major_layer.trim()
    };
    let min_layer = if minor_layer.trim().is_empty() {
        "CONTOUR_MINOR"
    } else {
        minor_layer.trim()
    };

    let acad_ver = match mode {
        ContourDxfMode::LwPolyline => "AC1015",
        ContourDxfMode::Polyline3D => "AC1009",
    };

    writeln!(writer, "  0\nSECTION\n  2\nHEADER")?;
    writeln!(writer, "  9\n$ACADVER\n  1\n{acad_ver}")?;
    writeln!(writer, "  0\nENDSEC")?;

    writeln!(writer, "  0\nSECTION\n  2\nENTITIES")?;

    for poly in contours {
        if poly.points.len() < 2 {
            continue;
        }
        let layer = if poly.is_major { maj_layer } else { min_layer };
        match mode {
            ContourDxfMode::LwPolyline => {
                let flags = if poly.is_closed { 1 } else { 0 };
                writeln!(
                    writer,
                    "  0\nLWPOLYLINE\n  8\n{layer}\n 90\n{}\n 70\n{flags}\n 38\n{:.6}",
                    poly.points.len(),
                    poly.elevation
                )?;
                for pt in &poly.points {
                    writeln!(writer, " 10\n{:.6}\n 20\n{:.6}", pt.x, pt.y)?;
                }
            }
            ContourDxfMode::Polyline3D => {
                let flags = 8 | if poly.is_closed { 1 } else { 0 };
                writeln!(
                    writer,
                    "  0\nPOLYLINE\n  8\n{layer}\n 66\n1\n 70\n{flags}\n 10\n0.000000\n 20\n0.000000\n 30\n{:.6}",
                    poly.elevation
                )?;
                for pt in &poly.points {
                    writeln!(
                        writer,
                        "  0\nVERTEX\n  8\n{layer}\n 10\n{:.6}\n 20\n{:.6}\n 30\n{:.6}\n 70\n32",
                        pt.x, pt.y, poly.elevation
                    )?;
                }
                writeln!(writer, "  0\nSEQEND\n  8\n{layer}")?;
            }
        }
    }

    writeln!(writer, "  0\nENDSEC\n  0\nEOF")?;
    writer.flush()?;
    Ok(())
}

/// Coordinate layout mode for exported cross-section DXF files (M6.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SectionDxfMode {
    /// 2D engineering sheet layout: `X = chainage (+ col_offset)`, `Y = Z * vertical_exaggeration (+ row_offset)`, `Z = 0`.
    Sheet2D {
        /// Vertical exaggeration multiplier (must be finite and `> 0`, default `1.0`).
        vertical_exaggeration: f64,
        /// Vertical spacing between batch sheet rows in meters (`0.0` = auto).
        row_spacing_m: f64,
        /// Horizontal spacing between batch sheet columns in meters (`0.0` = auto).
        col_spacing_m: f64,
        /// Number of columns per row for batch layouts (`0` treated as `1`).
        columns: usize,
    },
    /// 3D UTM coordinates `(Easting, Northing, Z)` written as R12 3D `POLYLINE` entities.
    Utm3D,
}

impl Default for SectionDxfMode {
    fn default() -> Self {
        Self::Sheet2D {
            vertical_exaggeration: 1.0,
            row_spacing_m: 0.0,
            col_spacing_m: 0.0,
            columns: 1,
        }
    }
}

/// Options controlling cross-section DXF export (`DEC-005`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SectionDxfOptions {
    pub mode: SectionDxfMode,
    /// Optional prefix prepended to each surface/seam DXF layer name.
    pub layer_prefix: Option<String>,
}

/// Export a single cross-section's surface profiles to an ASCII DXF R12 file (min 6 decimals).
pub fn write_section_dxf(
    path: &Path,
    profiles: &[SurfaceSectionProfile],
    options: &SectionDxfOptions,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    let writer = BufWriter::with_capacity(256 * 1024, file);
    write_section_dxf_writer(writer, profiles, options)
}

/// Write a single cross-section's surface profiles as ASCII DXF R12 to any `Write` sink.
pub fn write_section_dxf_writer<W: Write>(
    mut writer: W,
    profiles: &[SurfaceSectionProfile],
    options: &SectionDxfOptions,
) -> Result<(), IoError> {
    validate_section_dxf_mode(options.mode)?;
    write_dxf_r12_header(&mut writer)?;
    write_profiles_entities(&mut writer, profiles, options, 0.0, 0.0)?;
    writeln!(writer, "  0\nENDSEC\n  0\nEOF")?;
    writer.flush()?;
    Ok(())
}

/// Export a batch of cross-sections to an ASCII DXF R12 file (2D sheet grid or 3D UTM, min 6 decimals).
pub fn write_batch_sections_dxf(
    path: &Path,
    items: &[BatchSectionItem],
    options: &SectionDxfOptions,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    let writer = BufWriter::with_capacity(256 * 1024, file);
    write_batch_sections_dxf_writer(writer, items, options)
}

/// Write a batch of cross-sections as ASCII DXF R12 to any `Write` sink.
pub fn write_batch_sections_dxf_writer<W: Write>(
    mut writer: W,
    items: &[BatchSectionItem],
    options: &SectionDxfOptions,
) -> Result<(), IoError> {
    validate_section_dxf_mode(options.mode)?;
    write_dxf_r12_header(&mut writer)?;

    let (eff_col_spacing, eff_row_spacing, cols) = match options.mode {
        SectionDxfMode::Sheet2D {
            vertical_exaggeration,
            row_spacing_m,
            col_spacing_m,
            columns,
        } => {
            let max_len = items
                .iter()
                .map(|it| it.section_line.line.total_length())
                .fold(0.0_f64, f64::max);
            let mut z_lo = f64::INFINITY;
            let mut z_hi = f64::NEG_INFINITY;
            for it in items {
                for p in &it.profiles {
                    if let Some(lo) = p.z_min {
                        z_lo = z_lo.min(lo);
                    }
                    if let Some(hi) = p.z_max {
                        z_hi = z_hi.max(hi);
                    }
                }
            }
            let z_span = if z_lo.is_finite() && z_hi.is_finite() && z_hi >= z_lo {
                (z_hi - z_lo) * vertical_exaggeration
            } else {
                0.0
            };
            let auto_col = if max_len > 0.0 { max_len * 1.2 } else { 100.0 };
            let auto_row = (z_span * 1.5).max(50.0) + 20.0;
            let cs = if col_spacing_m > 0.0 {
                col_spacing_m
            } else {
                auto_col
            };
            let rs = if row_spacing_m > 0.0 {
                row_spacing_m
            } else {
                auto_row
            };
            (cs, rs, columns.max(1))
        }
        SectionDxfMode::Utm3D => (0.0, 0.0, 1),
    };

    for (idx, item) in items.iter().enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let x_offset = (col as f64) * eff_col_spacing;
        let y_offset = -((row as f64) * eff_row_spacing);
        write_profiles_entities(&mut writer, &item.profiles, options, x_offset, y_offset)?;
    }

    writeln!(writer, "  0\nENDSEC\n  0\nEOF")?;
    writer.flush()?;
    Ok(())
}

/// Export Analyse 3D polylines/lines and text annotations to an ASCII DXF R12 file
/// using full `f64` world coordinates (6 decimal places, no local shift).
pub fn write_analyse_dxf(
    path: &Path,
    polylines: &[Polyline3D],
    labels: &[TextAnnotation],
) -> Result<(), IoError> {
    let file = File::create(path)?;
    let writer = BufWriter::with_capacity(64 * 1024, file);
    write_analyse_dxf_writer(writer, polylines, labels)
}

/// Write Analyse 3D polylines/lines and text annotations as ASCII DXF R12 to any `Write` sink.
pub fn write_analyse_dxf_writer<W: Write>(
    mut writer: W,
    polylines: &[Polyline3D],
    labels: &[TextAnnotation],
) -> Result<(), IoError> {
    write_dxf_r12_header(&mut writer)?;

    for poly in polylines {
        if poly.vertices.len() < 2 {
            continue;
        }
        for v in &poly.vertices {
            if !v.is_finite() {
                return Err(IoError::InvalidConfig(
                    "analyse DXF polyline contains non-finite coordinate".to_string(),
                ));
            }
        }
        let layer = sanitize_dxf_layer_name(None, &poly.layer);
        if !poly.closed && poly.vertices.len() == 2 {
            let p0 = poly.vertices[0];
            let p1 = poly.vertices[1];
            writeln!(
                writer,
                "  0\nLINE\n  8\n{layer}\n 10\n{:.6}\n 20\n{:.6}\n 30\n{:.6}\n 11\n{:.6}\n 21\n{:.6}\n 31\n{:.6}",
                p0.x, p0.y, p0.z, p1.x, p1.y, p1.z
            )?;
        } else {
            let flags = if poly.closed { 9 } else { 8 };
            writeln!(
                writer,
                "  0\nPOLYLINE\n  8\n{layer}\n 66\n1\n 70\n{flags}\n 10\n0.000000\n 20\n0.000000\n 30\n0.000000"
            )?;
            for v in &poly.vertices {
                writeln!(
                    writer,
                    "  0\nVERTEX\n  8\n{layer}\n 10\n{:.6}\n 20\n{:.6}\n 30\n{:.6}\n 70\n32",
                    v.x, v.y, v.z
                )?;
            }
            writeln!(writer, "  0\nSEQEND\n  8\n{layer}")?;
        }
    }

    for label in labels {
        if !label.position.is_finite()
            || !label.height.is_finite()
            || label.height <= 0.0
            || !label.rotation_deg.is_finite()
        {
            return Err(IoError::InvalidConfig(
                "analyse DXF text label contains invalid coordinate, height, or rotation"
                    .to_string(),
            ));
        }
        let clean_text: String = label
            .text
            .chars()
            .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
            .collect();
        if clean_text.trim().is_empty() {
            continue;
        }
        let layer = sanitize_dxf_layer_name(None, &label.layer);
        writeln!(
            writer,
            "  0\nTEXT\n  8\n{layer}\n 10\n{:.6}\n 20\n{:.6}\n 30\n{:.6}\n 40\n{:.4}\n  1\n{clean_text}\n 50\n{:.4}",
            label.position.x,
            label.position.y,
            label.position.z,
            label.height,
            label.rotation_deg
        )?;
    }

    writeln!(writer, "  0\nENDSEC\n  0\nEOF")?;
    writer.flush()?;
    Ok(())
}

fn validate_section_dxf_mode(mode: SectionDxfMode) -> Result<(), IoError> {
    if let SectionDxfMode::Sheet2D {
        vertical_exaggeration,
        row_spacing_m,
        col_spacing_m,
        ..
    } = mode
    {
        if !vertical_exaggeration.is_finite() || vertical_exaggeration <= 0.0 {
            return Err(IoError::InvalidConfig(format!(
                "vertical_exaggeration must be finite and > 0, got {vertical_exaggeration}"
            )));
        }
        if !row_spacing_m.is_finite() || row_spacing_m < 0.0 {
            return Err(IoError::InvalidConfig(format!(
                "row_spacing_m must be finite and >= 0, got {row_spacing_m}"
            )));
        }
        if !col_spacing_m.is_finite() || col_spacing_m < 0.0 {
            return Err(IoError::InvalidConfig(format!(
                "col_spacing_m must be finite and >= 0, got {col_spacing_m}"
            )));
        }
    }
    Ok(())
}

fn write_dxf_r12_header<W: Write>(writer: &mut W) -> Result<(), IoError> {
    writeln!(writer, "  0\nSECTION\n  2\nHEADER")?;
    writeln!(writer, "  9\n$ACADVER\n  1\nAC1009")?;
    writeln!(writer, "  0\nENDSEC")?;
    writeln!(writer, "  0\nSECTION\n  2\nENTITIES")?;
    Ok(())
}

fn write_profiles_entities<W: Write>(
    writer: &mut W,
    profiles: &[SurfaceSectionProfile],
    options: &SectionDxfOptions,
    x_offset: f64,
    y_offset: f64,
) -> Result<(), IoError> {
    for profile in profiles {
        let layer = sanitize_dxf_layer_name(options.layer_prefix.as_deref(), &profile.name);
        for seg in &profile.segments {
            if seg.samples.len() < 2 {
                continue;
            }
            match options.mode {
                SectionDxfMode::Sheet2D {
                    vertical_exaggeration,
                    ..
                } => {
                    writeln!(
                        writer,
                        "  0\nPOLYLINE\n  8\n{layer}\n 66\n1\n 70\n0\n 10\n0.000000\n 20\n0.000000\n 30\n0.000000"
                    )?;
                    for s in &seg.samples {
                        let x = s.chainage + x_offset;
                        let y = s.z * vertical_exaggeration + y_offset;
                        writeln!(
                            writer,
                            "  0\nVERTEX\n  8\n{layer}\n 10\n{x:.6}\n 20\n{y:.6}\n 30\n0.000000\n 70\n0"
                        )?;
                    }
                    writeln!(writer, "  0\nSEQEND\n  8\n{layer}")?;
                }
                SectionDxfMode::Utm3D => {
                    writeln!(
                        writer,
                        "  0\nPOLYLINE\n  8\n{layer}\n 66\n1\n 70\n8\n 10\n0.000000\n 20\n0.000000\n 30\n0.000000"
                    )?;
                    for s in &seg.samples {
                        writeln!(
                            writer,
                            "  0\nVERTEX\n  8\n{layer}\n 10\n{:.6}\n 20\n{:.6}\n 30\n{:.6}\n 70\n32",
                            s.easting, s.northing, s.z
                        )?;
                    }
                    writeln!(writer, "  0\nSEQEND\n  8\n{layer}")?;
                }
            }
        }
    }
    Ok(())
}

fn sanitize_dxf_layer_name(prefix: Option<&str>, name: &str) -> String {
    let raw = match prefix.map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => format!("{p}_{name}"),
        None => name.to_string(),
    };
    let mut out = String::with_capacity(raw.len());
    let mut prev_underscore = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' {
            out.push(ch);
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        "HAVEX_SECTION".to_string()
    } else {
        out
    }
}

const MIN_BOUNDARY_AREA_M2: f64 = 1e-6;

/// Policy for interpreting nested closed polylines during boundary feature extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoundaryHoleMode {
    /// Default for open-pit mining designs: every valid closed polyline becomes its own
    /// independent `BoundaryFeature` (CCW exterior, no holes) so nested benches/floors
    /// do not punch holes in outer crest polygons.
    #[default]
    Independent,
    /// Even-odd nesting: odd-depth rings become CW holes inside their smallest enclosing
    /// even-depth `BoundaryFeature`, while even-depth rings become new features.
    AutoNestedHoles,
}

struct CandidateRing {
    orig_idx: usize,
    layer: String,
    string_id: Option<String>,
    ring: Vec<Vec2>,
    ring_z: Vec<f64>,
    signed_area: f64,
    aabb: Aabb2,
}

/// Automatically detect and extract all closed 2D boundary polygon features from imported
/// DXF, CSV, or `.dat` polylines using [`BoundaryHoleMode::Independent`] by default.
///
/// Open strings and degenerate rings (`< 3` unique vertices or area `< 1e-6 m^2`) are ignored.
pub fn extract_boundary_features(
    raw: &RawImportData,
    layer_filter: Option<&str>,
    close_tolerance: f64,
) -> Result<Vec<BoundaryFeature>, IoError> {
    extract_boundary_features_with_mode(
        raw,
        layer_filter,
        close_tolerance,
        BoundaryHoleMode::Independent,
    )
}

/// Automatically detect and extract all closed 2D boundary polygon features with an explicit
/// [`BoundaryHoleMode`] controlling whether nested rings become holes or independent features.
pub fn extract_boundary_features_with_mode(
    raw: &RawImportData,
    layer_filter: Option<&str>,
    close_tolerance: f64,
    hole_mode: BoundaryHoleMode,
) -> Result<Vec<BoundaryFeature>, IoError> {
    if !close_tolerance.is_finite() || close_tolerance < 0.0 {
        return Err(IoError::InvalidConfig(format!(
            "close_tolerance must be finite and >= 0, got {close_tolerance}"
        )));
    }

    let tol_sq = close_tolerance * close_tolerance;
    let mut candidates: Vec<CandidateRing> = Vec::new();

    for (orig_idx, poly) in raw.strings.polylines.iter().enumerate() {
        if let Some(filter) = layer_filter {
            if !poly.layer.eq_ignore_ascii_case(filter) {
                continue;
            }
        }
        if poly.vertices.len() < 3 {
            continue;
        }

        let implicitly_closed = poly.vertices.len() >= 4
            && poly
                .vertices
                .first()
                .zip(poly.vertices.last())
                .is_some_and(|(a, b)| {
                    a.is_finite() && b.is_finite() && a.xy().distance_sq(b.xy()) <= tol_sq
                });

        if !poly.closed && !implicitly_closed {
            continue;
        }

        let mut ring: Vec<Vec2> = Vec::with_capacity(poly.vertices.len());
        let mut ring_z: Vec<f64> = Vec::with_capacity(poly.vertices.len());
        for &v in &poly.vertices {
            if !v.is_finite() {
                continue;
            }
            let p = v.xy();
            if let Some(&prev) = ring.last() {
                if prev.distance_sq(p) <= tol_sq {
                    continue;
                }
            }
            ring.push(p);
            ring_z.push(v.z);
        }
        if ring.len() >= 2 && ring[0].distance_sq(ring[ring.len() - 1]) <= tol_sq {
            ring.pop();
            ring_z.pop();
        }
        if ring.len() < 3 {
            continue;
        }

        let signed_area = signed_area_2d_local(&ring);
        if signed_area.abs() < MIN_BOUNDARY_AREA_M2 {
            continue;
        }
        let Some(aabb) = Aabb2::from_points(&ring) else {
            continue;
        };

        candidates.push(CandidateRing {
            orig_idx,
            layer: poly.layer.clone(),
            string_id: poly.string_id.clone(),
            ring,
            ring_z,
            signed_area,
            aabb,
        });
    }

    if candidates.is_empty() {
        return Ok(Vec::new());
    }

    struct PendingFeature {
        orig_idx: usize,
        source_layer: String,
        string_id: Option<String>,
        exterior: Vec<Vec2>,
        exterior_z: Vec<f64>,
        holes: Vec<Vec<Vec2>>,
        holes_z: Vec<Vec<f64>>,
    }

    let mut pending: Vec<PendingFeature> = Vec::new();

    match hole_mode {
        BoundaryHoleMode::Independent => {
            for cand in candidates {
                let mut ext = cand.ring;
                let mut ext_z = cand.ring_z;
                if cand.signed_area < 0.0 {
                    ext.reverse();
                    ext_z.reverse();
                }
                pending.push(PendingFeature {
                    orig_idx: cand.orig_idx,
                    source_layer: cand.layer,
                    string_id: cand.string_id,
                    exterior: ext,
                    exterior_z: ext_z,
                    holes: Vec::new(),
                    holes_z: Vec::new(),
                });
            }
        }
        BoundaryHoleMode::AutoNestedHoles => {
            // Sort deterministically by descending absolute area so any enclosing ring precedes nested rings.
            candidates.sort_by(|a, b| {
                b.signed_area
                    .abs()
                    .total_cmp(&a.signed_area.abs())
                    .then_with(|| a.orig_idx.cmp(&b.orig_idx))
            });

            let mut ring_depths: Vec<usize> = vec![0; candidates.len()];
            let mut ring_to_feature: Vec<Option<usize>> = vec![None; candidates.len()];

            for i in 0..candidates.len() {
                let mut depth = 0usize;
                let mut smallest_even_parent: Option<usize> = None;

                for j in 0..i {
                    if !candidates[j].aabb.intersects(candidates[i].aabb) {
                        continue;
                    }
                    if ring_nested_inside(&candidates[i].ring, &candidates[j].ring) {
                        depth += 1;
                        if ring_depths[j].is_multiple_of(2) {
                            smallest_even_parent = ring_to_feature[j];
                        }
                    }
                }
                ring_depths[i] = depth;

                if depth.is_multiple_of(2) {
                    let mut ext = candidates[i].ring.clone();
                    let mut ext_z = candidates[i].ring_z.clone();
                    if candidates[i].signed_area < 0.0 {
                        ext.reverse();
                        ext_z.reverse();
                    }
                    let feat_idx = pending.len();
                    ring_to_feature[i] = Some(feat_idx);
                    pending.push(PendingFeature {
                        orig_idx: candidates[i].orig_idx,
                        source_layer: candidates[i].layer.clone(),
                        string_id: candidates[i].string_id.clone(),
                        exterior: ext,
                        exterior_z: ext_z,
                        holes: Vec::new(),
                        holes_z: Vec::new(),
                    });
                } else if let Some(parent_idx) = smallest_even_parent {
                    let mut hole = candidates[i].ring.clone();
                    let mut hole_z = candidates[i].ring_z.clone();
                    if candidates[i].signed_area > 0.0 {
                        hole.reverse();
                        hole_z.reverse();
                    }
                    pending[parent_idx].holes.push(hole);
                    pending[parent_idx].holes_z.push(hole_z);
                }
            }
        }
    }

    // Restore deterministic source order and assign stable 1-based IDs and labels.
    pending.sort_by_key(|f| f.orig_idx);

    let mut features: Vec<BoundaryFeature> = Vec::with_capacity(pending.len());
    for (idx, pf) in pending.into_iter().enumerate() {
        let id = (idx + 1) as u32;
        let label = pf
            .string_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("{}#{id}", pf.source_layer));
        let polygon = BoundaryPolygon {
            exterior: pf.exterior,
            holes: pf.holes,
        };
        let Some(aabb) = polygon.aabb() else {
            continue;
        };
        let area_2d = polygon.area_2d();
        features.push(BoundaryFeature {
            id,
            label,
            source_layer: pf.source_layer,
            polygon,
            aabb,
            area_2d,
            exterior_z: pf.exterior_z,
            holes_z: pf.holes_z,
        });
    }

    Ok(features)
}

/// Extract a single closed 2D `BoundaryPolygon` (largest-area feature using
/// [`BoundaryHoleMode::AutoNestedHoles`]) for backward compatibility.
pub fn extract_boundary_polygon(
    raw: &RawImportData,
    layer_filter: Option<&str>,
) -> Result<BoundaryPolygon, IoError> {
    let mut features = extract_boundary_features_with_mode(
        raw,
        layer_filter,
        1e-6,
        BoundaryHoleMode::AutoNestedHoles,
    )?;
    if features.is_empty() {
        return Err(IoError::InvalidBoundary(match layer_filter {
            Some(layer) => format!("no valid closed boundary polygon found on layer '{layer}'"),
            None => "no valid closed boundary polygon found in input".to_string(),
        }));
    }
    features.sort_by(|a, b| {
        b.area_2d
            .total_cmp(&a.area_2d)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(features.remove(0).polygon)
}

fn ring_nested_inside(inner: &[Vec2], outer: &[Vec2]) -> bool {
    let frame = ring_frame(outer);
    let outer_local: Vec<Vec2> = outer.iter().map(|&p| frame.to_local_2d(p)).collect();
    // Test the first vertex of `inner` (or edge midpoint if a vertex happens to touch).
    if let Some(&v0) = inner.first() {
        let lv0 = frame.to_local_2d(v0);
        if point_in_ring(lv0, &outer_local) {
            return true;
        }
    }
    if inner.len() >= 2 {
        let mid = Vec2::new(
            0.5 * (inner[0].x + inner[1].x),
            0.5 * (inner[0].y + inner[1].y),
        );
        let lmid = frame.to_local_2d(mid);
        return point_in_ring(lmid, &outer_local);
    }
    false
}

fn ring_frame(ring: &[Vec2]) -> LocalFrame {
    let n = ring.len().max(1) as f64;
    let mut sx = 0.0;
    let mut sy = 0.0;
    for &p in ring {
        sx += p.x;
        sy += p.y;
    }
    LocalFrame::new(Vec3::new(sx / n, sy / n, 0.0))
}

fn signed_area_2d_local(ring: &[Vec2]) -> f64 {
    let frame = ring_frame(ring);
    let n = ring.len();
    let mut sum = 0.0;
    for i in 0..n {
        let a = frame.to_local_2d(ring[i]);
        let b = frame.to_local_2d(ring[(i + 1) % n]);
        sum += a.cross(b);
    }
    0.5 * sum
}

fn point_in_ring(pt: Vec2, ring: &[Vec2]) -> bool {
    let n = ring.len();
    let mut inside = false;
    let mut j = n.saturating_sub(1);
    for i in 0..n {
        let pi = ring[i];
        let pj = ring[j];
        if (pi.y > pt.y) != (pj.y > pt.y) {
            let x_int = pi.x + (pt.y - pi.y) * (pj.x - pi.x) / (pj.y - pi.y);
            if pt.x < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn clean_ring_2d(pts: &[Vec2], tol_sq: f64) -> Vec<Vec2> {
    let mut ring: Vec<Vec2> = Vec::with_capacity(pts.len());
    for &p in pts {
        if !p.is_finite() {
            continue;
        }
        if let Some(&prev) = ring.last() {
            if prev.distance_sq(p) <= tol_sq {
                continue;
            }
        }
        ring.push(p);
    }
    if ring.len() >= 2 && ring[0].distance_sq(ring[ring.len() - 1]) <= tol_sq {
        ring.pop();
    }
    ring
}

fn rings_match_2d(a: &[Vec2], b: &[Vec2], tol_sq: f64) -> bool {
    let n = a.len();
    if n < 3 || n != b.len() {
        return false;
    }
    for start in 0..n {
        if a[0].distance_sq(b[start]) > tol_sq {
            continue;
        }
        let fwd = (1..n).all(|i| a[i].distance_sq(b[(start + i) % n]) <= tol_sq);
        if fwd {
            return true;
        }
        let rev = (1..n).all(|i| a[i].distance_sq(b[(start + n - i) % n]) <= tol_sq);
        if rev {
            return true;
        }
    }
    false
}

/// Return a copy of `raw` with closed polylines matching any exterior or hole ring of `boundaries`
/// removed, so crop boundary polygons in the same source layer/file are not triangulated into the
/// TIN (preventing surface extrapolation across empty areas up to the boundary polygon).
///
/// Returns `None` when `boundaries` is empty, `close_tolerance` is invalid, no polylines matched,
/// or removing the matching polylines would leave no remaining points or polylines.
pub fn exclude_boundary_polylines_from_raw(
    raw: &RawImportData,
    boundaries: &[BoundaryPolygon],
    close_tolerance: f64,
) -> Option<RawImportData> {
    if boundaries.is_empty()
        || raw.strings.polylines.is_empty()
        || !close_tolerance.is_finite()
        || close_tolerance < 0.0
    {
        return None;
    }

    let tol = close_tolerance.max(1e-6);
    let tol_sq = tol * tol;

    let mut target_rings: Vec<(Vec<Vec2>, Aabb2)> = Vec::new();
    for b in boundaries {
        let ext = clean_ring_2d(&b.exterior, tol_sq);
        if ext.len() >= 3 {
            if let Some(aabb) = Aabb2::from_points(&ext) {
                target_rings.push((ext, aabb));
            }
        }
        for hole in &b.holes {
            let h = clean_ring_2d(hole, tol_sq);
            if h.len() >= 3 {
                if let Some(aabb) = Aabb2::from_points(&h) {
                    target_rings.push((h, aabb));
                }
            }
        }
    }
    if target_rings.is_empty() {
        return None;
    }

    let mut kept_polylines = Vec::with_capacity(raw.strings.polylines.len());
    let mut removed_any = false;

    for poly in &raw.strings.polylines {
        let implicitly_closed = poly.vertices.len() >= 4
            && poly
                .vertices
                .first()
                .zip(poly.vertices.last())
                .is_some_and(|(a, b)| {
                    a.is_finite() && b.is_finite() && a.xy().distance_sq(b.xy()) <= tol_sq
                });

        let is_crop_ring = if (poly.closed || implicitly_closed) && poly.vertices.len() >= 3 {
            let poly_xy: Vec<Vec2> = poly
                .vertices
                .iter()
                .filter(|v| v.is_finite())
                .map(|v| v.xy())
                .collect();
            let poly_ring = clean_ring_2d(&poly_xy, tol_sq);
            if let Some(poly_aabb) = Aabb2::from_points(&poly_ring) {
                target_rings.iter().any(|(target_ring, target_aabb)| {
                    poly_ring.len() == target_ring.len()
                        && (poly_aabb.min.x - target_aabb.min.x).abs() <= tol
                        && (poly_aabb.min.y - target_aabb.min.y).abs() <= tol
                        && (poly_aabb.max.x - target_aabb.max.x).abs() <= tol
                        && (poly_aabb.max.y - target_aabb.max.y).abs() <= tol
                        && rings_match_2d(&poly_ring, target_ring, tol_sq)
                })
            } else {
                false
            }
        } else {
            false
        };

        if is_crop_ring {
            removed_any = true;
        } else {
            kept_polylines.push(poly.clone());
        }
    }

    if !removed_any {
        return None;
    }

    if raw.points.points.is_empty() && kept_polylines.is_empty() {
        return None;
    }

    let mut filtered = raw.clone();
    filtered.strings.polylines = kept_polylines;
    Some(filtered)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::dxf_reader::{read_dxf_reader, DxfReadOptions};
    use std::io::Cursor;

    #[test]
    fn write_contours_dxf_roundtrip_and_determinism() {
        let contours = vec![
            ContourPolyline {
                elevation: 15.0,
                is_major: true,
                is_closed: false,
                points: vec![
                    Vec3::new(500_010.123456, 9_000_000.0, 15.0),
                    Vec3::new(500_010.123456, 9_000_010.654321, 15.0),
                ],
            },
            ContourPolyline {
                elevation: 12.5,
                is_major: false,
                is_closed: true,
                points: vec![
                    Vec3::new(500_000.0, 9_000_000.0, 12.5),
                    Vec3::new(500_005.0, 9_000_000.0, 12.5),
                    Vec3::new(500_005.0, 9_000_005.0, 12.5),
                    Vec3::new(500_000.0, 9_000_005.0, 12.5),
                ],
            },
        ];

        let mut buf1 = Vec::new();
        let mut buf2 = Vec::new();
        write_contours_dxf_writer(&mut buf1, &contours, "CONTOUR_MAJOR", "CONTOUR_MINOR").unwrap();
        write_contours_dxf_writer(&mut buf2, &contours, "CONTOUR_MAJOR", "CONTOUR_MINOR").unwrap();
        assert_eq!(buf1, buf2, "DXF contour output must be bit-deterministic");

        let (raw, _diag) = read_dxf_reader(Cursor::new(&buf1), &DxfReadOptions::default()).unwrap();
        assert_eq!(raw.strings.polylines.len(), 2);

        let p0 = &raw.strings.polylines[0];
        assert_eq!(p0.layer, "CONTOUR_MAJOR");
        assert!(!p0.closed);
        assert_eq!(p0.vertices.len(), 2);
        for v in &p0.vertices {
            assert!((v.z - 15.0).abs() < 1e-6);
        }
        assert!((p0.vertices[0].x - 500_010.123456).abs() < 1e-6);
        assert!((p0.vertices[1].y - 9_000_010.654321).abs() < 1e-6);

        let p1 = &raw.strings.polylines[1];
        assert_eq!(p1.layer, "CONTOUR_MINOR");
        assert!(p1.closed);
        assert_eq!(p1.vertices.len(), 4);
        for v in &p1.vertices {
            assert!((v.z - 12.5).abs() < 1e-6);
        }
    }

    #[test]
    fn exclude_boundary_polylines_handles_winding_rotation_and_single_polygon_fallback() {
        let e0 = 500_000.0;
        let n0 = 9_800_000.0;
        let dxf = format!(
            "0\nSECTION\n2\nENTITIES\n\
             0\nPOINT\n8\nTOPO\n10\n{e0}\n20\n{n0}\n30\n100.0\n\
             0\nPOINT\n8\nTOPO\n10\n{}\n20\n{n0}\n30\n100.0\n\
             0\nPOINT\n8\nTOPO\n10\n{e0}\n20\n{}\n30\n100.0\n\
             0\nLWPOLYLINE\n8\nTOPO\n90\n4\n70\n1\n38\n0.0\n\
             10\n{e0}\n20\n{n0}\n\
             10\n{}\n20\n{n0}\n\
             10\n{}\n20\n{}\n\
             10\n{e0}\n20\n{}\n\
             0\nENDSEC\n0\nEOF\n",
            e0 + 50.0,
            n0 + 100.0,
            e0 + 100.0,
            e0 + 100.0,
            n0 + 100.0,
            n0 + 100.0,
        );
        let (raw, _) = read_dxf_reader(Cursor::new(dxf), &DxfReadOptions::default()).unwrap();
        // Reversed winding & rotated starting vertex compared to DXF polyline.
        let boundary = BoundaryPolygon {
            exterior: vec![
                Vec2::new(e0 + 100.0, n0 + 100.0),
                Vec2::new(e0 + 100.0, n0),
                Vec2::new(e0, n0),
                Vec2::new(e0, n0 + 100.0),
            ],
            holes: Vec::new(),
        };

        let filtered =
            exclude_boundary_polylines_from_raw(&raw, std::slice::from_ref(&boundary), 0.001)
                .unwrap();
        assert_eq!(filtered.points.points.len(), 3);
        assert!(filtered.strings.polylines.is_empty());

        // Single-polygon layer with no points must return None (fallback).
        let mut poly_only = raw;
        poly_only.points.points.clear();
        assert!(exclude_boundary_polylines_from_raw(&poly_only, &[boundary], 0.001).is_none());
    }
}
