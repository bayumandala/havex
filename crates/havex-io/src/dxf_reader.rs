use crate::cad_style::{
    aci_to_rgba, dxf_lineweight_to_mm, truecolor_to_rgba, CadEntityStyle, CadLayerStyle,
    LineTypePattern,
};
use crate::diagnostics::{DiagnosticReport, Severity, UnsupportedEntityCount};
use crate::error::IoError;
use havex_geom::{
    PointCloud, Polyline3D, RawTriangleMesh, StringSet, TextAnnotation, TextKind, Vec3,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

/// Stable monotonic per-entity IDs (`>= 1`; `0` = unassigned) synchronized 1:1 with the
/// geometry arrays in [`RawImportData`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntityIdTable {
    #[serde(default)]
    pub point_ids: Vec<u64>,
    #[serde(default)]
    pub polyline_ids: Vec<u64>,
    #[serde(default)]
    pub mesh_triangle_ids: Vec<u64>,
    #[serde(default)]
    pub text_ids: Vec<u64>,
    /// Next monotonic entity ID to allocate (`>= 1` once initialized).
    #[serde(default)]
    pub next_entity_id: u64,
}

impl EntityIdTable {
    /// Ensure every entity slot has a non-zero monotonic ID (`>= 1`) while preserving
    /// existing non-zero IDs untouched and never reusing previously allocated IDs.
    /// Returns the updated `next_entity_id`.
    pub fn ensure_for_counts(
        &mut self,
        point_count: usize,
        polyline_count: usize,
        mesh_triangle_count: usize,
        text_count: usize,
    ) -> u64 {
        self.point_ids.resize(point_count, 0);
        self.polyline_ids.resize(polyline_count, 0);
        self.mesh_triangle_ids.resize(mesh_triangle_count, 0);
        self.text_ids.resize(text_count, 0);

        let mut max_seen = self.next_entity_id.saturating_sub(1);
        for &id in self
            .point_ids
            .iter()
            .chain(self.polyline_ids.iter())
            .chain(self.mesh_triangle_ids.iter())
            .chain(self.text_ids.iter())
        {
            if id > max_seen {
                max_seen = id;
            }
        }

        let mut next_id = max_seen.saturating_add(1).max(1);
        for slot in self
            .point_ids
            .iter_mut()
            .chain(self.polyline_ids.iter_mut())
            .chain(self.mesh_triangle_ids.iter_mut())
            .chain(self.text_ids.iter_mut())
        {
            if *slot == 0 {
                *slot = next_id;
                next_id = next_id.saturating_add(1);
            }
        }

        self.next_entity_id = next_id;
        next_id
    }
}

/// Per-entity user metadata (`Name`, `Group`, and free-form custom key-value pairs)
/// persisted sparsely by `entity_id` in `.hvxgrp` v2 layers.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EntityMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom: BTreeMap<String, String>,
}

impl EntityMetadata {
    /// Returns `true` when `name`, `group`, and `custom` carry no non-empty values.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.name.as_deref().is_none_or(str::is_empty)
            && self.group.as_deref().is_none_or(str::is_empty)
            && self.custom.is_empty()
    }
}

/// Raw spatial geometry extracted from DXF, CSV, or `.dat` prior to sanitization.
#[derive(Debug, Clone, Default)]
pub struct RawImportData {
    pub points: PointCloud,
    pub strings: StringSet,
    pub mesh: RawTriangleMesh,
    /// Display-only text annotations (`TEXT`/`MTEXT`); excluded from surface/TIN generation.
    pub texts: Vec<TextAnnotation>,
    /// Per-layer CAD default visual styles parsed from DXF `TABLES -> LAYER` (color, lineweight, linetype).
    pub layer_styles: BTreeMap<String, CadLayerStyle>,
    /// Optional per-entity style overrides synchronized 1:1 with `strings.polylines` (`None` = ByLayer).
    pub polyline_styles: Vec<Option<CadEntityStyle>>,
    /// Optional per-entity colors synchronized 1:1 with `points.points` (`None` = ByLayer).
    pub point_colors: Vec<Option<[f32; 4]>>,
    /// Optional per-entity point marker styles synchronized 1:1 with `points.points` (`None` = default Dot).
    pub point_markers: Vec<Option<crate::cad_style::CadMarkerStyle>>,
    /// Optional per-entity colors synchronized 1:1 with `mesh.triangles` (`None` = ByLayer).
    pub mesh_triangle_colors: Vec<Option<[f32; 4]>>,
    /// Stable monotonic per-entity IDs persisted in `.hvxgrp` v2 containers.
    pub entity_ids: EntityIdTable,
    /// Sparse per-entity metadata keyed by stable `entity_id` (`u64`); empty entries are omitted.
    pub entity_metadata: BTreeMap<u64, EntityMetadata>,
}

impl RawImportData {
    /// Ensure every entity in this layer has a non-zero monotonic `entity_id` (`>= 1`),
    /// preserving existing non-zero IDs. Returns the updated `next_entity_id`.
    pub fn ensure_entity_ids(&mut self) -> u64 {
        self.entity_ids.ensure_for_counts(
            self.points.points.len(),
            self.strings.polylines.len(),
            self.mesh.triangles.len(),
            self.texts.len(),
        )
    }

    /// Look up sparse metadata for `entity_id`, returning `None` if absent or empty.
    #[must_use]
    pub fn entity_metadata(&self, entity_id: u64) -> Option<&EntityMetadata> {
        if entity_id == 0 {
            return None;
        }
        self.entity_metadata
            .get(&entity_id)
            .filter(|m| !m.is_empty())
    }

    /// Set or clear sparse metadata for `entity_id`. Automatically removes the map entry
    /// when `metadata` is `None` or [`EntityMetadata::is_empty()`].
    pub fn set_entity_metadata(&mut self, entity_id: u64, metadata: Option<EntityMetadata>) {
        if entity_id == 0 {
            return;
        }
        match metadata {
            Some(mut meta) => {
                if meta.name.as_deref().is_some_and(str::is_empty) {
                    meta.name = None;
                }
                if meta.group.as_deref().is_some_and(str::is_empty) {
                    meta.group = None;
                }
                if meta.is_empty() {
                    self.entity_metadata.remove(&entity_id);
                } else {
                    self.entity_metadata.insert(entity_id, meta);
                }
            }
            None => {
                self.entity_metadata.remove(&entity_id);
            }
        }
    }

    /// Remove any empty or zero-key entries from `entity_metadata`.
    pub fn prune_empty_entity_metadata(&mut self) {
        self.entity_metadata
            .retain(|&id, meta| id != 0 && !meta.is_empty());
    }

    /// Delete a point by its stable `entity_id`, keeping remaining IDs and `next_entity_id` intact.
    pub fn delete_point_by_id(&mut self, id: u64) -> bool {
        if id == 0 {
            return false;
        }
        let Some(pos) = self.entity_ids.point_ids.iter().position(|&eid| eid == id) else {
            return false;
        };
        if pos < self.points.points.len() {
            self.points.points.remove(pos);
        }
        if pos < self.points.layers.len() {
            self.points.layers.remove(pos);
        }
        if pos < self.point_colors.len() {
            self.point_colors.remove(pos);
        }
        if pos < self.point_markers.len() {
            self.point_markers.remove(pos);
        }
        self.entity_ids.point_ids.remove(pos);
        self.entity_metadata.remove(&id);
        true
    }

    /// Delete a polyline by its stable `entity_id`, keeping remaining IDs and `next_entity_id` intact.
    pub fn delete_polyline_by_id(&mut self, id: u64) -> bool {
        if id == 0 {
            return false;
        }
        let Some(pos) = self
            .entity_ids
            .polyline_ids
            .iter()
            .position(|&eid| eid == id)
        else {
            return false;
        };
        if pos < self.strings.polylines.len() {
            self.strings.polylines.remove(pos);
        }
        if pos < self.polyline_styles.len() {
            self.polyline_styles.remove(pos);
        }
        self.entity_ids.polyline_ids.remove(pos);
        self.entity_metadata.remove(&id);
        true
    }

    /// Delete a mesh triangle by its stable `entity_id`, keeping remaining IDs and `next_entity_id` intact.
    pub fn delete_mesh_triangle_by_id(&mut self, id: u64) -> bool {
        if id == 0 {
            return false;
        }
        let Some(pos) = self
            .entity_ids
            .mesh_triangle_ids
            .iter()
            .position(|&eid| eid == id)
        else {
            return false;
        };
        if pos < self.mesh.triangles.len() {
            self.mesh.triangles.remove(pos);
        }
        if pos < self.mesh.layers.len() {
            self.mesh.layers.remove(pos);
        }
        if pos < self.mesh_triangle_colors.len() {
            self.mesh_triangle_colors.remove(pos);
        }
        self.entity_ids.mesh_triangle_ids.remove(pos);
        self.entity_metadata.remove(&id);
        true
    }

    /// Delete a text annotation by its stable `entity_id`, keeping remaining IDs and `next_entity_id` intact.
    pub fn delete_text_by_id(&mut self, id: u64) -> bool {
        if id == 0 {
            return false;
        }
        let Some(pos) = self.entity_ids.text_ids.iter().position(|&eid| eid == id) else {
            return false;
        };
        if pos < self.texts.len() {
            self.texts.remove(pos);
        }
        self.entity_ids.text_ids.remove(pos);
        self.entity_metadata.remove(&id);
        true
    }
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

    // Section tracking: parse TABLES (LAYER, LTYPE) and ENTITIES.
    let mut active_section = ActiveSection::None;
    let mut expecting_section_name = false;

    // TABLES section state.
    let mut active_table = ActiveTable::None;
    let mut expecting_table_name = false;
    let mut current_layer_rec: Option<LayerTableBuilder> = None;
    let mut current_ltype_rec: Option<LtypeTableBuilder> = None;
    // Uppercase linetype name -> code-49 dash/gap elements.
    let mut ltype_defs: BTreeMap<String, Vec<f64>> = BTreeMap::new();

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
            // Flush any previous entity or table record before handling the new record.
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
            if let Some(rec) = current_layer_rec.take() {
                flush_layer_record(rec, &mut data.layer_styles);
            }
            if let Some(rec) = current_ltype_rec.take() {
                flush_ltype_record(rec, &mut ltype_defs);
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
                active_section = ActiveSection::None;
                active_table = ActiveTable::None;
                expecting_section_name = false;
                expecting_table_name = false;
            } else if active_section == ActiveSection::Tables {
                if tag == "TABLE" {
                    expecting_table_name = true;
                    active_table = ActiveTable::None;
                } else if tag == "ENDTAB" {
                    active_table = ActiveTable::None;
                    expecting_table_name = false;
                } else if active_table == ActiveTable::Layer && tag == "LAYER" {
                    current_layer_rec = Some(LayerTableBuilder::default());
                } else if active_table == ActiveTable::Ltype && tag == "LTYPE" {
                    current_ltype_rec = Some(LtypeTableBuilder::default());
                }
            } else if active_section == ActiveSection::Entities {
                current = Some(EntityBuilder::new(tag));
            }
            continue;
        }

        if expecting_section_name && code == 2 {
            active_section = if value.eq_ignore_ascii_case("ENTITIES") {
                ActiveSection::Entities
            } else if value.eq_ignore_ascii_case("TABLES") {
                ActiveSection::Tables
            } else {
                ActiveSection::None
            };
            expecting_section_name = false;
            continue;
        }

        if expecting_table_name && code == 2 {
            active_table = if value.eq_ignore_ascii_case("LAYER") {
                ActiveTable::Layer
            } else if value.eq_ignore_ascii_case("LTYPE") {
                ActiveTable::Ltype
            } else {
                ActiveTable::None
            };
            expecting_table_name = false;
            continue;
        }

        if let Some(rec) = current_layer_rec.as_mut() {
            rec.feed(code, value);
        } else if let Some(rec) = current_ltype_rec.as_mut() {
            rec.feed(code, value);
        } else if let Some(builder) = current.as_mut() {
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
    if let Some(rec) = current_layer_rec.take() {
        flush_layer_record(rec, &mut data.layer_styles);
    }
    if let Some(rec) = current_ltype_rec.take() {
        flush_ltype_record(rec, &mut ltype_defs);
    }

    resolve_dxf_linetypes(&mut data, &ltype_defs);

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveSection {
    None,
    Tables,
    Entities,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTable {
    None,
    Layer,
    Ltype,
}

#[derive(Debug, Default)]
struct LayerTableBuilder {
    name: String,
    flags_70: i32,
    aci_62: Option<i32>,
    truecolor_420: Option<i32>,
    linetype_6: Option<String>,
    lineweight_370: Option<i32>,
}

impl LayerTableBuilder {
    fn feed(&mut self, code: i32, value: &str) {
        match code {
            2 => self.name = value.to_string(),
            6 => {
                if !value.is_empty() {
                    self.linetype_6 = Some(value.to_string());
                }
            }
            62 => {
                if let Ok(v) = value.parse::<i32>() {
                    self.aci_62 = Some(v);
                }
            }
            70 => {
                if let Ok(v) = value.parse::<i32>() {
                    self.flags_70 = v;
                }
            }
            370 => {
                if let Ok(v) = value.parse::<i32>() {
                    self.lineweight_370 = Some(v);
                }
            }
            420 => {
                if let Ok(v) = value.parse::<i32>() {
                    self.truecolor_420 = Some(v);
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Default)]
struct LtypeTableBuilder {
    name: String,
    elements: Vec<f64>,
}

impl LtypeTableBuilder {
    fn feed(&mut self, code: i32, value: &str) {
        match code {
            2 => self.name = value.to_string(),
            49 => {
                if let Ok(v) = value.parse::<f64>() {
                    if v.is_finite() {
                        self.elements.push(v);
                    }
                }
            }
            _ => {}
        }
    }
}

fn flush_layer_record(rec: LayerTableBuilder, layer_styles: &mut BTreeMap<String, CadLayerStyle>) {
    let name = rec.name.trim();
    if name.is_empty() {
        return;
    }
    let is_off_aci = rec.aci_62.is_some_and(|c| c < 0);
    let is_frozen = (rec.flags_70 & 1) != 0;
    let color = rec
        .truecolor_420
        .and_then(truecolor_to_rgba)
        .or_else(|| rec.aci_62.and_then(|c| aci_to_rgba(c.abs())));
    let lineweight_mm = rec.lineweight_370.and_then(dxf_lineweight_to_mm);
    let linetype_name = rec.linetype_6;
    let linetype = linetype_name
        .as_deref()
        .map_or(LineTypePattern::Solid, |lt| {
            LineTypePattern::from_dxf_ltype(lt, None)
        });

    layer_styles.insert(
        name.to_string(),
        CadLayerStyle {
            color,
            lineweight_mm,
            linetype_name,
            linetype,
            is_off: is_off_aci || is_frozen,
        },
    );
}

fn flush_ltype_record(rec: LtypeTableBuilder, ltype_defs: &mut BTreeMap<String, Vec<f64>>) {
    let name = rec.name.trim();
    if !name.is_empty() && !rec.elements.is_empty() {
        ltype_defs.insert(name.to_ascii_uppercase(), rec.elements);
    }
}

fn resolve_dxf_linetypes(data: &mut RawImportData, ltype_defs: &BTreeMap<String, Vec<f64>>) {
    for style in data.layer_styles.values_mut() {
        if let Some(ref lt_name) = style.linetype_name {
            let elems = ltype_defs
                .get(&lt_name.to_ascii_uppercase())
                .map(Vec::as_slice);
            style.linetype = LineTypePattern::from_dxf_ltype(lt_name, elems);
        }
    }
    for ent_opt in &mut data.polyline_styles {
        if let Some(ent) = ent_opt.as_mut() {
            if let Some(ref lt_name) = ent.linetype_name {
                let elems = ltype_defs
                    .get(&lt_name.to_ascii_uppercase())
                    .map(Vec::as_slice);
                ent.linetype = Some(LineTypePattern::from_dxf_ltype(lt_name, elems));
            }
        }
    }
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
    entity_style: Option<CadEntityStyle>,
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
    has_p2: bool,
    has_p3: bool,
    has_z30: bool,
    bulge_42: f64,
    has_42: bool,
    lw_vertices: Vec<LwVertex>,
    // Text & annotation entity fields (TEXT / MTEXT / ATTRIB / ATTDEF / DIMENSION / MLEADER)
    text_chunks: String,
    text_style: String,
    text_height: f64,
    rotation_deg: f64,
    h_align_72: i32,
    v_align_73: i32,
    in_acad_annotative: bool,
    annotative_1070_count: u8,
    is_annotative: bool,
    // CAD visual style overrides (None = ByLayer)
    aci_62: Option<i32>,
    truecolor_420: Option<i32>,
    linetype_6: Option<String>,
    lineweight_370: Option<i32>,
    linetype_scale_48: Option<f64>,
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
            has_p2: false,
            has_p3: false,
            has_z30: false,
            bulge_42: 0.0,
            has_42: false,
            lw_vertices: Vec::new(),
            text_chunks: String::new(),
            text_style: String::new(),
            text_height: 1.0,
            rotation_deg: 0.0,
            h_align_72: 0,
            v_align_73: 0,
            in_acad_annotative: false,
            annotative_1070_count: 0,
            is_annotative: false,
            aci_62: None,
            truecolor_420: None,
            linetype_6: None,
            lineweight_370: None,
            linetype_scale_48: None,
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
                if matches!(
                    self.kind.as_str(),
                    "TEXT"
                        | "MTEXT"
                        | "ATTRIB"
                        | "ATTDEF"
                        | "DIMENSION"
                        | "MLEADER"
                        | "MULTILEADER"
                ) {
                    self.text_chunks.push_str(value);
                }
            }
            304 => {
                if matches!(self.kind.as_str(), "MLEADER" | "MULTILEADER") {
                    self.text_chunks.push_str(value);
                }
            }
            7 => self.text_style = value.to_string(),
            6 => {
                let trimmed = value.trim();
                if !trimmed.is_empty()
                    && !trimmed.eq_ignore_ascii_case("BYLAYER")
                    && !trimmed.eq_ignore_ascii_case("BYBLOCK")
                {
                    self.linetype_6 = Some(trimmed.to_string());
                }
            }
            8 => self.layer = value.to_string(),
            48 => {
                let s = parse_f64(value)?;
                if s.is_finite() && s > 0.0 {
                    self.linetype_scale_48 = Some(s);
                }
            }
            62 => self.aci_62 = Some(parse_i32(value)?),
            370 => self.lineweight_370 = Some(parse_i32(value)?),
            420 => self.truecolor_420 = Some(parse_i32(value)?),
            40 => {
                if matches!(
                    self.kind.as_str(),
                    "TEXT" | "MTEXT" | "ATTRIB" | "ATTDEF" | "MLEADER" | "MULTILEADER"
                ) {
                    self.text_height = parse_f64(value)?;
                }
            }
            50 => {
                if matches!(
                    self.kind.as_str(),
                    "TEXT" | "MTEXT" | "ATTRIB" | "ATTDEF" | "MLEADER" | "MULTILEADER"
                ) {
                    self.rotation_deg = parse_f64(value)?;
                }
            }
            1001 => {
                self.in_acad_annotative = value.eq_ignore_ascii_case("AcadAnnotative");
                self.annotative_1070_count = 0;
            }
            1002 => {
                if value == "}" {
                    self.in_acad_annotative = false;
                }
            }
            1070 => {
                if self.in_acad_annotative {
                    let flag = parse_i32(value)?;
                    self.annotative_1070_count = self.annotative_1070_count.saturating_add(1);
                    if self.annotative_1070_count == 2 {
                        self.is_annotative = flag != 0;
                    }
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
                    self.has_42 = true;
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
            12 => {
                self.p2[0] = parse_f64(value)?;
                self.has_p2 = true;
            }
            22 => {
                self.p2[1] = parse_f64(value)?;
                self.has_p2 = true;
            }
            32 => {
                self.p2[2] = parse_f64(value)?;
                self.has_p2 = true;
            }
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

    fn resolved_entity_color(&self) -> Option<[f32; 4]> {
        self.truecolor_420
            .and_then(truecolor_to_rgba)
            .or_else(|| self.aci_62.and_then(aci_to_rgba))
    }

    fn build_entity_style(&self) -> Option<CadEntityStyle> {
        let color = self.resolved_entity_color();
        let lineweight_mm = self.lineweight_370.and_then(dxf_lineweight_to_mm);
        let linetype_name = self.linetype_6.clone();
        let linetype = linetype_name
            .as_deref()
            .map(|lt| LineTypePattern::from_dxf_ltype(lt, None));
        let linetype_scale = self.linetype_scale_48.and_then(|s| {
            if (s - 1.0).abs() > 1e-6 {
                Some(s as f32)
            } else {
                None
            }
        });
        let style = CadEntityStyle {
            color,
            lineweight_mm,
            linetype_name,
            linetype,
            linetype_scale,
            fill_pattern: None,
            annotation: None,
        };
        if style.is_empty() {
            None
        } else {
            Some(style)
        }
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
            let color = builder.resolved_entity_color();
            let pt = Vec3::from_array(builder.p0);
            data.points.push(pt, builder.layer.clone());
            data.point_colors.push(color);
            report.layers.entry(builder.layer).or_default().points += 1;
        }
        "LINE" => {
            let style = builder.build_entity_style();
            let poly = Polyline3D {
                vertices: vec![Vec3::from_array(builder.p0), Vec3::from_array(builder.p1)],
                closed: false,
                layer: builder.layer.clone(),
                string_id: None,
            };
            data.strings.polylines.push(poly);
            data.polyline_styles.push(style);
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
            let style = builder.build_entity_style();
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
                data.polyline_styles.push(style);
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
            let entity_style = builder.build_entity_style();
            *active_polyline = Some(LegacyPolylineState {
                layer: builder.layer,
                closed,
                is_3d,
                default_z: builder.p0[2],
                vertices: Vec::new(),
                entity_style,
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
            let color = builder.resolved_entity_color();
            let v0 = Vec3::from_array(builder.p0);
            let v1 = Vec3::from_array(builder.p1);
            let v2 = Vec3::from_array(builder.p2);
            let v3 = Vec3::from_array(builder.p3);
            data.mesh.push_triangle(v0, v1, v2, builder.layer.clone());
            data.mesh_triangle_colors.push(color);
            let mut tri_added = 1usize;
            if builder.has_p3 && v3.distance_3d(v2) > 1e-12 && v3.distance_3d(v0) > 1e-12 {
                // Split 4-vertex quad deterministically into two triangles: (0,1,2) and (0,2,3).
                data.mesh.push_triangle(v0, v2, v3, builder.layer.clone());
                data.mesh_triangle_colors.push(color);
                tri_added += 1;
            }
            report.layers.entry(builder.layer).or_default().triangles += tri_added;
        }
        "TEXT" | "MTEXT" | "ATTRIB" | "ATTDEF" | "DIMENSION" | "MLEADER" | "MULTILEADER" => {
            let mut cleaned = clean_dxf_text(&builder.text_chunks);
            if builder.kind == "DIMENSION" && builder.has_42 && builder.bulge_42.is_finite() {
                let measured = format!("{:.2}", builder.bulge_42);
                if cleaned.is_empty() {
                    cleaned = measured;
                } else if cleaned.contains("<>") {
                    cleaned = cleaned.replace("<>", &measured);
                }
            }
            if !cleaned.is_empty() {
                let pos = match builder.kind.as_str() {
                    "TEXT" | "ATTRIB" | "ATTDEF" => {
                        let use_align =
                            builder.has_p1 && (builder.h_align_72 != 0 || builder.v_align_73 != 0);
                        if use_align {
                            Vec3::from_array(builder.p1)
                        } else {
                            Vec3::from_array(builder.p0)
                        }
                    }
                    "DIMENSION" => {
                        if builder.has_p1 {
                            Vec3::from_array(builder.p1)
                        } else {
                            Vec3::from_array(builder.p0)
                        }
                    }
                    "MLEADER" | "MULTILEADER" => {
                        if builder.has_p2 {
                            Vec3::from_array(builder.p2)
                        } else {
                            Vec3::from_array(builder.p0)
                        }
                    }
                    _ => Vec3::from_array(builder.p0),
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
                    let kind = classify_dxf_text_kind(
                        &builder.kind,
                        builder.is_annotative,
                        &builder.layer,
                        &builder.text_style,
                    );
                    data.texts.push(TextAnnotation {
                        position: pos,
                        text: cleaned,
                        height,
                        rotation_deg,
                        layer: builder.layer.clone(),
                        kind,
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
        data.polyline_styles.push(poly.entity_style);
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

fn classify_dxf_text_kind(
    entity_kind: &str,
    is_annotative: bool,
    layer: &str,
    style: &str,
) -> TextKind {
    if entity_kind != "TEXT" || is_annotative || is_annotation_layer_or_style(layer, style) {
        TextKind::Annotation
    } else {
        TextKind::Text
    }
}

fn is_annotation_layer_or_style(layer: &str, style: &str) -> bool {
    let matches_name = |name: &str| -> bool {
        let lower = name.to_ascii_lowercase();
        if lower.contains("anno") {
            return true;
        }
        lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| {
                matches!(
                    tok,
                    "label"
                        | "labels"
                        | "lbl"
                        | "dim"
                        | "dims"
                        | "dimension"
                        | "note"
                        | "notes"
                        | "callout"
                        | "leader"
                        | "mleader"
                )
            })
    };
    matches_name(layer) || matches_name(style)
}
