use crate::dxf_reader::RawImportData;
use crate::error::IoError;
use havex_geom::{
    Aabb2, BoundaryFeature, BoundaryPolygon, ContourPolyline, LocalFrame, TinMesh, Vec2, Vec3,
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

/// Export contour polylines to an ASCII DXF file (`LWPOLYLINE` entities with group code `38`
/// elevation and major/minor layer separation, formatted to 6 decimal places per `DEC-005`).
pub fn write_contours_dxf(
    path: &Path,
    contours: &[ContourPolyline],
    major_layer: &str,
    minor_layer: &str,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    let writer = BufWriter::with_capacity(256 * 1024, file);
    write_contours_dxf_writer(writer, contours, major_layer, minor_layer)
}

/// Write contour polylines as ASCII DXF `LWPOLYLINE` entities to any `Write` sink.
pub fn write_contours_dxf_writer<W: Write>(
    mut writer: W,
    contours: &[ContourPolyline],
    major_layer: &str,
    minor_layer: &str,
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

    // ASCII DXF R2000 (AC1015) header for native LWPOLYLINE support.
    writeln!(writer, "  0\nSECTION\n  2\nHEADER")?;
    writeln!(writer, "  9\n$ACADVER\n  1\nAC1015")?;
    writeln!(writer, "  0\nENDSEC")?;

    writeln!(writer, "  0\nSECTION\n  2\nENTITIES")?;

    for poly in contours {
        if poly.points.len() < 2 {
            continue;
        }
        let layer = if poly.is_major { maj_layer } else { min_layer };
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

    writeln!(writer, "  0\nENDSEC\n  0\nEOF")?;
    writer.flush()?;
    Ok(())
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
        }
        if ring.len() >= 2 && ring[0].distance_sq(ring[ring.len() - 1]) <= tol_sq {
            ring.pop();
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
        holes: Vec<Vec<Vec2>>,
    }

    let mut pending: Vec<PendingFeature> = Vec::new();

    match hole_mode {
        BoundaryHoleMode::Independent => {
            for cand in candidates {
                let mut ext = cand.ring;
                if cand.signed_area < 0.0 {
                    ext.reverse();
                }
                pending.push(PendingFeature {
                    orig_idx: cand.orig_idx,
                    source_layer: cand.layer,
                    string_id: cand.string_id,
                    exterior: ext,
                    holes: Vec::new(),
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
                    if candidates[i].signed_area < 0.0 {
                        ext.reverse();
                    }
                    let feat_idx = pending.len();
                    ring_to_feature[i] = Some(feat_idx);
                    pending.push(PendingFeature {
                        orig_idx: candidates[i].orig_idx,
                        source_layer: candidates[i].layer.clone(),
                        string_id: candidates[i].string_id.clone(),
                        exterior: ext,
                        holes: Vec::new(),
                    });
                } else if let Some(parent_idx) = smallest_even_parent {
                    let mut hole = candidates[i].ring.clone();
                    if candidates[i].signed_area > 0.0 {
                        hole.reverse();
                    }
                    pending[parent_idx].holes.push(hole);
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
}
