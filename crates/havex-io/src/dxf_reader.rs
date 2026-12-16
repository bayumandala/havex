use crate::diagnostics::{DiagnosticReport, Severity, UnsupportedEntityCount};
use crate::error::IoError;
use havex_geom::{PointCloud, Polyline3D, RawTriangleMesh, StringSet, TextAnnotation, Vec3};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

/// Raw spatial geometry extracted from DXF, CSV, or `.dat` prior to sanitization.
#[derive(Debug, Clone, Default)]
pub struct RawImportData {
    pub points: PointCloud,
    pub strings: StringSet,
    pub mesh: RawTriangleMesh,
    /// Display-only text annotations (`TEXT`/`MTEXT`); excluded from surface/TIN generation.
    pub texts: Vec<TextAnnotation>,
}

/// Options controlling ASCII DXF parsing.
#[derive(Debug, Clone)]
pub struct DxfReadOptions {
    /// Maximum chord error (m) when tessellating `LWPOLYLINE` / 2D `POLYLINE` `BULGE` arcs.
    pub bulge_chord_error: f64,
}

impl Default for DxfReadOptions {
    fn default() -> Self {
        Self {
            bulge_chord_error: 0.05,
        }
    }
}

/// Read an ASCII DXF file from disk using a streaming `BufRead` parser.
pub fn read_dxf_file(
    path: &Path,
    options: &DxfReadOptions,
) -> Result<(RawImportData, DiagnosticReport), IoError> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    read_dxf_reader(reader, options)
}

/// Read an ASCII DXF stream using `BufRead` (no full DOM allocation).
pub fn read_dxf_reader<R: BufRead>(
    mut reader: R,
    options: &DxfReadOptions,
) -> Result<(RawImportData, DiagnosticReport), IoError> {
    if !options.bulge_chord_error.is_finite() || options.bulge_chord_error <= 0.0 {
        return Err(IoError::InvalidConfig(format!(
            "bulge_chord_error must be positive and finite, got {}",
            options.bulge_chord_error
        )));
    }

    // Detect Binary DXF from raw initial bytes BEFORE any UTF-8 `read_line`.
    {
        let initial = reader.fill_buf()?;
        let check_len = initial.len().min(64);
        if initial.starts_with(b"AutoCAD Binary DXF") || initial[..check_len].contains(&0) {
            return Err(IoError::BinaryDxfUnsupported);
        }
    }

    let mut data = RawImportData::default();
    let mut report = DiagnosticReport::new("DXF ASCII");
    let mut unsupported: BTreeMap<(String, String), usize> = BTreeMap::new();

    let mut line_num: usize = 0;
    let mut code_buf = String::new();
    let mut val_buf = String::new();

    // Section tracking: only parse entities inside SECTION -> ENTITIES ... ENDSEC.
    let mut in_entities = false;
    let mut expecting_section_name = false;

    // Active entity accumulator.
    let mut current: Option<EntityBuilder> = None;
    // Active legacy POLYLINE ... VERTEX ... SEQEND state.
    let mut active_polyline: Option<LegacyPolylineState> = None;

    loop {
        code_buf.clear();
        let n_code = reader.read_line(&mut code_buf)?;
        if n_code == 0 {
            break;
        }
        line_num += 1;

        if line_num == 1 {
            // Strip UTF-8 BOM if present on the first line.
            if let Some(stripped) = code_buf.strip_prefix('\u{FEFF}') {
                let owned = stripped.to_owned();
                code_buf = owned;
            }
        }

        let trimmed_code = code_buf.trim();
        if trimmed_code.is_empty() {
            continue;
        }
        let code: i32 = trimmed_code.parse().map_err(|_| IoError::InvalidDxf {
            line: line_num,
            message: format!("expected integer group code, found '{trimmed_code}'"),
        })?;

        val_buf.clear();
        let n_val = reader.read_line(&mut val_buf)?;
        if n_val == 0 {
            return Err(IoError::InvalidDxf {
                line: line_num,
                message: format!("unexpected EOF after group code {code}"),
            });
        }
        line_num += 1;
        let value = val_buf.trim_end_matches(['\r', '\n']).trim();

        if code == 0 {
            // Flush any previous entity before handling the new record.
            if let Some(builder) = current.take() {
                flush_entity(
                    builder,
                    options,
                    &mut active_polyline,
                    &mut data,
                    &mut report,
                    &mut unsupported,
                );
            }

            let tag = value.to_ascii_uppercase();
            if tag == "EOF" {
                break;
            } else if tag == "SECTION" {
                expecting_section_name = true;
            } else if tag == "ENDSEC" {
                // Close any unterminated legacy polyline cleanly.
                if let Some(poly) = active_polyline.take() {
                    finalize_legacy_polyline(poly, options, &mut data, &mut report);
                }
                in_entities = false;
                expecting_section_name = false;
            } else if in_entities {
                current = Some(EntityBuilder::new(tag));
            }
            continue;
        }

        if expecting_section_name && code == 2 {
            in_entities = value.eq_ignore_ascii_case("ENTITIES");
            expecting_section_name = false;
            continue;
        }

        if let Some(builder) = current.as_mut() {
            builder.feed(code, value, line_num)?;
        }
    }

    if let Some(builder) = current.take() {
        flush_entity(
            builder,
            options,
            &mut active_polyline,
            &mut data,
            &mut report,
            &mut unsupported,
        );
    }
    if let Some(poly) = active_polyline.take() {
        finalize_legacy_polyline(poly, options, &mut data, &mut report);
    }

    report.unsupported_entities = unsupported
        .into_iter()
        .map(|((entity_type, layer), count)| UnsupportedEntityCount {
            entity_type,
            layer,
            count,
        })
        .collect();
    report.total_points_in = data.points.len();
    report.total_polylines_in = data.strings.polylines.len();
    report.total_triangles_in = data.mesh.triangle_count();
    report.total_texts_in = data.texts.len();

    Ok((data, report))
}

#[derive(Debug, Clone)]
struct LwVertex {
    x: f64,
    y: f64,
    bulge: f64,
}

#[derive(Debug, Clone)]
struct LegacyPolylineState {
    layer: String,
    closed: bool,
    is_3d: bool,
    default_z: f64,
    vertices: Vec<(Vec3, f64)>,
}

#[derive(Debug)]
struct EntityBuilder {
    kind: String,
    layer: String,
    flags_70: i32,
    elevation_38: f64,
    has_38: bool,
    extrusion: [f64; 3],
    has_extrusion: bool,
    // Primary coordinates (10,20,30) and secondary (11,21,31), (12,22,32), (13,23,33)
    p0: [f64; 3],
    p1: [f64; 3],
    p2: [f64; 3],
    p3: [f64; 3],
    has_p1: bool,
    has_p3: bool,
    has_z30: bool,
    bulge_42: f64,
    lw_vertices: Vec<LwVertex>,
    // Text entity fields (TEXT / MTEXT)
    text_chunks: String,
    text_height: f64,
    rotation_deg: f64,
    h_align_72: i32,
    v_align_73: i32,
}

impl EntityBuilder {
    fn new(kind: String) -> Self {
        Self {
            kind,
            layer: "0".to_string(),
            flags_70: 0,
            elevation_38: 0.0,
            has_38: false,
            extrusion: [0.0, 0.0, 1.0],
            has_extrusion: false,
            p0: [0.0; 3],
            p1: [0.0; 3],
            p2: [0.0; 3],
            p3: [0.0; 3],
            has_p1: false,
            has_p3: false,
            has_z30: false,
            bulge_42: 0.0,
            lw_vertices: Vec::new(),
            text_chunks: String::new(),
            text_height: 1.0,
            rotation_deg: 0.0,
            h_align_72: 0,
            v_align_73: 0,
        }
    }

    fn feed(&mut self, code: i32, value: &str, line: usize) -> Result<(), IoError> {
        let parse_f64 = |v: &str| -> Result<f64, IoError> {
            v.parse::<f64>().map_err(|_| IoError::InvalidDxf {
                line,
                message: format!("invalid float '{v}' for group code {code}"),
            })
        };
        let parse_i32 = |v: &str| -> Result<i32, IoError> {
            v.parse::<i32>().map_err(|_| IoError::InvalidDxf {
                line,
                message: format!("invalid integer '{v}' for group code {code}"),
            })
        };

        match code {
            1 | 3 => {
                if self.kind == "TEXT" || self.kind == "MTEXT" {
                    self.text_chunks.push_str(value);
                }
            }
            8 => self.layer = value.to_string(),
            40 => {
                if self.kind == "TEXT" || self.kind == "MTEXT" {
                    self.text_height = parse_f64(value)?;
                }
            }
            50 => {
                if self.kind == "TEXT" || self.kind == "MTEXT" {
                    self.rotation_deg = parse_f64(value)?;
                }
            }
            70 => self.flags_70 = parse_i32(value)?,
            72 => self.h_align_72 = parse_i32(value)?,
            73 => self.v_align_73 = parse_i32(value)?,
            38 => {
                self.elevation_38 = parse_f64(value)?;
                self.has_38 = true;
            }
            210 => {
                self.extrusion[0] = parse_f64(value)?;
                self.has_extrusion = true;
            }
            220 => {
                self.extrusion[1] = parse_f64(value)?;
                self.has_extrusion = true;
            }
            230 => {
                self.extrusion[2] = parse_f64(value)?;
                self.has_extrusion = true;
            }
            10 => {
                let x = parse_f64(value)?;
                if self.kind == "LWPOLYLINE" {
                    self.lw_vertices.push(LwVertex {
                        x,
                        y: 0.0,
                        bulge: 0.0,
                    });
                } else {
                    self.p0[0] = x;
                }
            }
            20 => {
                let y = parse_f64(value)?;
                if self.kind == "LWPOLYLINE" {
                    if let Some(last) = self.lw_vertices.last_mut() {
                        last.y = y;
                    }
                } else {
                    self.p0[1] = y;
                }
            }
            30 => {
                self.p0[2] = parse_f64(value)?;
                self.has_z30 = true;
            }
            42 => {
                let b = parse_f64(value)?;
                if self.kind == "LWPOLYLINE" {
                    if let Some(last) = self.lw_vertices.last_mut() {
                        last.bulge = b;
                    }
                } else {
                    self.bulge_42 = b;
                }
            }
            11 => {
                self.p1[0] = parse_f64(value)?;
                self.has_p1 = true;
            }
            21 => {
                self.p1[1] = parse_f64(value)?;
                self.has_p1 = true;
            }
            31 => {
                self.p1[2] = parse_f64(value)?;
                self.has_p1 = true;
            }
            12 => self.p2[0] = parse_f64(value)?,
            22 => self.p2[1] = parse_f64(value)?,
            32 => self.p2[2] = parse_f64(value)?,
            13 => {
                self.p3[0] = parse_f64(value)?;
                self.has_p3 = true;
            }
            23 => {
                self.p3[1] = parse_f64(value)?;
                self.has_p3 = true;
            }
            33 => {
                self.p3[2] = parse_f64(value)?;
                self.has_p3 = true;
            }
            _ => {}
        }
        Ok(())
    }

    fn has_non_default_extrusion(&self) -> bool {
        if !self.has_extrusion {
            return false;
        }
        self.extrusion[0].abs() > 1e-6
            || self.extrusion[1].abs() > 1e-6
            || (self.extrusion[2] - 1.0).abs() > 1e-6
    }
}

fn flush_entity(
    builder: EntityBuilder,
    options: &DxfReadOptions,
    active_polyline: &mut Option<LegacyPolylineState>,
    data: &mut RawImportData,
    report: &mut DiagnosticReport,
    unsupported: &mut BTreeMap<(String, String), usize>,
) {
    match builder.kind.as_str() {
        "POINT" => {
            let pt = Vec3::from_array(builder.p0);
            data.points.push(pt, builder.layer.clone());
            report.layers.entry(builder.layer).or_default().points += 1;
        }
        "LINE" => {
            let poly = Polyline3D {
                vertices: vec![Vec3::from_array(builder.p0), Vec3::from_array(builder.p1)],
                closed: false,
                layer: builder.layer.clone(),
                string_id: None,
            };
            data.strings.polylines.push(poly);
            report.layers.entry(builder.layer).or_default().polylines += 1;
        }
        "LWPOLYLINE" => {
            if builder.has_non_default_extrusion() {
                report.non_default_extrusion_count += 1;
                report.push_issue(
                    Severity::Warning,
                    "DXF_NON_DEFAULT_EXTRUSION",
                    format!(
                        "LWPOLYLINE on layer '{}' has non-default extrusion vector ({:.4}, {:.4}, {:.4}); coordinates read in ECS",
                        builder.layer,
                        builder.extrusion[0],
                        builder.extrusion[1],
                        builder.extrusion[2]
                    ),
                    builder
                        .lw_vertices
                        .first()
                        .map(|v| Vec3::new(v.x, v.y, builder.elevation_38)),
                    Some(builder.layer.clone()),
                );
            }
            let z = if builder.has_38 {
                builder.elevation_38
            } else {
                0.0
            };
            let closed = (builder.flags_70 & 1) != 0;
            let raw_verts: Vec<(Vec3, f64)> = builder
                .lw_vertices
                .into_iter()
                .map(|v| (Vec3::new(v.x, v.y, z), v.bulge))
                .collect();
            let vertices =
                tessellate_polyline_bulges(&raw_verts, closed, options.bulge_chord_error);
            if vertices.len() >= 2 {
                data.strings.polylines.push(Polyline3D {
                    vertices,
                    closed,
                    layer: builder.layer.clone(),
                    string_id: None,
                });
                report.layers.entry(builder.layer).or_default().polylines += 1;
            }
        }
        "POLYLINE" => {
            if let Some(prev) = active_polyline.take() {
                finalize_legacy_polyline(prev, options, data, report);
            }
            // Polygon mesh (16) or polyface mesh (64) are not standard 2D/3D polylines.
            if (builder.flags_70 & (16 | 64)) != 0 {
                *unsupported
                    .entry(("POLYLINE_MESH".to_string(), builder.layer))
                    .or_insert(0) += 1;
                return;
            }
            let closed = (builder.flags_70 & 1) != 0;
            let is_3d = (builder.flags_70 & 8) != 0;
            if !is_3d && builder.has_non_default_extrusion() {
                report.non_default_extrusion_count += 1;
                report.push_issue(
                    Severity::Warning,
                    "DXF_NON_DEFAULT_EXTRUSION",
                    format!(
                        "2D POLYLINE on layer '{}' has non-default extrusion vector ({:.4}, {:.4}, {:.4}); coordinates read in ECS",
                        builder.layer,
                        builder.extrusion[0],
                        builder.extrusion[1],
                        builder.extrusion[2]
                    ),
                    None,
                    Some(builder.layer.clone()),
                );
            }
            *active_polyline = Some(LegacyPolylineState {
                layer: builder.layer,
                closed,
                is_3d,
                default_z: builder.p0[2],
                vertices: Vec::new(),
            });
        }
        "VERTEX" => {
            // Skip spline frame control points (flag bit 16).
            if (builder.flags_70 & 16) != 0 {
                return;
            }
            if let Some(poly) = active_polyline.as_mut() {
                let z = if builder.has_z30 {
                    builder.p0[2]
                } else {
                    poly.default_z
                };
                let bulge = if poly.is_3d { 0.0 } else { builder.bulge_42 };
                poly.vertices
                    .push((Vec3::new(builder.p0[0], builder.p0[1], z), bulge));
            }
        }
        "SEQEND" => {
            if let Some(poly) = active_polyline.take() {
                finalize_legacy_polyline(poly, options, data, report);
            }
        }
        "3DFACE" => {
            let v0 = Vec3::from_array(builder.p0);
            let v1 = Vec3::from_array(builder.p1);
            let v2 = Vec3::from_array(builder.p2);
            let v3 = Vec3::from_array(builder.p3);
            data.mesh.push_triangle(v0, v1, v2, builder.layer.clone());
            let mut tri_added = 1usize;
            if builder.has_p3 && v3.distance_3d(v2) > 1e-12 && v3.distance_3d(v0) > 1e-12 {
                // Split 4-vertex quad deterministically into two triangles: (0,1,2) and (0,2,3).
                data.mesh.push_triangle(v0, v2, v3, builder.layer.clone());
                tri_added += 1;
            }
            report.layers.entry(builder.layer).or_default().triangles += tri_added;
        }
        "TEXT" | "MTEXT" => {
            let cleaned = clean_dxf_text(&builder.text_chunks);
            if !cleaned.is_empty() {
                let use_align = builder.kind == "TEXT"
                    && builder.has_p1
                    && (builder.h_align_72 != 0 || builder.v_align_73 != 0);
                let pos = if use_align {
                    Vec3::from_array(builder.p1)
                } else {
                    Vec3::from_array(builder.p0)
                };
                if pos.is_finite() {
                    let height = if builder.text_height.is_finite() && builder.text_height > 0.0 {
                        builder.text_height
                    } else {
                        1.0
                    };
                    let rotation_deg = if builder.rotation_deg.is_finite() {
                        builder.rotation_deg
                    } else {
                        0.0
                    };
                    data.texts.push(TextAnnotation {
                        position: pos,
                        text: cleaned,
                        height,
                        rotation_deg,
                        layer: builder.layer.clone(),
                    });
                    report.layers.entry(builder.layer).or_default().texts += 1;
                }
            }
        }
        other => {
            *unsupported
                .entry((other.to_string(), builder.layer))
                .or_insert(0) += 1;
        }
    }
}

fn finalize_legacy_polyline(
    poly: LegacyPolylineState,
    options: &DxfReadOptions,
    data: &mut RawImportData,
    report: &mut DiagnosticReport,
) {
    let vertices =
        tessellate_polyline_bulges(&poly.vertices, poly.closed, options.bulge_chord_error);
    if vertices.len() >= 2 {
        data.strings.polylines.push(Polyline3D {
            vertices,
            closed: poly.closed,
            layer: poly.layer.clone(),
            string_id: None,
        });
        report.layers.entry(poly.layer).or_default().polylines += 1;
    }
}

/// Tessellate DXF `BULGE` arcs into linear segments using local `f64` coordinates
/// relative to each segment start vertex to preserve precision on UTM coordinates.
pub fn tessellate_polyline_bulges(
    verts: &[(Vec3, f64)],
    closed: bool,
    chord_error: f64,
) -> Vec<Vec3> {
    if verts.is_empty() {
        return Vec::new();
    }
    if verts.len() == 1 {
        return vec![verts[0].0];
    }

    let mut out = Vec::with_capacity(verts.len());
    let seg_count = if closed { verts.len() } else { verts.len() - 1 };

    for i in 0..seg_count {
        let (v0, bulge) = verts[i];
        let (v1, _) = verts[(i + 1) % verts.len()];
        out.push(v0);

        if bulge.abs() <= 1e-12 {
            continue;
        }

        let dx = v1.x - v0.x;
        let dy = v1.y - v0.y;
        let chord = dx.hypot(dy);
        if chord <= 1e-12 {
            continue;
        }

        let theta = 4.0 * bulge.atan();
        let k = (1.0 - bulge * bulge) / (4.0 * bulge);
        let cx = 0.5 * dx - dy * k;
        let cy = 0.5 * dy + dx * k;
        let radius = cx.hypot(cy);
        if !radius.is_finite() || radius <= 1e-12 {
            continue;
        }

        let steps = if chord_error >= radius {
            2usize
        } else {
            let cos_half = (1.0 - chord_error / radius).clamp(-1.0, 1.0);
            let max_dtheta = 2.0 * cos_half.acos();
            if max_dtheta <= 1e-9 {
                64usize
            } else {
                (theta.abs() / max_dtheta).ceil().clamp(1.0, 4096.0) as usize
            }
        };

        let start_angle = (-cy).atan2(-cx);
        for s in 1..steps {
            let frac = (s as f64) / (steps as f64);
            let angle = start_angle + theta * frac;
            let px = v0.x + cx + radius * angle.cos();
            let py = v0.y + cy + radius * angle.sin();
            let pz = v0.z + (v1.z - v0.z) * frac;
            out.push(Vec3::new(px, py, pz));
        }
    }

    if !closed {
        if let Some((last, _)) = verts.last() {
            out.push(*last);
        }
    }

    out
}

/// Strip common DXF `TEXT`/`MTEXT` formatting codes into clean display text.
fn clean_dxf_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '{' || ch == '}' {
            i += 1;
            continue;
        }
        if ch == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            match next {
                'P' => {
                    out.push(' ');
                    i += 2;
                    continue;
                }
                '~' => {
                    out.push(' ');
                    i += 2;
                    continue;
                }
                '\\' | '{' | '}' => {
                    out.push(next);
                    i += 2;
                    continue;
                }
                'L' | 'l' | 'O' | 'o' | 'K' | 'k' => {
                    i += 2;
                    continue;
                }
                'f' | 'F' | 'H' | 'h' | 'C' | 'c' | 'W' | 'w' | 'Q' | 'q' | 'T' | 't' | 'A'
                | 'a' | 'S' | 's' | 'p' => {
                    // Skip formatting token up to terminating ';'.
                    i += 2;
                    while i < chars.len() && chars[i] != ';' {
                        i += 1;
                    }
                    if i < chars.len() && chars[i] == ';' {
                        i += 1;
                    }
                    continue;
                }
                _ => {}
            }
        }
        if ch == '%' && i + 2 < chars.len() && chars[i + 1] == '%' {
            match chars[i + 2].to_ascii_lowercase() {
                'd' => {
                    out.push('°');
                    i += 3;
                    continue;
                }
                'p' => {
                    out.push('±');
                    i += 3;
                    continue;
                }
                'c' => {
                    out.push('Ø');
                    i += 3;
                    continue;
                }
                '%' => {
                    out.push('%');
                    i += 3;
                    continue;
                }
                _ => {}
            }
        }
        out.push(ch);
        i += 1;
    }

    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
