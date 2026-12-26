//! Background worker infrastructure with progress reporting and cooperative `AtomicBool`
//! cancellation (`DEC-002`, `DEC-003`).
//!
//! All heavy computations (DXF/CSV import >10 MB, sanitization, CDT, exact TIN-to-TIN volume,
//! Multi-Seam SR, Overdig/Underdig, and cross-section slicing) run off the UI thread so the
//! 3D viewport stays responsive at 60 FPS and jobs can be cancelled cleanly without panic or deadlock.

use havex_domain::{
    AnnotationPlacement, AssetOrigin, ContourLineStyleSpec, CustomOverlaySpec, ElementAnnotation,
    ExportConventions, ExternalLinkStatus, GeoRefCalibration, LayerAuditRecipe, MultiSeamSrReport,
    OverdigReport, OverlayDashStyle, PlanReviewSummaryReport, ProjectMode, SanitizeConfig,
    SanitizeRecipe, UnitSettings, VolumeReport,
};
use havex_geom::{
    boundary_polygons_overlap_2d, build_cdt, clip_tin_to_inclusive_exclusive,
    compute_multi_seam_sr, compute_multi_seam_sr_by_elevation, compute_overdig_underdig,
    compute_plan_review, compute_tin_volume, compute_tin_volume_by_elevation,
    compute_tin_volume_overlaps, drape_polyline_with_density, extract_contours,
    extract_contours_advanced, filter_max_edge_length_scoped, generate_batch_section_lines,
    measure_surface_area_in_polygon, measure_surface_profile, project_to_surface,
    project_to_surface_with_density, slice_multi_seam_section, slice_surface_with_bvh,
    AdvancedContourOptions, BatchSectionConfig, BatchSectionItem, BoundaryFeature, BoundaryPolygon,
    ContourMode, ContourOptions, EdgeLengthMode, EdgeTrimScope, ElevationSlice, FlatBvh,
    MultiSeamGeomResult, MultiSeamSectionResult, OffsetSide, OverdigGeomResult,
    PlanReviewGeomResult, PlanReviewMode, PlanReviewOptions, Polyline3D, SamplingDensityOptions,
    SeamGeomResult, SeamInput, SeamSectionProfile, SeamSectionSpec, SectionPolyline,
    SurfaceAreaInPolygonMetrics, SurfaceProfileMetrics, SurfaceSectionProfile, TextAnnotation,
    TinMesh, TinVolumeOverlapSummary, TinVolumeResult, Vec3, SR_MIN_COAL_TON,
};
use havex_io::{
    adopt_dgn_as_hvxgrp, adopt_external_asset, apply_gps_zip_suffix, compute_file_fingerprint,
    compute_file_sha256, convert_dgn_file_to_hvxgrp, detect_project_folder,
    exclude_boundary_polylines_from_raw, export_havvr_2d_zip, export_havvr_3d_zip,
    export_plan_review_zip, extract_boundary_features_with_mode, index_dgn_file,
    inspect_hvxgrp_file, list_project_workspace_entries, load_project, read_ascii_file,
    read_dgn_file, read_dxf_file, resolve_asset_path, restore_from_trash,
    safe_write_bytes_with_backup, sanitize_raw_data, save_project, upsert_surfaces_into_hvxsfc,
    write_batch_sections_csv_with_options, write_batch_sections_dxf, write_contours_dxf_with_mode,
    write_multi_seam_sr_csv_with_options, write_overdig_report_csv_with_options,
    write_section_csv_with_options, write_section_dxf, write_tin_dxf_3dface_with_breaklines,
    write_volume_report_csv_with_options, AdoptTargetFolder, AsciiFormatConfig, BoundaryHoleMode,
    CadEntityStyle, ContourDxfMode, DgnReadOptions, DiagnosticReport, DxfReadOptions,
    ExtraSectionSurfaceInput, FileFingerprint, Havvr2dExportInput, Havvr2dLayerSpec,
    Havvr3dExportInput, Havvr3dSurfaceInput, HavvrPackageExportResult, HvxGrpIndex, HvxSfcIndex,
    HvxSfcSurfaceEntry, HvxSfcSurfaceInput, IoError, LineTypePattern, PlanReviewExportInput,
    PlanReviewExportResult, ProjectBundle, ProjectFsEntry, ProjectOpenKind, RawImportData,
    RestoreOutcome, SafeWriteOptions, SectionDxfOptions, SurfaceConflictPolicy,
    DEFAULT_MAX_BACKUPS,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Instant;

/// Payload tuple for an extra TIN surface exported into Havvr Viewer's cross-section (`(name, color_hex, dash, tin)`).
pub type ExtraSectionSurfacePayload = (String, String, OverlayDashStyle, Arc<TinMesh>);

/// Payload for a standalone Havvr 3D TIN surface export.
pub struct Havvr3dSurfacePayload {
    pub name: String,
    pub color_hex: String,
    pub dash: OverlayDashStyle,
    pub group: Option<String>,
    pub tin: Arc<TinMesh>,
}

/// Identifies an external asset target for Import into Project, Unlock/Lock, or Relink actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalTargetRef {
    Surface(String),
    Boundary(String),
    CadGroup(String),
    ExternalLink(String),
}

/// Surface elevation operation kind dispatched for heavy TIN surfaces in E4 edit tools.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EditSurfaceOpKind {
    Drape {
        insert_edge_intersections: bool,
        create_new: bool,
        sampling_density_m: f64,
    },
    ProjectToSurface {
        angle_deg: f64,
        side: OffsetSide,
        create_new: bool,
        insert_edge_intersections: bool,
        sampling_density_m: f64,
    },
}

/// Entity geometry input sent to the background worker for E4 Drape / Project › To Surface.
#[derive(Debug, Clone)]
pub enum EditSurfaceEntityInput {
    Point {
        source_layer_id: String,
        entity_id: u64,
        position: Vec3,
    },
    Polyline {
        source_layer_id: String,
        entity_id: u64,
        vertices: Vec<Vec3>,
        closed: bool,
    },
}

/// Entity geometry output returned by the background worker for E4 Drape / Project › To Surface.
#[derive(Debug, Clone)]
pub enum EditSurfaceEntityOutput {
    Point {
        source_layer_id: String,
        entity_id: u64,
        position: Vec3,
    },
    Polyline {
        source_layer_id: String,
        entity_id: u64,
        vertices: Vec<Vec3>,
    },
}

/// Progress update emitted from a background worker to the UI thread.
#[derive(Debug, Clone)]
pub struct JobProgress {
    pub job_id: u64,
    /// Progress fraction clamped to `[0.0, 1.0]`.
    pub fraction: f32,
    pub stage: String,
    pub message: String,
}

/// Named polygon boundary passed to per-polygon volume calculations.
#[derive(Debug, Clone)]
pub struct NamedBoundaryInput {
    pub feature_id: u32,
    pub name: String,
    pub polygon: BoundaryPolygon,
}

/// Per-polygon (and optional per-elevation-bench) Cut/Fill result row.
#[derive(Debug, Clone)]
pub struct CutFillRowResult {
    pub feature_id: Option<u32>,
    pub name: String,
    pub bench_label: Option<String>,
    pub min_z: Option<f64>,
    pub max_z: Option<f64>,
    pub result: TinVolumeResult,
}

/// Per-polygon (and optional per-elevation-bench) Multi-Seam SR result row.
#[derive(Debug, Clone)]
pub struct MultiSeamRowResult {
    pub feature_id: Option<u32>,
    pub name: String,
    pub bench_label: Option<String>,
    pub min_z: Option<f64>,
    pub max_z: Option<f64>,
    pub result: MultiSeamGeomResult,
}

/// Per-polygon Overdig/Underdig result row.
#[derive(Debug, Clone)]
pub struct OverdigRowResult {
    pub feature_id: Option<u32>,
    pub name: String,
    pub result: OverdigGeomResult,
}

/// Detect all pairwise overlapping 2D boundary polygons (strictly positive interior overlap).
pub fn detect_boundary_overlaps(boundaries: &[NamedBoundaryInput]) -> Vec<String> {
    let mut warnings = Vec::new();
    for i in 0..boundaries.len() {
        for j in (i + 1)..boundaries.len() {
            if boundary_polygons_overlap_2d(&boundaries[i].polygon, &boundaries[j].polygon) {
                warnings.push(format!(
                    "'{}' (#{}) overlaps '{}' (#{})",
                    boundaries[i].name,
                    boundaries[i].feature_id,
                    boundaries[j].name,
                    boundaries[j].feature_id
                ));
            }
        }
    }
    warnings
}

/// Compute exact pairwise and total (`Sum - Union`) overlap volumes when `boundaries.len() >= 2`.
///
/// Returns `(Some(summary), None)` on success, `(None, Some(err_msg))` on a non-fatal engine
/// error, or `(None, None)` when fewer than 2 boundaries are provided.
pub fn compute_cut_fill_overlap_summary(
    top: &TinMesh,
    bottom: &TinMesh,
    boundaries: &[NamedBoundaryInput],
) -> (Option<TinVolumeOverlapSummary>, Option<String>) {
    if boundaries.len() < 2 {
        return (None, None);
    }
    let polys: Vec<BoundaryPolygon> = boundaries.iter().map(|b| b.polygon.clone()).collect();
    match compute_tin_volume_overlaps(top, bottom, &polys) {
        Ok(summary) => (Some(summary), None),
        Err(err) => (None, Some(err.to_string())),
    }
}

/// Aggregate per-polygon Cut/Fill rows into a combined summary total.
pub fn aggregate_cut_fill_rows(rows: &[CutFillRowResult]) -> TinVolumeResult {
    let mut total = TinVolumeResult::default();
    let mut boundary_sum = 0.0;
    let mut any_boundary = false;
    for row in rows {
        let r = row.result;
        total.cut_volume_bcm += r.cut_volume_bcm;
        total.fill_volume_bcm += r.fill_volume_bcm;
        total.net_volume_bcm += r.net_volume_bcm;
        total.cut_area_m2 += r.cut_area_m2;
        total.fill_area_m2 += r.fill_area_m2;
        total.coplanar_area_m2 += r.coplanar_area_m2;
        total.covered_area_m2 += r.covered_area_m2;
        if let Some(ba) = r.boundary_area_m2 {
            boundary_sum += ba;
            any_boundary = true;
        }
        total.uncovered_area_m2 += r.uncovered_area_m2;
    }
    if any_boundary {
        total.boundary_area_m2 = Some(boundary_sum);
    }
    total
}

/// Aggregate per-polygon Multi-Seam SR rows into a combined summary total.
pub fn aggregate_multi_seam_rows(rows: &[MultiSeamRowResult]) -> MultiSeamGeomResult {
    let Some(first) = rows.first() else {
        return MultiSeamGeomResult {
            total_excavation_bcm: 0.0,
            total_coal_bcm: 0.0,
            total_coal_ton: 0.0,
            waste_bcm: 0.0,
            stripping_ratio: None,
            global_covered_area_m2: 0.0,
            cut_footprint_area_m2: 0.0,
            boundary_area_m2: None,
            global_uncovered_area_m2: 0.0,
            seams: Vec::new(),
            warnings: Vec::new(),
        };
    };
    if rows.len() == 1 {
        return first.result.clone();
    }

    let mut total_excavation_bcm = 0.0;
    let mut total_coal_bcm = 0.0;
    let mut total_coal_ton = 0.0;
    let mut waste_bcm = 0.0;
    let mut global_covered_area_m2 = 0.0;
    let mut cut_footprint_area_m2 = 0.0;
    let mut boundary_sum = 0.0;
    let mut any_boundary = false;
    let mut global_uncovered_area_m2 = 0.0;
    let mut seams: Vec<SeamGeomResult> = first
        .result
        .seams
        .iter()
        .map(|s| SeamGeomResult {
            name: s.name.clone(),
            sg: s.sg,
            recovery: s.recovery,
            cot: s.cot,
            coal_volume_bcm: 0.0,
            coal_tonnage_mt: 0.0,
            coal_area_m2: 0.0,
            below_cot_volume_bcm: 0.0,
            below_cot_area_m2: 0.0,
            seam_covered_area_m2: 0.0,
            seam_uncovered_area_m2: 0.0,
            inverted_area_m2: 0.0,
            overlap_clamped_area_m2: 0.0,
        })
        .collect();
    let mut warnings = Vec::new();

    for row in rows {
        let r = &row.result;
        total_excavation_bcm += r.total_excavation_bcm;
        total_coal_bcm += r.total_coal_bcm;
        total_coal_ton += r.total_coal_ton;
        waste_bcm += r.waste_bcm;
        global_covered_area_m2 += r.global_covered_area_m2;
        cut_footprint_area_m2 += r.cut_footprint_area_m2;
        if let Some(ba) = r.boundary_area_m2 {
            boundary_sum += ba;
            any_boundary = true;
        }
        global_uncovered_area_m2 += r.global_uncovered_area_m2;
        for (acc, s) in seams.iter_mut().zip(r.seams.iter()) {
            acc.coal_volume_bcm += s.coal_volume_bcm;
            acc.coal_tonnage_mt += s.coal_tonnage_mt;
            acc.coal_area_m2 += s.coal_area_m2;
            acc.below_cot_volume_bcm += s.below_cot_volume_bcm;
            acc.below_cot_area_m2 += s.below_cot_area_m2;
            acc.seam_covered_area_m2 += s.seam_covered_area_m2;
            acc.seam_uncovered_area_m2 += s.seam_uncovered_area_m2;
            acc.inverted_area_m2 += s.inverted_area_m2;
            acc.overlap_clamped_area_m2 += s.overlap_clamped_area_m2;
        }
        warnings.extend(r.warnings.iter().cloned());
    }

    let stripping_ratio = if total_coal_ton > SR_MIN_COAL_TON {
        Some(waste_bcm / total_coal_ton)
    } else {
        None
    };

    MultiSeamGeomResult {
        total_excavation_bcm,
        total_coal_bcm,
        total_coal_ton,
        waste_bcm,
        stripping_ratio,
        global_covered_area_m2,
        cut_footprint_area_m2,
        boundary_area_m2: any_boundary.then_some(boundary_sum),
        global_uncovered_area_m2,
        seams,
        warnings,
    }
}

/// Aggregate per-polygon Overdig/Underdig rows into a combined summary total.
pub fn aggregate_overdig_rows(rows: &[OverdigRowResult], tolerance_m: f64) -> OverdigGeomResult {
    let mut total = OverdigGeomResult {
        tolerance_m,
        ..OverdigGeomResult::default()
    };
    let mut boundary_sum = 0.0;
    let mut any_boundary = false;
    let mut weighted_mean_sum = 0.0;
    let mut min_dz: Option<f64> = None;
    let mut max_dz: Option<f64> = None;

    for row in rows {
        let r = row.result;
        total.overdig_area_m2 += r.overdig_area_m2;
        total.overdig_volume_bcm += r.overdig_volume_bcm;
        total.overdig_excess_beyond_tol_bcm += r.overdig_excess_beyond_tol_bcm;
        total.on_grade_area_m2 += r.on_grade_area_m2;
        total.on_grade_net_volume_bcm += r.on_grade_net_volume_bcm;
        total.underdig_area_m2 += r.underdig_area_m2;
        total.underdig_volume_bcm += r.underdig_volume_bcm;
        total.underdig_excess_beyond_tol_bcm += r.underdig_excess_beyond_tol_bcm;
        total.covered_area_m2 += r.covered_area_m2;
        if let Some(ba) = r.boundary_area_m2 {
            boundary_sum += ba;
            any_boundary = true;
        }
        total.uncovered_area_m2 += r.uncovered_area_m2;
        if let Some(m) = r.mean_dz_m {
            weighted_mean_sum += m * r.covered_area_m2;
        }
        if let Some(lo) = r.min_dz_m {
            min_dz = Some(min_dz.map_or(lo, |cur| cur.min(lo)));
        }
        if let Some(hi) = r.max_dz_m {
            max_dz = Some(max_dz.map_or(hi, |cur| cur.max(hi)));
        }
    }
    if any_boundary {
        total.boundary_area_m2 = Some(boundary_sum);
    }
    total.min_dz_m = min_dz;
    total.max_dz_m = max_dz;
    total.mean_dz_m = if total.covered_area_m2 > 0.0 {
        Some(weighted_mean_sum / total.covered_area_m2)
    } else {
        None
    };
    total
}

/// Shared seam input passed onto a background worker thread for Multi-Seam SR calculation.
#[derive(Debug, Clone)]
pub struct OwnedSeamSrInput {
    pub name: String,
    pub roof: Arc<TinMesh>,
    pub floor: Arc<TinMesh>,
    pub sg: f64,
    pub recovery: f64,
    pub cot: f64,
}

/// Shared seam input passed onto a background worker thread for cross-section slicing.
#[derive(Debug, Clone)]
pub struct OwnedSeamSectionInput {
    pub name: String,
    pub roof: Arc<TinMesh>,
    pub roof_bvh: Arc<FlatBvh>,
    pub floor: Arc<TinMesh>,
    pub floor_bvh: Arc<FlatBvh>,
}

/// Shared extra surface input for simultaneous cross-section slicing.
#[derive(Debug, Clone)]
pub struct OwnedSurfaceSectionInput {
    pub id: String,
    pub name: String,
    pub color: [f32; 4],
    pub mesh: Arc<TinMesh>,
    pub bvh: Arc<FlatBvh>,
}

/// Export job payload executed on the background worker (M6.3).
pub enum ExportJobKind {
    TinDxf {
        mesh: Arc<TinMesh>,
        layer_name: String,
        breakline_layer: Option<String>,
    },
    ContoursDxf {
        mesh: Arc<TinMesh>,
        options: ContourOptions,
        major_layer: String,
        minor_layer: String,
        mode: ContourDxfMode,
    },
    SingleSectionDxf {
        profiles: Vec<SurfaceSectionProfile>,
        options: SectionDxfOptions,
    },
    BatchSectionsDxf {
        items: Vec<BatchSectionItem>,
        options: SectionDxfOptions,
    },
    SingleSectionCsv {
        section_id: String,
        station_m: Option<f64>,
        profiles: Vec<SurfaceSectionProfile>,
        seams: Vec<SeamSectionProfile>,
        export: ExportConventions,
    },
    BatchSectionsCsv {
        items: Vec<BatchSectionItem>,
        export: ExportConventions,
    },
    CutFillCsv {
        report: VolumeReport,
        units: UnitSettings,
        export: ExportConventions,
    },
    MultiSeamSrCsv {
        report: MultiSeamSrReport,
        units: UnitSettings,
        export: ExportConventions,
    },
    OverdigCsv {
        report: OverdigReport,
        units: UnitSettings,
        export: ExportConventions,
    },
}

/// Per-CAD-layer payload produced when importing a DXF/CSV/`.dat` file into `CAD Layers`.
#[derive(Debug, Clone)]
pub struct CadLayerPayload {
    pub layer_name: String,
    pub raw_data: RawImportData,
    pub features: Vec<BoundaryFeature>,
}

/// Split a parsed [`RawImportData`] deterministically by CAD layer name.
pub fn split_raw_data_by_layer(
    raw: RawImportData,
    fallback_name: &str,
) -> Vec<(String, RawImportData)> {
    use std::collections::{BTreeMap, HashMap};

    let norm = |name: &str| -> String {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            fallback_name.to_string()
        } else {
            trimmed.to_string()
        }
    };

    let mut by_layer: BTreeMap<String, RawImportData> = BTreeMap::new();

    let mut pt_colors_iter = raw.point_colors.into_iter();
    for (idx, pt) in raw.points.points.into_iter().enumerate() {
        let pcol = pt_colors_iter.next().unwrap_or(None);
        let lname = raw
            .points
            .layers
            .get(idx)
            .map(|s| norm(s))
            .unwrap_or_else(|| fallback_name.to_string());
        let entry = by_layer.entry(lname).or_default();
        // Omit per-point layer Strings once split by layer (saves ~48-56 B/point on huge DXFs).
        let pt_pos = entry.points.points.len();
        entry.points.points.push(pt);
        if pcol.is_some() {
            if entry.point_colors.len() < pt_pos {
                entry.point_colors.resize(pt_pos, None);
            }
            entry.point_colors.push(pcol);
        } else if !entry.point_colors.is_empty() {
            entry.point_colors.push(None);
        }
    }

    let mut poly_styles_iter = raw.polyline_styles.into_iter();
    for poly in raw.strings.polylines {
        let pstyle = poly_styles_iter.next().unwrap_or(None);
        let lname = norm(&poly.layer);
        let entry = by_layer.entry(lname).or_default();
        let poly_pos = entry.strings.polylines.len();
        entry.strings.polylines.push(poly);
        if pstyle.is_some() {
            if entry.polyline_styles.len() < poly_pos {
                entry.polyline_styles.resize(poly_pos, None);
            }
            entry.polyline_styles.push(pstyle);
        } else if !entry.polyline_styles.is_empty() {
            entry.polyline_styles.push(None);
        }
    }

    if !raw.mesh.triangles.is_empty() {
        let mut layer_vtx_maps: HashMap<String, HashMap<u32, u32>> = HashMap::new();
        let mut tri_colors_iter = raw.mesh_triangle_colors.into_iter();
        for (tri_idx, tri) in raw.mesh.triangles.into_iter().enumerate() {
            let tcol = tri_colors_iter.next().unwrap_or(None);
            let lname = raw
                .mesh
                .layers
                .get(tri_idx)
                .map(|s| norm(s))
                .unwrap_or_else(|| fallback_name.to_string());
            let entry = by_layer.entry(lname.clone()).or_default();
            let vmap = layer_vtx_maps.entry(lname.clone()).or_default();
            let mut mapped = [0u32; 3];
            let mut valid = true;
            for (slot, &old_v) in tri.iter().enumerate() {
                if let Some(&new_v) = vmap.get(&old_v) {
                    mapped[slot] = new_v;
                } else if let Some(&pt) = raw.mesh.vertices.get(old_v as usize) {
                    let new_v = entry.mesh.vertices.len() as u32;
                    entry.mesh.vertices.push(pt);
                    vmap.insert(old_v, new_v);
                    mapped[slot] = new_v;
                } else {
                    valid = false;
                    break;
                }
            }
            if valid {
                // Omit per-triangle layer Strings once split by layer (saves ~48-56 B/tri).
                let tri_pos = entry.mesh.triangles.len();
                entry.mesh.triangles.push(mapped);
                if tcol.is_some() {
                    if entry.mesh_triangle_colors.len() < tri_pos {
                        entry.mesh_triangle_colors.resize(tri_pos, None);
                    }
                    entry.mesh_triangle_colors.push(tcol);
                } else if !entry.mesh_triangle_colors.is_empty() {
                    entry.mesh_triangle_colors.push(None);
                }
            }
        }
    }

    for txt in raw.texts {
        let lname = norm(&txt.layer);
        by_layer.entry(lname).or_default().texts.push(txt);
    }

    // Preserve per-layer CAD style metadata (color, lineweight, linetype) from DXF TABLES.
    if !raw.layer_styles.is_empty() {
        let mut lower_lookup: HashMap<String, String> =
            HashMap::with_capacity(raw.layer_styles.len());
        for k in raw.layer_styles.keys() {
            lower_lookup.insert(k.to_ascii_lowercase(), k.clone());
        }
        for (lname, entry) in &mut by_layer {
            if let Some(style) = raw.layer_styles.get(lname) {
                entry.layer_styles.insert(lname.clone(), style.clone());
            } else if let Some(orig_key) = lower_lookup.get(&lname.to_ascii_lowercase()) {
                if let Some(style) = raw.layer_styles.get(orig_key) {
                    entry.layer_styles.insert(lname.clone(), style.clone());
                }
            }
        }
    }

    by_layer.into_iter().collect()
}

/// Request payload dispatched to [`WorkerManager`].
pub enum JobRequest {
    ImportCadFile {
        path: PathBuf,
        target_group: Option<String>,
    },
    ImportSurface {
        path: PathBuf,
    },
    ImportBoundary {
        path: PathBuf,
    },
    ComputeCutFill {
        top_name: String,
        top: Arc<TinMesh>,
        bottom_name: String,
        bottom: Arc<TinMesh>,
        boundaries: Vec<NamedBoundaryInput>,
        elevation_slices: Option<Vec<ElevationSlice>>,
    },
    ComputeMultiSeamSr {
        topo_name: String,
        topo: Arc<TinMesh>,
        pit_base_name: String,
        pit_base: Arc<TinMesh>,
        seams: Vec<OwnedSeamSrInput>,
        boundaries: Vec<NamedBoundaryInput>,
        elevation_slices: Option<Vec<ElevationSlice>>,
    },
    ComputeOverdig {
        actual_name: String,
        actual: Arc<TinMesh>,
        design_name: String,
        design: Arc<TinMesh>,
        tolerance_m: f64,
        boundaries: Vec<NamedBoundaryInput>,
    },
    SliceCrossSection {
        line: SectionPolyline,
        topo: Option<(String, Arc<TinMesh>, Arc<FlatBvh>)>,
        pit_base: Option<(String, Arc<TinMesh>, Arc<FlatBvh>)>,
        seams: Vec<OwnedSeamSectionInput>,
        extra_surfaces: Vec<OwnedSurfaceSectionInput>,
    },
    RunBatchSection {
        baseline: SectionPolyline,
        config: BatchSectionConfig,
        topo: Option<(String, Arc<TinMesh>, Arc<FlatBvh>)>,
        pit_base: Option<(String, Arc<TinMesh>, Arc<FlatBvh>)>,
        seams: Vec<OwnedSeamSectionInput>,
        extra_surfaces: Vec<OwnedSurfaceSectionInput>,
    },
    SaveProject {
        project_dir: PathBuf,
        bundle: Box<ProjectBundle>,
        silent: bool,
    },
    LoadProject {
        project_dir: PathBuf,
    },
    ScanProjectWorkspace {
        project_root: PathBuf,
        mode: ProjectMode,
        external_links: Vec<(String, AssetOrigin)>,
    },
    AdoptExternalAsset {
        target: ExternalTargetRef,
        project_root: PathBuf,
        mode: ProjectMode,
        source_path: PathBuf,
        target_folder: AdoptTargetFolder,
        subfolder: Option<String>,
        file_name_override: Option<String>,
    },
    ConvertProjectDgnToHvxgrp {
        project_root: PathBuf,
        mode: ProjectMode,
        dgn_path: PathBuf,
        hvxgrp_path: PathBuf,
        backup_dir: Option<PathBuf>,
    },
    SaveDesignBytes {
        layer_id: Option<String>,
        target_path: PathBuf,
        bytes: Vec<u8>,
        source_origin: Option<AssetOrigin>,
        backup_dir: Option<PathBuf>,
        max_backups: usize,
        expected_fingerprint: Option<FileFingerprint>,
        new_internal_origin: Option<AssetOrigin>,
        refresh_project_root: Option<(PathBuf, ProjectMode)>,
    },
    ExportFile {
        path: PathBuf,
        description: String,
        kind: Box<ExportJobKind>,
    },
    /// Build a TIN surface from a CAD layer or external file, bake optional edge trimming
    /// and boundary cropping, and persist into a `.hvxsfc` surface group container.
    BuildAndSaveSurface {
        source: Box<BuildSurfaceSourcePayload>,
        options: BakeSurfaceOptions,
        target_hvxsfc_path: Option<PathBuf>,
        target_group_name: String,
        project_dir: Option<PathBuf>,
        project_mode: ProjectMode,
        backup_dir: Option<PathBuf>,
    },
    /// Run Exact 3-Surface TIN-to-TIN Plan Review (Cut-Only or Fill-Only).
    RunPlanReview {
        mode: PlanReviewMode,
        period_label: String,
        topo_prev: Arc<TinMesh>,
        design: Arc<TinMesh>,
        topo_actual: Arc<TinMesh>,
        tolerance_m: f64,
        dz_interval_m: f64,
        dz_min_m: f64,
        dz_max_m: f64,
        eval_boundary: Option<BoundaryPolygon>,
        blocks: Vec<BoundaryFeature>,
    },
    /// Export Plan Review 4-file Report ZIP or 5-file Havvr Viewer (`rc-viewer/2`) ZIP.
    ExportPlanReviewZip {
        out_zip: PathBuf,
        report: Box<PlanReviewSummaryReport>,
        topo_prev: Arc<TinMesh>,
        design: Arc<TinMesh>,
        topo_actual: Arc<TinMesh>,
        dz_interval_m: f64,
        dz_min_m: f64,
        dz_max_m: f64,
        show_topo_contours: bool,
        contour_minor_interval_m: f64,
        contour_major_interval_m: f64,
        eval_boundary: Option<BoundaryPolygon>,
        master_blocks: Vec<BoundaryFeature>,
        design_lines: Vec<(Vec<[f64; 2]>, String)>,
        design_source_dxf: Option<PathBuf>,
        custom_overlays: Vec<CustomOverlaySpec>,
        extra_section_surfaces: Vec<ExtraSectionSurfacePayload>,
        input_filenames: BTreeMap<String, String>,
        include_viewer: bool,
        geo_ref: Option<GeoRefCalibration>,
    },
    /// Export standalone Havvr 2D vector layers package (`reference_model.json` inside `.zip`).
    ExportHavvr2dZip {
        out_zip: PathBuf,
        title: String,
        layers: Vec<Havvr2dLayerSpec>,
        geo_ref: Option<GeoRefCalibration>,
    },
    /// Export standalone Havvr 3D TIN surfaces package (`havvr_3d.json` inside `.zip`).
    ExportHavvr3dZip {
        out_zip: PathBuf,
        title: String,
        surfaces: Vec<Havvr3dSurfacePayload>,
        geo_ref: Option<GeoRefCalibration>,
    },
    /// Restore a large entry from Project Trash (`.havex/trash/`) off the UI thread.
    RestoreFromTrash {
        project_root: PathBuf,
        trash_id: String,
        safe_opts: SafeWriteOptions,
    },
    /// Compute Analyse reference-surface profile and optional closed-polygon TIN surface area off UI thread.
    ComputeAnalyseSurfaceMetrics {
        generation: u64,
        surface_id: String,
        surface_name: String,
        tin: Arc<TinMesh>,
        bvh: Arc<FlatBvh>,
        line: SectionPolyline,
        polygon: Option<BoundaryPolygon>,
        grade_threshold_percent: f64,
    },
    /// Run E4 Drape or Project › To Surface on a heavy TIN (>20,000 triangles) off the UI thread.
    RunEditSurfaceOp {
        layer_id: String,
        surface_name: String,
        op: EditSurfaceOpKind,
        tin: Arc<TinMesh>,
        bvh: Arc<FlatBvh>,
        entities: Vec<EditSurfaceEntityInput>,
    },
    /// Generate contour CAD lines from a Surface TIN or CAD layer(s) (`Home › Graphics › Contour`).
    GenerateContours {
        source: Box<ContourJobSource>,
        options: AdvancedContourOptions,
        style: ContourJobStyleConfig,
        output_group_name: String,
        output_layer_name: String,
        append: bool,
        close_on_finish: bool,
    },
}

/// Source geometry input for [`JobRequest::GenerateContours`].
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum ContourJobSource {
    Surface {
        name: String,
        tin: Arc<TinMesh>,
    },
    CadLayers {
        layer_names: Vec<String>,
        raw: RawImportData,
        trim_max_edge_enabled: bool,
        trim_max_edge_length_m: f64,
        trim_edge_3d: bool,
        trim_preserve_breaklines: bool,
        trim_boundary_only: bool,
    },
}

/// Visual styling and element-annotation configuration for [`JobRequest::GenerateContours`].
#[derive(Debug, Clone)]
pub struct ContourJobStyleConfig {
    pub major_style: ContourLineStyleSpec,
    pub minor_style: ContourLineStyleSpec,
    pub value_style: ContourLineStyleSpec,
    pub use_colour_palette: bool,
    pub annotate_contours: bool,
    pub annotation_placement: AnnotationPlacement,
    pub annotation_offset: f32,
    pub annotation_spacing_m: f64,
    pub annotation_font_size: f32,
    pub annotation_orient_along_line: bool,
}

impl JobRequest {
    /// Returns `true` if this job writes, renames, or deletes files on disk and therefore
    /// must never be dropped/raced by a subsequent `WorkerManager::submit`.
    pub const fn is_disk_mutating(&self) -> bool {
        matches!(
            self,
            Self::SaveProject { .. }
                | Self::SaveDesignBytes { .. }
                | Self::BuildAndSaveSurface { .. }
                | Self::AdoptExternalAsset { .. }
                | Self::ConvertProjectDgnToHvxgrp { .. }
                | Self::ExportFile { .. }
                | Self::ExportPlanReviewZip { .. }
                | Self::ExportHavvr2dZip { .. }
                | Self::ExportHavvr3dZip { .. }
                | Self::RestoreFromTrash { .. }
        )
    }
}

/// Source input payload for [`JobRequest::BuildAndSaveSurface`].
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum BuildSurfaceSourcePayload {
    CadLayer {
        cad_layer_id: String,
        source_layer_name: String,
        raw: RawImportData,
        source_path: Option<PathBuf>,
        source_sha256: Option<String>,
    },
    ExternalFile {
        path: PathBuf,
    },
}

/// Baked geometry & persistence options for [`JobRequest::BuildAndSaveSurface`].
#[derive(Debug, Clone)]
pub struct BakeSurfaceOptions {
    pub surface_name: String,
    pub solid_color: [f32; 4],
    pub conflict_policy: SurfaceConflictPolicy,
    pub trim_max_edge_enabled: bool,
    pub trim_max_edge_length_m: f64,
    pub trim_preserve_breaklines: bool,
    pub trim_boundary_only: bool,
    pub crop_polygons: Vec<BoundaryPolygon>,
    pub exclude_polygons: Vec<BoundaryPolygon>,
}

/// Successful payload returned by a background job.
#[allow(clippy::large_enum_variant)]
pub enum JobResult {
    CadFileImported {
        file_name: String,
        target_group: Option<String>,
        source_path: PathBuf,
        source_sha256: Option<String>,
        layers: Vec<CadLayerPayload>,
        report: DiagnosticReport,
        elapsed_ms: f64,
    },
    SurfaceImported {
        name: String,
        source_path: PathBuf,
        source_sha256: Option<String>,
        tin: TinMesh,
        texts: Vec<TextAnnotation>,
        report: DiagnosticReport,
        warnings: usize,
        hard_warnings: usize,
        elapsed_ms: f64,
    },
    BoundaryImported {
        name: String,
        source_path: PathBuf,
        source_sha256: Option<String>,
        features: Vec<BoundaryFeature>,
        texts: Vec<TextAnnotation>,
        report: DiagnosticReport,
        elapsed_ms: f64,
    },
    CutFillComputed {
        top_name: String,
        bottom_name: String,
        rows: Vec<CutFillRowResult>,
        result: TinVolumeResult,
        overlap_warnings: Vec<String>,
        overlap_summary: Option<TinVolumeOverlapSummary>,
        overlap_error: Option<String>,
        elapsed_ms: f64,
    },
    MultiSeamSrComputed {
        topo_name: String,
        pit_base_name: String,
        rows: Vec<MultiSeamRowResult>,
        result: MultiSeamGeomResult,
        overlap_warnings: Vec<String>,
        elapsed_ms: f64,
    },
    OverdigComputed {
        actual_name: String,
        design_name: String,
        rows: Vec<OverdigRowResult>,
        result: OverdigGeomResult,
        overlap_warnings: Vec<String>,
        elapsed_ms: f64,
    },
    CrossSectionSliced {
        result: MultiSeamSectionResult,
        extra_profiles: Vec<(String, [f32; 4], SurfaceSectionProfile)>,
        elapsed_ms: f64,
    },
    BatchSectionComputed {
        items: Vec<BatchSectionItem>,
        extra_profiles_per_item: Vec<Vec<(String, [f32; 4], SurfaceSectionProfile)>>,
        elapsed_ms: f64,
    },
    ProjectSaved {
        project_dir: PathBuf,
        layer_count: usize,
        workspace_entries: Vec<ProjectFsEntry>,
        elapsed_ms: f64,
        silent: bool,
    },
    ProjectLoaded {
        project_dir: PathBuf,
        open_kind: ProjectOpenKind,
        bundle: Box<ProjectBundle>,
        workspace_entries: Vec<ProjectFsEntry>,
        elapsed_ms: f64,
    },
    WorkspaceScanned {
        project_root: PathBuf,
        entries: Vec<ProjectFsEntry>,
        external_link_statuses: BTreeMap<String, ExternalLinkStatus>,
        elapsed_ms: f64,
    },
    ExternalAssetAdopted {
        target: ExternalTargetRef,
        old_source_path: PathBuf,
        new_origin: AssetOrigin,
        new_abs_path: PathBuf,
        new_fingerprint: Option<FileFingerprint>,
        workspace_entries: Vec<ProjectFsEntry>,
        elapsed_ms: f64,
    },
    ProjectDgnConvertedToHvxgrp {
        old_dgn_path: PathBuf,
        new_hvxgrp_path: PathBuf,
        new_origin: AssetOrigin,
        new_index: HvxGrpIndex,
        new_fingerprint: FileFingerprint,
        workspace_entries: Vec<ProjectFsEntry>,
        elapsed_ms: f64,
    },
    DesignBytesSaved {
        layer_id: Option<String>,
        path: PathBuf,
        new_fingerprint: FileFingerprint,
        new_internal_origin: Option<AssetOrigin>,
        workspace_entries: Option<Vec<ProjectFsEntry>>,
        elapsed_ms: f64,
    },
    DesignSaveBlockedReadOnly {
        layer_id: Option<String>,
        path: PathBuf,
        bytes: Vec<u8>,
        message: String,
    },
    DesignSaveConflict {
        layer_id: Option<String>,
        path: PathBuf,
        bytes: Vec<u8>,
        message: String,
    },
    FileExported {
        path: PathBuf,
        description: String,
        elapsed_ms: f64,
    },
    SurfaceBuiltAndSaved {
        surface_name: String,
        target_group_name: String,
        cad_layer_id: Option<String>,
        source_layer_name: Option<String>,
        solid_color: [f32; 4],
        tin: TinMesh,
        bvh: FlatBvh,
        hvxsfc_path: Option<PathBuf>,
        hvxsfc_index: Option<HvxSfcIndex>,
        hvxsfc_entry: Option<HvxSfcSurfaceEntry>,
        audit_recipe: Option<LayerAuditRecipe>,
        report: DiagnosticReport,
        warnings: usize,
        hard_warnings: usize,
        workspace_entries: Option<Vec<ProjectFsEntry>>,
        elapsed_ms: f64,
    },
    PlanReviewDone {
        geom: Box<PlanReviewGeomResult>,
        summary: Box<PlanReviewSummaryReport>,
        elapsed_ms: f64,
    },
    PlanReviewExportDone {
        result: PlanReviewExportResult,
        elapsed_ms: f64,
    },
    Havvr2dExportDone {
        result: HavvrPackageExportResult,
        elapsed_ms: f64,
    },
    Havvr3dExportDone {
        result: HavvrPackageExportResult,
        elapsed_ms: f64,
    },
    TrashRestored {
        outcome: RestoreOutcome,
        elapsed_ms: f64,
    },
    AnalyseSurfaceMetrics {
        generation: u64,
        surface_id: String,
        surface_name: String,
        profile: SurfaceSectionProfile,
        profile_metrics: SurfaceProfileMetrics,
        surface_area_metrics: Option<SurfaceAreaInPolygonMetrics>,
        elapsed_ms: f64,
    },
    EditSurfaceOp {
        layer_id: String,
        surface_name: String,
        op: EditSurfaceOpKind,
        outputs: Vec<EditSurfaceEntityOutput>,
        outside_vertex_count: usize,
        inserted_vertex_count: usize,
        elapsed_ms: f64,
    },
    ContoursGenerated {
        output_group_name: String,
        output_layer_name: String,
        append: bool,
        close_on_finish: bool,
        raw: RawImportData,
        level_count: usize,
        polyline_count: usize,
        effective_interval: Option<f64>,
        elapsed_ms: f64,
    },
}

/// Terminal outcome emitted when a background job finishes, cancels, or errors.
pub enum JobOutcome {
    Completed { job_id: u64, result: Box<JobResult> },
    Cancelled { job_id: u64, stage: String },
    Failed { job_id: u64, error: String },
}

/// Live UI status for the currently running background job.
#[derive(Debug, Clone)]
pub struct ActiveJobStatus {
    pub job_id: u64,
    pub label: String,
    pub fraction: f32,
    pub stage: String,
    pub message: String,
    pub cancel_requested: bool,
}

/// Handle to a running background job with cooperative cancellation.
struct RunningJob {
    job_id: u64,
    disk_mutating: bool,
    cancel_token: Arc<AtomicBool>,
    progress_rx: mpsc::Receiver<JobProgress>,
    outcome_rx: mpsc::Receiver<JobOutcome>,
}

/// Manages background jobs executed on the `rayon` thread pool with non-blocking polling,
/// cooperative `AtomicBool` cancellation, and serialization of disk-mutating jobs.
pub struct WorkerManager {
    next_job_id: u64,
    running: Option<RunningJob>,
    queued: std::collections::VecDeque<(String, JobRequest)>,
}

impl Default for WorkerManager {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkerManager {
    pub fn new() -> Self {
        Self {
            next_job_id: 1,
            running: None,
            queued: std::collections::VecDeque::new(),
        }
    }

    /// Returns `true` if a background job is currently running or queued.
    #[inline]
    pub fn is_busy(&self) -> bool {
        self.running.is_some() || !self.queued.is_empty()
    }

    /// Request cooperative cancellation of the currently active job, if any.
    /// Returns the cancelled job ID if a job was active.
    pub fn cancel_active(&self) -> Option<u64> {
        if let Some(ref job) = self.running {
            job.cancel_token.store(true, Ordering::SeqCst);
            Some(job.job_id)
        } else {
            None
        }
    }

    fn spawn_job(&mut self, label: String, request: JobRequest) -> ActiveJobStatus {
        let job_id = self.next_job_id;
        self.next_job_id = self.next_job_id.wrapping_add(1).max(1);
        let disk_mutating = request.is_disk_mutating();

        let cancel_token = Arc::new(AtomicBool::new(false));
        let (progress_tx, progress_rx) = mpsc::channel();
        let (outcome_tx, outcome_rx) = mpsc::channel();

        let token_clone = Arc::clone(&cancel_token);

        rayon::spawn(move || {
            let outcome = execute_job(job_id, request, &token_clone, &progress_tx);
            let _ = outcome_tx.send(outcome);
        });

        self.running = Some(RunningJob {
            job_id,
            disk_mutating,
            cancel_token,
            progress_rx,
            outcome_rx,
        });

        ActiveJobStatus {
            job_id,
            label,
            fraction: 0.0,
            stage: "Queued".to_string(),
            message: "Starting background worker...".to_string(),
            cancel_requested: false,
        }
    }

    /// Dispatch a [`JobRequest`] onto the `rayon` global thread pool.
    ///
    /// If a disk-mutating job is currently running, the new request is queued so the in-flight
    /// write/convert finishes safely without file races or dropped outcomes. Otherwise, an active
    /// compute/read job is cooperatively cancelled before starting the new one.
    pub fn submit(&mut self, label: impl Into<String>, request: JobRequest) -> ActiveJobStatus {
        let label_str = label.into();
        if let Some(ref prev) = self.running {
            if prev.disk_mutating {
                let queued_id = self.next_job_id;
                self.queued.push_back((label_str.clone(), request));
                return ActiveJobStatus {
                    job_id: queued_id,
                    label: label_str,
                    fraction: 0.0,
                    stage: "Queued".to_string(),
                    message: "Waiting for active file operation to finish...".to_string(),
                    cancel_requested: false,
                };
            }
        }
        if let Some(prev) = self.running.take() {
            prev.cancel_token.store(true, Ordering::SeqCst);
        }

        self.spawn_job(label_str, request)
    }

    /// Spawn a custom cancellable closure on the `rayon` thread pool (useful for deterministic
    /// cancellation and progress testing).
    pub fn submit_custom<F>(&mut self, label: impl Into<String>, task: F) -> ActiveJobStatus
    where
        F: FnOnce(u64, Arc<AtomicBool>, mpsc::Sender<JobProgress>) -> JobOutcome + Send + 'static,
    {
        if let Some(prev) = self.running.take() {
            prev.cancel_token.store(true, Ordering::SeqCst);
        }

        let job_id = self.next_job_id;
        self.next_job_id = self.next_job_id.wrapping_add(1).max(1);

        let cancel_token = Arc::new(AtomicBool::new(false));
        let (progress_tx, progress_rx) = mpsc::channel();
        let (outcome_tx, outcome_rx) = mpsc::channel();

        let token_clone = Arc::clone(&cancel_token);
        let label_str = label.into();

        rayon::spawn(move || {
            let outcome = task(job_id, token_clone, progress_tx);
            let _ = outcome_tx.send(outcome);
        });

        self.running = Some(RunningJob {
            job_id,
            disk_mutating: false,
            cancel_token,
            progress_rx,
            outcome_rx,
        });

        ActiveJobStatus {
            job_id,
            label: label_str,
            fraction: 0.0,
            stage: "Queued".to_string(),
            message: "Starting background worker...".to_string(),
            cancel_requested: false,
        }
    }

    /// Non-blocking poll for progress updates and terminal job outcome.
    pub fn poll(&mut self) -> (Vec<JobProgress>, Option<JobOutcome>) {
        let Some(ref job) = self.running else {
            if let Some((label, req)) = self.queued.pop_front() {
                let _ = self.spawn_job(label, req);
            }
            return (Vec::new(), None);
        };

        let mut updates = Vec::new();
        while let Ok(p) = job.progress_rx.try_recv() {
            updates.push(p);
        }

        let outcome = match job.outcome_rx.try_recv() {
            Ok(out) => Some(out),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(JobOutcome::Failed {
                job_id: job.job_id,
                error: "background worker channel disconnected unexpectedly".to_string(),
            }),
        };

        if outcome.is_some() {
            self.running = None;
            if let Some((label, req)) = self.queued.pop_front() {
                let _ = self.spawn_job(label, req);
            }
        }

        (updates, outcome)
    }
}

#[inline]
fn is_cancelled(token: &AtomicBool) -> bool {
    token.load(Ordering::Relaxed)
}

#[inline]
fn send_progress(
    tx: &mpsc::Sender<JobProgress>,
    job_id: u64,
    fraction: f32,
    stage: &str,
    message: impl Into<String>,
) {
    let _ = tx.send(JobProgress {
        job_id,
        fraction: fraction.clamp(0.0, 1.0),
        stage: stage.to_string(),
        message: message.into(),
    });
}

fn execute_job(
    job_id: u64,
    request: JobRequest,
    cancel: &AtomicBool,
    progress_tx: &mpsc::Sender<JobProgress>,
) -> JobOutcome {
    let start = Instant::now();
    match request {
        JobRequest::ImportCadFile { path, target_group } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Read file".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.20,
                "Reading CAD file",
                format!("Parsing {}...", path.display()),
            );
            let (raw, report) = match load_raw_file(&path) {
                Ok(v) => v,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Split layers".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.60,
                "Extracting CAD layers & polygons",
                "Grouping entities by layer...",
            );
            let file_name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("CAD File")
                .to_string();
            let fallback_name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Layer")
                .to_string();
            let split = split_raw_data_by_layer(raw, &fallback_name);
            let mut layers = Vec::with_capacity(split.len());
            for (layer_name, layer_raw) in split {
                if is_cancelled(cancel) {
                    return JobOutcome::Cancelled {
                        job_id,
                        stage: "Extract polygons".to_string(),
                    };
                }
                let features = extract_boundary_features_with_mode(
                    &layer_raw,
                    None,
                    0.001,
                    BoundaryHoleMode::Independent,
                )
                .unwrap_or_default();
                layers.push(CadLayerPayload {
                    layer_name,
                    raw_data: layer_raw,
                    features,
                });
            }
            if layers.is_empty() {
                return JobOutcome::Failed {
                    job_id,
                    error: format!("no geometry found in '{}'", path.display()),
                };
            }
            let source_sha256 = compute_file_sha256(&path).ok();
            send_progress(progress_tx, job_id, 1.0, "Completed", "CAD file imported.");
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::CadFileImported {
                    file_name,
                    target_group,
                    source_path: path,
                    source_sha256,
                    layers,
                    report,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }
        JobRequest::ImportSurface { path } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Read file".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.15,
                "Reading file",
                format!("Streaming {}", path.display()),
            );
            let (raw, mut report) = match load_raw_file(&path) {
                Ok(v) => v,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };

            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Sanitize".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.45,
                "Sanitizing",
                "Snapping vertices & resolving breaklines...",
            );
            let sanitize_cfg = SanitizeConfig::default();
            let sanitized = match sanitize_raw_data(&raw, &sanitize_cfg, &mut report) {
                Ok(v) => v,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };

            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Build TIN".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.75,
                "Triangulating TIN",
                "Building 2.5D CDT / validating mesh...",
            );
            let tin = if !sanitized.mesh.triangles.is_empty() {
                match TinMesh::from_raw_mesh(
                    &sanitized.mesh,
                    sanitize_cfg.snap_tolerance,
                    sanitize_cfg.min_triangle_area,
                ) {
                    Ok(t) => t,
                    Err(e) => {
                        return JobOutcome::Failed {
                            job_id,
                            error: e.to_string(),
                        };
                    }
                }
            } else if sanitized.vertices.len() >= 3 {
                match build_cdt(
                    &sanitized.vertices,
                    &sanitized.breaklines,
                    sanitize_cfg.min_triangle_area,
                ) {
                    Ok(t) => t,
                    Err(e) => {
                        return JobOutcome::Failed {
                            job_id,
                            error: e.to_string(),
                        };
                    }
                }
            } else {
                return JobOutcome::Failed {
                    job_id,
                    error: format!("no triangulatable geometry found in '{}'", path.display()),
                };
            };

            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Finalize".to_string(),
                };
            }

            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Surface")
                .to_string();

            let source_sha256 = compute_file_sha256(&path).ok();
            let warnings = report.warning_count();
            let hard_warnings = report.hard_warning_count();

            send_progress(progress_tx, job_id, 1.0, "Complete", "Surface ready.");
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::SurfaceImported {
                    name,
                    source_path: path,
                    source_sha256,
                    tin,
                    texts: raw.texts,
                    report,
                    warnings,
                    hard_warnings,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::ImportBoundary { path } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Read boundary".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.25,
                "Reading boundary",
                format!("Streaming {}", path.display()),
            );
            let (raw, report) = match load_raw_file(&path) {
                Ok(v) => v,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };

            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Extract polygons".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.70,
                "Extracting polygons",
                "Detecting closed boundary loops...",
            );
            let features = match extract_boundary_features_with_mode(
                &raw,
                None,
                0.001,
                BoundaryHoleMode::Independent,
            ) {
                Ok(f) => f,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            if features.is_empty() {
                return JobOutcome::Failed {
                    job_id,
                    error: format!("no closed boundary polygons found in '{}'", path.display()),
                };
            }
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Finalize".to_string(),
                };
            }

            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Boundary")
                .to_string();

            let source_sha256 = compute_file_sha256(&path).ok();
            send_progress(progress_tx, job_id, 1.0, "Complete", "Boundary ready.");
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::BoundaryImported {
                    name,
                    source_path: path,
                    source_sha256,
                    features,
                    texts: raw.texts,
                    report,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::ComputeCutFill {
            top_name,
            top,
            bottom_name,
            bottom,
            boundaries,
            elevation_slices,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Cut/Fill".to_string(),
                };
            }
            let overlap_warnings = detect_boundary_overlaps(&boundaries);
            let active_slices = elevation_slices.as_deref().filter(|s| !s.is_empty());
            let (rows, result) = if let Some(slices) = active_slices {
                if boundaries.is_empty() {
                    send_progress(
                        progress_tx,
                        job_id,
                        0.20,
                        "Cut/Fill Volume",
                        format!(
                            "Computing elevation breakdown ({} bench(es): {top_name} vs {bottom_name})...",
                            slices.len()
                        ),
                    );
                    let slice_results =
                        match compute_tin_volume_by_elevation(&top, &bottom, None, slices) {
                            Ok(r) => r,
                            Err(e) => {
                                return JobOutcome::Failed {
                                    job_id,
                                    error: e.to_string(),
                                };
                            }
                        };
                    let rows: Vec<CutFillRowResult> = slice_results
                        .into_iter()
                        .map(|ev| CutFillRowResult {
                            feature_id: None,
                            name: "ALL".to_string(),
                            bench_label: Some(ev.slice.label),
                            min_z: Some(ev.slice.min_z),
                            max_z: Some(ev.slice.max_z),
                            result: ev.result,
                        })
                        .collect();
                    let total = aggregate_cut_fill_rows(&rows);
                    (rows, total)
                } else {
                    let total_polys = boundaries.len();
                    let mut rows = Vec::with_capacity(total_polys * slices.len());
                    for (idx, bnd) in boundaries.iter().enumerate() {
                        if is_cancelled(cancel) {
                            return JobOutcome::Cancelled {
                                job_id,
                                stage: "Cut/Fill".to_string(),
                            };
                        }
                        send_progress(
                            progress_tx,
                            job_id,
                            0.15 + 0.75 * (idx as f32 / total_polys as f32),
                            "Cut/Fill Volume",
                            format!(
                                "Computing elevation breakdown {}/{total_polys}: '{}' (#{})...",
                                idx + 1,
                                bnd.name,
                                bnd.feature_id
                            ),
                        );
                        let slice_results = match compute_tin_volume_by_elevation(
                            &top,
                            &bottom,
                            Some(std::slice::from_ref(&bnd.polygon)),
                            slices,
                        ) {
                            Ok(r) => r,
                            Err(e) => {
                                return JobOutcome::Failed {
                                    job_id,
                                    error: e.to_string(),
                                };
                            }
                        };
                        for ev in slice_results {
                            rows.push(CutFillRowResult {
                                feature_id: Some(bnd.feature_id),
                                name: bnd.name.clone(),
                                bench_label: Some(ev.slice.label),
                                min_z: Some(ev.slice.min_z),
                                max_z: Some(ev.slice.max_z),
                                result: ev.result,
                            });
                        }
                    }
                    let total = aggregate_cut_fill_rows(&rows);
                    (rows, total)
                }
            } else if boundaries.is_empty() {
                send_progress(
                    progress_tx,
                    job_id,
                    0.20,
                    "Cut/Fill Volume",
                    format!("Computing exact TIN-to-TIN ({top_name} vs {bottom_name})..."),
                );
                let r = match compute_tin_volume(&top, &bottom, None) {
                    Ok(r) => r,
                    Err(e) => {
                        return JobOutcome::Failed {
                            job_id,
                            error: e.to_string(),
                        };
                    }
                };
                (
                    vec![CutFillRowResult {
                        feature_id: None,
                        name: "GLOBAL".to_string(),
                        bench_label: None,
                        min_z: None,
                        max_z: None,
                        result: r,
                    }],
                    r,
                )
            } else {
                let total_polys = boundaries.len();
                let mut rows = Vec::with_capacity(total_polys);
                for (idx, bnd) in boundaries.iter().enumerate() {
                    if is_cancelled(cancel) {
                        return JobOutcome::Cancelled {
                            job_id,
                            stage: "Cut/Fill".to_string(),
                        };
                    }
                    send_progress(
                        progress_tx,
                        job_id,
                        0.15 + 0.75 * (idx as f32 / total_polys as f32),
                        "Cut/Fill Volume",
                        format!(
                            "Computing polygon {}/{total_polys}: '{}' (#{})...",
                            idx + 1,
                            bnd.name,
                            bnd.feature_id
                        ),
                    );
                    let r = match compute_tin_volume(
                        &top,
                        &bottom,
                        Some(std::slice::from_ref(&bnd.polygon)),
                    ) {
                        Ok(r) => r,
                        Err(e) => {
                            return JobOutcome::Failed {
                                job_id,
                                error: e.to_string(),
                            };
                        }
                    };
                    rows.push(CutFillRowResult {
                        feature_id: Some(bnd.feature_id),
                        name: bnd.name.clone(),
                        bench_label: None,
                        min_z: None,
                        max_z: None,
                        result: r,
                    });
                }
                let total = aggregate_cut_fill_rows(&rows);
                (rows, total)
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Cut/Fill".to_string(),
                };
            }
            let (overlap_summary, overlap_error) = if boundaries.len() >= 2 {
                send_progress(
                    progress_tx,
                    job_id,
                    0.92,
                    "Cut/Fill Overlaps",
                    "Computing exact boundary overlap volumes...",
                );
                compute_cut_fill_overlap_summary(&top, &bottom, &boundaries)
            } else {
                (None, None)
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Cut/Fill".to_string(),
                };
            }
            send_progress(progress_tx, job_id, 1.0, "Complete", "Cut/Fill finished.");
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::CutFillComputed {
                    top_name,
                    bottom_name,
                    rows,
                    result,
                    overlap_warnings,
                    overlap_summary,
                    overlap_error,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::ComputeMultiSeamSr {
            topo_name,
            topo,
            pit_base_name,
            pit_base,
            seams,
            boundaries,
            elevation_slices,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Multi-Seam SR".to_string(),
                };
            }
            let overlap_warnings = detect_boundary_overlaps(&boundaries);
            let seam_inputs: Vec<SeamInput<'_>> = seams
                .iter()
                .map(|s| SeamInput {
                    name: s.name.as_str(),
                    roof: &s.roof,
                    floor: &s.floor,
                    sg: s.sg,
                    recovery: s.recovery,
                    cot: s.cot,
                })
                .collect();

            let active_slices = elevation_slices.as_deref().filter(|s| !s.is_empty());
            let (rows, result) = if let Some(slices) = active_slices {
                if boundaries.is_empty() {
                    send_progress(
                        progress_tx,
                        job_id,
                        0.20,
                        "Multi-Seam SR",
                        format!(
                            "Evaluating {} seam(s) across {} bench(es) ({topo_name} -> {pit_base_name})...",
                            seams.len(),
                            slices.len()
                        ),
                    );
                    let slice_results = match compute_multi_seam_sr_by_elevation(
                        &topo,
                        &pit_base,
                        &seam_inputs,
                        None,
                        slices,
                    ) {
                        Ok(r) => r,
                        Err(e) => {
                            return JobOutcome::Failed {
                                job_id,
                                error: e.to_string(),
                            };
                        }
                    };
                    let rows: Vec<MultiSeamRowResult> = slice_results
                        .into_iter()
                        .map(|ev| MultiSeamRowResult {
                            feature_id: None,
                            name: "ALL".to_string(),
                            bench_label: Some(ev.slice.label),
                            min_z: Some(ev.slice.min_z),
                            max_z: Some(ev.slice.max_z),
                            result: ev.result,
                        })
                        .collect();
                    let total = aggregate_multi_seam_rows(&rows);
                    (rows, total)
                } else {
                    let total_polys = boundaries.len();
                    let mut rows = Vec::with_capacity(total_polys * slices.len());
                    for (idx, bnd) in boundaries.iter().enumerate() {
                        if is_cancelled(cancel) {
                            return JobOutcome::Cancelled {
                                job_id,
                                stage: "Multi-Seam SR".to_string(),
                            };
                        }
                        send_progress(
                            progress_tx,
                            job_id,
                            0.15 + 0.80 * (idx as f32 / total_polys as f32),
                            "Multi-Seam SR",
                            format!(
                                "Evaluating elevation breakdown {}/{total_polys}: '{}' (#{})...",
                                idx + 1,
                                bnd.name,
                                bnd.feature_id
                            ),
                        );
                        let slice_results = match compute_multi_seam_sr_by_elevation(
                            &topo,
                            &pit_base,
                            &seam_inputs,
                            Some(std::slice::from_ref(&bnd.polygon)),
                            slices,
                        ) {
                            Ok(r) => r,
                            Err(e) => {
                                return JobOutcome::Failed {
                                    job_id,
                                    error: e.to_string(),
                                };
                            }
                        };
                        for ev in slice_results {
                            rows.push(MultiSeamRowResult {
                                feature_id: Some(bnd.feature_id),
                                name: bnd.name.clone(),
                                bench_label: Some(ev.slice.label),
                                min_z: Some(ev.slice.min_z),
                                max_z: Some(ev.slice.max_z),
                                result: ev.result,
                            });
                        }
                    }
                    let total = aggregate_multi_seam_rows(&rows);
                    (rows, total)
                }
            } else if boundaries.is_empty() {
                send_progress(
                    progress_tx,
                    job_id,
                    0.20,
                    "Multi-Seam SR",
                    format!(
                        "Evaluating {} seam(s) between {topo_name} and {pit_base_name}...",
                        seams.len()
                    ),
                );
                let r = match compute_multi_seam_sr(&topo, &pit_base, &seam_inputs, None) {
                    Ok(r) => r,
                    Err(e) => {
                        return JobOutcome::Failed {
                            job_id,
                            error: e.to_string(),
                        };
                    }
                };
                (
                    vec![MultiSeamRowResult {
                        feature_id: None,
                        name: "GLOBAL".to_string(),
                        bench_label: None,
                        min_z: None,
                        max_z: None,
                        result: r.clone(),
                    }],
                    r,
                )
            } else {
                let total_polys = boundaries.len();
                let mut rows = Vec::with_capacity(total_polys);
                for (idx, bnd) in boundaries.iter().enumerate() {
                    if is_cancelled(cancel) {
                        return JobOutcome::Cancelled {
                            job_id,
                            stage: "Multi-Seam SR".to_string(),
                        };
                    }
                    send_progress(
                        progress_tx,
                        job_id,
                        0.15 + 0.80 * (idx as f32 / total_polys as f32),
                        "Multi-Seam SR",
                        format!(
                            "Evaluating polygon {}/{total_polys}: '{}' (#{})...",
                            idx + 1,
                            bnd.name,
                            bnd.feature_id
                        ),
                    );
                    let r = match compute_multi_seam_sr(
                        &topo,
                        &pit_base,
                        &seam_inputs,
                        Some(std::slice::from_ref(&bnd.polygon)),
                    ) {
                        Ok(r) => r,
                        Err(e) => {
                            return JobOutcome::Failed {
                                job_id,
                                error: e.to_string(),
                            };
                        }
                    };
                    rows.push(MultiSeamRowResult {
                        feature_id: Some(bnd.feature_id),
                        name: bnd.name.clone(),
                        bench_label: None,
                        min_z: None,
                        max_z: None,
                        result: r,
                    });
                }
                let total = aggregate_multi_seam_rows(&rows);
                (rows, total)
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Multi-Seam SR".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                "Multi-Seam SR finished.",
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::MultiSeamSrComputed {
                    topo_name,
                    pit_base_name,
                    rows,
                    result,
                    overlap_warnings,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::ComputeOverdig {
            actual_name,
            actual,
            design_name,
            design,
            tolerance_m,
            boundaries,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Overdig/Underdig".to_string(),
                };
            }
            let overlap_warnings = detect_boundary_overlaps(&boundaries);
            let (rows, result) = if boundaries.is_empty() {
                send_progress(
                    progress_tx,
                    job_id,
                    0.20,
                    "Overdig / Underdig",
                    format!("Comparing {actual_name} vs {design_name} (±{tolerance_m:.3} m)..."),
                );
                let r = match compute_overdig_underdig(&actual, &design, tolerance_m, None) {
                    Ok(r) => r,
                    Err(e) => {
                        return JobOutcome::Failed {
                            job_id,
                            error: e.to_string(),
                        };
                    }
                };
                (
                    vec![OverdigRowResult {
                        feature_id: None,
                        name: "GLOBAL".to_string(),
                        result: r,
                    }],
                    r,
                )
            } else {
                let total_polys = boundaries.len();
                let mut rows = Vec::with_capacity(total_polys);
                for (idx, bnd) in boundaries.iter().enumerate() {
                    if is_cancelled(cancel) {
                        return JobOutcome::Cancelled {
                            job_id,
                            stage: "Overdig/Underdig".to_string(),
                        };
                    }
                    send_progress(
                        progress_tx,
                        job_id,
                        0.15 + 0.80 * (idx as f32 / total_polys as f32),
                        "Overdig / Underdig",
                        format!(
                            "Comparing polygon {}/{total_polys}: '{}' (#{})...",
                            idx + 1,
                            bnd.name,
                            bnd.feature_id
                        ),
                    );
                    let r = match compute_overdig_underdig(
                        &actual,
                        &design,
                        tolerance_m,
                        Some(std::slice::from_ref(&bnd.polygon)),
                    ) {
                        Ok(r) => r,
                        Err(e) => {
                            return JobOutcome::Failed {
                                job_id,
                                error: e.to_string(),
                            };
                        }
                    };
                    rows.push(OverdigRowResult {
                        feature_id: Some(bnd.feature_id),
                        name: bnd.name.clone(),
                        result: r,
                    });
                }
                let total = aggregate_overdig_rows(&rows, tolerance_m);
                (rows, total)
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Overdig/Underdig".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                "Overdig/Underdig finished.",
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::OverdigComputed {
                    actual_name,
                    design_name,
                    rows,
                    result,
                    overlap_warnings,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::SliceCrossSection {
            line,
            topo,
            pit_base,
            seams,
            extra_surfaces,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Cross-Section".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.20,
                "Slicing Cross-Section",
                format!(
                    "Slicing {:.1} m cut line across {} seam(s)...",
                    line.total_length(),
                    seams.len()
                ),
            );
            let topo_ref = topo
                .as_ref()
                .map(|(name, mesh, bvh)| (name.as_str(), mesh.as_ref(), bvh.as_ref()));
            let base_ref = pit_base
                .as_ref()
                .map(|(name, mesh, bvh)| (name.as_str(), mesh.as_ref(), bvh.as_ref()));
            let seam_specs: Vec<SeamSectionSpec<'_>> = seams
                .iter()
                .map(|s| SeamSectionSpec {
                    name: s.name.as_str(),
                    roof: &s.roof,
                    roof_bvh: &s.roof_bvh,
                    floor: &s.floor,
                    floor_bvh: &s.floor_bvh,
                })
                .collect();

            let result = slice_multi_seam_section(&line, topo_ref, base_ref, &seam_specs);

            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Cross-Section".to_string(),
                };
            }

            let mut extra_profiles = Vec::with_capacity(extra_surfaces.len());
            let extra_total = extra_surfaces.len().max(1);
            for (idx, surf) in extra_surfaces.iter().enumerate() {
                if is_cancelled(cancel) {
                    return JobOutcome::Cancelled {
                        job_id,
                        stage: "Cross-Section".to_string(),
                    };
                }
                let frac = 0.50 + 0.45 * ((idx + 1) as f32 / extra_total as f32);
                send_progress(
                    progress_tx,
                    job_id,
                    frac,
                    "Slicing surfaces",
                    format!("Slicing '{}'...", surf.name),
                );
                let prof = slice_surface_with_bvh(&surf.name, &surf.mesh, &surf.bvh, &line);
                extra_profiles.push((surf.name.clone(), surf.color, prof));
            }

            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                "Cross-section sliced.",
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::CrossSectionSliced {
                    result,
                    extra_profiles,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::RunBatchSection {
            baseline,
            config,
            topo,
            pit_base,
            seams,
            extra_surfaces,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Batch Section".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.08,
                "Generating stations",
                format!(
                    "Generating perpendicular stations every {:.1} m along {:.1} m baseline...",
                    config.interval_m,
                    baseline.total_length()
                ),
            );
            let lines = match generate_batch_section_lines(&baseline, &config) {
                Ok(l) => l,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };

            let topo_ref = topo
                .as_ref()
                .map(|(name, mesh, bvh)| (name.as_str(), mesh.as_ref(), bvh.as_ref()));
            let base_ref = pit_base
                .as_ref()
                .map(|(name, mesh, bvh)| (name.as_str(), mesh.as_ref(), bvh.as_ref()));
            let seam_specs: Vec<SeamSectionSpec<'_>> = seams
                .iter()
                .map(|s| SeamSectionSpec {
                    name: s.name.as_str(),
                    roof: &s.roof,
                    roof_bvh: &s.roof_bvh,
                    floor: &s.floor,
                    floor_bvh: &s.floor_bvh,
                })
                .collect();

            let total = lines.len().max(1);
            let mut items = Vec::with_capacity(lines.len());
            let mut extra_profiles_per_item = Vec::with_capacity(lines.len());

            for (idx, section_line) in lines.into_iter().enumerate() {
                if is_cancelled(cancel) {
                    return JobOutcome::Cancelled {
                        job_id,
                        stage: format!("Batch Section ({}/{})", idx, total),
                    };
                }
                let frac = 0.10 + 0.88 * ((idx + 1) as f32 / total as f32);
                send_progress(
                    progress_tx,
                    job_id,
                    frac,
                    "Slicing stations",
                    format!(
                        "Slicing {} (Ch {:.1} m) [{}/{}]",
                        section_line.id,
                        section_line.station_m,
                        idx + 1,
                        total
                    ),
                );

                let ms =
                    slice_multi_seam_section(&section_line.line, topo_ref, base_ref, &seam_specs);
                let mut profiles = Vec::with_capacity(
                    usize::from(ms.topo.is_some())
                        + usize::from(ms.pit_base.is_some())
                        + ms.seam_roofs.len()
                        + ms.seam_floors.len()
                        + extra_surfaces.len(),
                );
                if let Some(ref p) = ms.topo {
                    profiles.push(p.clone());
                }
                if let Some(ref p) = ms.pit_base {
                    profiles.push(p.clone());
                }
                profiles.extend(ms.seam_roofs.iter().cloned());
                profiles.extend(ms.seam_floors.iter().cloned());

                let mut extras = Vec::with_capacity(extra_surfaces.len());
                for surf in &extra_surfaces {
                    let prof = slice_surface_with_bvh(
                        &surf.name,
                        &surf.mesh,
                        &surf.bvh,
                        &section_line.line,
                    );
                    profiles.push(prof.clone());
                    extras.push((surf.name.clone(), surf.color, prof));
                }

                items.push(BatchSectionItem {
                    section_line,
                    profiles,
                    multi_seam: Some(ms),
                });
                extra_profiles_per_item.push(extras);
            }

            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Batch Section".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                format!("Sliced {} batch section(s).", items.len()),
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::BatchSectionComputed {
                    items,
                    extra_profiles_per_item,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::SaveProject {
            project_dir,
            bundle,
            silent,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Save Project".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.25,
                "Saving project",
                format!(
                    "Writing {} layer(s) to {}...",
                    bundle.project.layers.len(),
                    project_dir.display()
                ),
            );
            let layer_count = bundle.project.layers.len();
            let mode = bundle.project.mode;
            if let Err(e) = save_project(&project_dir, &bundle) {
                return JobOutcome::Failed {
                    job_id,
                    error: e.to_string(),
                };
            }
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Save Project".to_string(),
                };
            }
            let workspace_entries =
                list_project_workspace_entries(&project_dir, mode).unwrap_or_default();
            send_progress(progress_tx, job_id, 1.0, "Complete", "Project saved.");
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::ProjectSaved {
                    project_dir,
                    layer_count,
                    workspace_entries,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                    silent,
                }),
            }
        }

        JobRequest::LoadProject { project_dir } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Load Project".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.20,
                "Loading project",
                format!("Reading {}...", project_dir.display()),
            );
            let open_kind = detect_project_folder(&project_dir);
            let bundle = match load_project(&project_dir) {
                Ok(b) => b,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Load Project".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.75,
                "Scanning workspace",
                format!("Indexing files in {}...", project_dir.display()),
            );
            let workspace_entries =
                list_project_workspace_entries(&project_dir, bundle.project.mode)
                    .unwrap_or_default();
            send_progress(progress_tx, job_id, 1.0, "Complete", "Project loaded.");
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::ProjectLoaded {
                    project_dir,
                    open_kind,
                    bundle: Box::new(bundle),
                    workspace_entries,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::ScanProjectWorkspace {
            project_root,
            mode,
            external_links,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Scan Workspace".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.30,
                "Scanning workspace",
                format!("Refreshing {}...", project_root.display()),
            );
            let entries = match list_project_workspace_entries(&project_root, mode) {
                Ok(e) => e,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Scan Workspace".to_string(),
                };
            }
            let mut external_link_statuses = BTreeMap::new();
            for (link_id, origin) in external_links {
                let status = resolve_asset_path(&project_root, &origin)
                    .map(|(_, st)| st)
                    .unwrap_or(ExternalLinkStatus::Missing);
                external_link_statuses.insert(link_id, status);
            }
            send_progress(progress_tx, job_id, 1.0, "Complete", "Workspace refreshed.");
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::WorkspaceScanned {
                    project_root,
                    entries,
                    external_link_statuses,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::AdoptExternalAsset {
            target,
            project_root,
            mode,
            source_path,
            target_folder,
            subfolder,
            file_name_override,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Import into Project".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.35,
                "Importing asset",
                format!("Copying {} into project...", source_path.display()),
            );
            // When adopting a valid Mincom `.dgn` into `group/`, automatically convert it
            // into a native compressed `.hvxgrp` container inside the project.
            let is_valid_dgn_for_group = target_folder == AdoptTargetFolder::Group
                && source_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("dgn"))
                && index_dgn_file(&source_path).is_ok();

            let adopt_res = if is_valid_dgn_for_group {
                adopt_dgn_as_hvxgrp(
                    &project_root,
                    &source_path,
                    subfolder.as_deref(),
                    file_name_override.as_deref(),
                )
                .map(|(origin, _idx)| origin)
            } else {
                adopt_external_asset(
                    &project_root,
                    &source_path,
                    target_folder,
                    subfolder.as_deref(),
                    file_name_override.as_deref(),
                )
            };

            let new_origin = match adopt_res {
                Ok(origin) => origin,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            let new_abs_path = match &new_origin {
                AssetOrigin::Internal { rel_path } => project_root.join(rel_path),
                AssetOrigin::External { abs_path, .. } => PathBuf::from(abs_path),
            };
            let new_fingerprint = compute_file_fingerprint(&new_abs_path).ok();
            let workspace_entries =
                list_project_workspace_entries(&project_root, mode).unwrap_or_default();
            send_progress(progress_tx, job_id, 1.0, "Complete", "Asset imported.");
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::ExternalAssetAdopted {
                    target,
                    old_source_path: source_path,
                    new_origin,
                    new_abs_path,
                    new_fingerprint,
                    workspace_entries,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::ConvertProjectDgnToHvxgrp {
            project_root,
            mode,
            dgn_path,
            hvxgrp_path,
            backup_dir,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Convert .dgn".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.25,
                "Converting .dgn",
                format!("Converting {} to .hvxgrp...", dgn_path.display()),
            );
            let safe_opts = SafeWriteOptions {
                backup_dir,
                max_backups: DEFAULT_MAX_BACKUPS,
                expected_fingerprint: None,
            };
            let (new_index, new_fingerprint) =
                match convert_dgn_file_to_hvxgrp(&dgn_path, &hvxgrp_path, &safe_opts) {
                    Ok(res) => res,
                    Err(e) => {
                        return JobOutcome::Failed {
                            job_id,
                            error: e.to_string(),
                        };
                    }
                };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Convert .dgn".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.75,
                "Verifying .hvxgrp",
                "Verifying generated .hvxgrp before removing old .dgn...",
            );
            if let Err(e) = inspect_hvxgrp_file(&hvxgrp_path) {
                return JobOutcome::Failed {
                    job_id,
                    error: format!("generated .hvxgrp verification failed (old .dgn kept): {e}"),
                };
            }
            if let Err(e) = std::fs::remove_file(&dgn_path) {
                return JobOutcome::Failed {
                    job_id,
                    error: format!(
                        "created '{}' but failed to delete old .dgn '{}': {e}",
                        hvxgrp_path.display(),
                        dgn_path.display()
                    ),
                };
            }
            let rel_path = hvxgrp_path
                .strip_prefix(&project_root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| {
                    hvxgrp_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("group.hvxgrp")
                        .to_string()
                });
            let new_origin = AssetOrigin::Internal { rel_path };
            let workspace_entries =
                list_project_workspace_entries(&project_root, mode).unwrap_or_default();
            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                "Converted .dgn to .hvxgrp and removed old .dgn.",
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::ProjectDgnConvertedToHvxgrp {
                    old_dgn_path: dgn_path,
                    new_hvxgrp_path: hvxgrp_path,
                    new_origin,
                    new_index,
                    new_fingerprint,
                    workspace_entries,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::SaveDesignBytes {
            layer_id,
            target_path,
            bytes,
            source_origin,
            backup_dir,
            max_backups,
            expected_fingerprint,
            new_internal_origin,
            refresh_project_root,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Save Design".to_string(),
                };
            }
            if matches!(
                source_origin,
                Some(AssetOrigin::External {
                    writable_unlocked: false,
                    ..
                })
            ) {
                let err = IoError::ReadOnlyExternalAsset {
                    path: target_path.clone(),
                };
                return JobOutcome::Completed {
                    job_id,
                    result: Box::new(JobResult::DesignSaveBlockedReadOnly {
                        layer_id,
                        path: target_path,
                        bytes,
                        message: err.to_string(),
                    }),
                };
            }

            send_progress(
                progress_tx,
                job_id,
                0.40,
                "Saving design",
                format!(
                    "Writing {} with backup protection...",
                    target_path.display()
                ),
            );

            let opts = SafeWriteOptions {
                backup_dir,
                max_backups,
                expected_fingerprint,
            };
            match safe_write_bytes_with_backup(&target_path, &bytes, &opts) {
                Ok(new_fingerprint) => {
                    let workspace_entries = refresh_project_root.map(|(root, mode)| {
                        list_project_workspace_entries(&root, mode).unwrap_or_default()
                    });
                    send_progress(progress_tx, job_id, 1.0, "Complete", "Design saved.");
                    JobOutcome::Completed {
                        job_id,
                        result: Box::new(JobResult::DesignBytesSaved {
                            layer_id,
                            path: target_path,
                            new_fingerprint,
                            new_internal_origin,
                            workspace_entries,
                            elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                        }),
                    }
                }
                Err(IoError::ExternalModificationConflict { path }) => {
                    let message =
                        IoError::ExternalModificationConflict { path: path.clone() }.to_string();
                    JobOutcome::Completed {
                        job_id,
                        result: Box::new(JobResult::DesignSaveConflict {
                            layer_id,
                            path,
                            bytes,
                            message,
                        }),
                    }
                }
                Err(IoError::ReadOnlyExternalAsset { path }) => {
                    let message = IoError::ReadOnlyExternalAsset { path: path.clone() }.to_string();
                    JobOutcome::Completed {
                        job_id,
                        result: Box::new(JobResult::DesignSaveBlockedReadOnly {
                            layer_id,
                            path,
                            bytes,
                            message,
                        }),
                    }
                }
                Err(e) => JobOutcome::Failed {
                    job_id,
                    error: e.to_string(),
                },
            }
        }

        JobRequest::ExportFile {
            path,
            description,
            kind,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Export".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.25,
                "Exporting",
                format!("Writing {description} to {}...", path.display()),
            );

            let res: Result<(), String> = match *kind {
                ExportJobKind::TinDxf {
                    mesh,
                    layer_name,
                    breakline_layer,
                } => write_tin_dxf_3dface_with_breaklines(
                    &path,
                    &mesh,
                    &layer_name,
                    breakline_layer.as_deref(),
                )
                .map_err(|e| e.to_string()),
                ExportJobKind::ContoursDxf {
                    mesh,
                    options,
                    major_layer,
                    minor_layer,
                    mode,
                } => match extract_contours(&mesh, &options) {
                    Ok(c_res) => {
                        if is_cancelled(cancel) {
                            return JobOutcome::Cancelled {
                                job_id,
                                stage: "Export Contours".to_string(),
                            };
                        }
                        send_progress(
                            progress_tx,
                            job_id,
                            0.70,
                            "Writing DXF",
                            format!("Writing {} contour polyline(s)...", c_res.polylines.len()),
                        );
                        write_contours_dxf_with_mode(
                            &path,
                            &c_res.polylines,
                            &major_layer,
                            &minor_layer,
                            mode,
                        )
                        .map_err(|e| e.to_string())
                    }
                    Err(e) => Err(e.to_string()),
                },
                ExportJobKind::SingleSectionDxf { profiles, options } => {
                    write_section_dxf(&path, &profiles, &options).map_err(|e| e.to_string())
                }
                ExportJobKind::BatchSectionsDxf { items, options } => {
                    write_batch_sections_dxf(&path, &items, &options).map_err(|e| e.to_string())
                }
                ExportJobKind::SingleSectionCsv {
                    section_id,
                    station_m,
                    profiles,
                    seams,
                    export,
                } => write_section_csv_with_options(
                    &path,
                    &section_id,
                    station_m,
                    &profiles,
                    &seams,
                    &export,
                )
                .map_err(|e| e.to_string()),
                ExportJobKind::BatchSectionsCsv { items, export } => {
                    write_batch_sections_csv_with_options(&path, &items, &export)
                        .map_err(|e| e.to_string())
                }
                ExportJobKind::CutFillCsv {
                    report,
                    units,
                    export,
                } => write_volume_report_csv_with_options(&path, &report, &units, &export)
                    .map_err(|e| e.to_string()),
                ExportJobKind::MultiSeamSrCsv {
                    report,
                    units,
                    export,
                } => write_multi_seam_sr_csv_with_options(&path, &report, &units, &export)
                    .map_err(|e| e.to_string()),
                ExportJobKind::OverdigCsv {
                    report,
                    units,
                    export,
                } => write_overdig_report_csv_with_options(&path, &report, &units, &export)
                    .map_err(|e| e.to_string()),
            };

            if let Err(error) = res {
                return JobOutcome::Failed { job_id, error };
            }
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Export".to_string(),
                };
            }
            send_progress(progress_tx, job_id, 1.0, "Complete", "Export complete.");
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::FileExported {
                    path,
                    description,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }
        JobRequest::BuildAndSaveSurface {
            source,
            options,
            target_hvxsfc_path,
            target_group_name,
            project_dir,
            project_mode,
            backup_dir,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Build Surface".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.15,
                "Building TIN",
                format!("Sanitizing and triangulating '{}'...", options.surface_name),
            );
            let baked = match bake_surface_payload(
                *source,
                &options,
                target_hvxsfc_path.as_deref(),
                backup_dir.as_deref(),
                Some((cancel, progress_tx, job_id)),
            ) {
                Ok(v) => v,
                Err(BakeSurfaceError::Cancelled(stage)) => {
                    return JobOutcome::Cancelled { job_id, stage };
                }
                Err(BakeSurfaceError::Failed(error)) => {
                    return JobOutcome::Failed { job_id, error };
                }
            };
            let workspace_entries = project_dir
                .as_deref()
                .and_then(|dir| list_project_workspace_entries(dir, project_mode).ok());
            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                "Surface built & saved.",
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::SurfaceBuiltAndSaved {
                    surface_name: baked.surface_name,
                    target_group_name,
                    cad_layer_id: baked.cad_layer_id,
                    source_layer_name: baked.source_layer_name,
                    solid_color: options.solid_color,
                    tin: baked.tin,
                    bvh: baked.bvh,
                    hvxsfc_path: target_hvxsfc_path,
                    hvxsfc_index: baked.hvxsfc_index,
                    hvxsfc_entry: baked.hvxsfc_entry,
                    audit_recipe: baked.audit_recipe,
                    report: baked.report,
                    warnings: baked.warnings,
                    hard_warnings: baked.hard_warnings,
                    workspace_entries,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::RunPlanReview {
            mode,
            period_label,
            topo_prev,
            design,
            topo_actual,
            tolerance_m,
            dz_interval_m,
            dz_min_m,
            dz_max_m,
            eval_boundary,
            blocks,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Plan Review".to_string(),
                };
            }
            let mode_label = match mode {
                PlanReviewMode::Cut => "Penggalian (Cut)",
                PlanReviewMode::Fill => "Penimbunan (Fill)",
            };
            send_progress(
                progress_tx,
                job_id,
                0.20,
                "Exact TIN-to-TIN",
                format!("Computing 3-surface {mode_label} review..."),
            );
            let opts = PlanReviewOptions {
                mode,
                tolerance_m,
                dz_interval_m,
                dz_min_m,
                dz_max_m,
                max_hotspots_per_kind: 5,
                hotspot_min_sep_m: 15.0,
                eval_boundary: eval_boundary.as_ref(),
                blocks: &blocks,
            };
            let geom = match compute_plan_review(&topo_prev, &design, &topo_actual, &opts) {
                Ok(v) => v,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Plan Review summary".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.85,
                "Building summary",
                "Compiling Plan Review KPIs & hotspots...",
            );
            let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
            let summary =
                PlanReviewSummaryReport::from_geom_result(period_label, geom.clone(), elapsed_ms);
            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                "Plan Review completed.",
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::PlanReviewDone {
                    geom: Box::new(geom),
                    summary: Box::new(summary),
                    elapsed_ms,
                }),
            }
        }

        JobRequest::ExportPlanReviewZip {
            out_zip,
            report,
            topo_prev,
            design,
            topo_actual,
            dz_interval_m,
            dz_min_m,
            dz_max_m,
            show_topo_contours,
            contour_minor_interval_m,
            contour_major_interval_m,
            eval_boundary,
            master_blocks,
            design_lines,
            design_source_dxf,
            custom_overlays,
            extra_section_surfaces,
            input_filenames,
            include_viewer,
            geo_ref,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Plan Review export".to_string(),
                };
            }
            let effective_geo = if include_viewer {
                geo_ref.as_ref()
            } else {
                None
            };
            let final_zip = apply_gps_zip_suffix(&out_zip, effective_geo.is_some());
            send_progress(
                progress_tx,
                job_id,
                0.20,
                "Rendering & packing ZIP",
                format!(
                    "Building {} bundle to {}...",
                    if include_viewer {
                        "Havvr Viewer (5-file)"
                    } else {
                        "Report (4-file)"
                    },
                    final_zip.display()
                ),
            );
            let extra_inputs: Vec<ExtraSectionSurfaceInput<'_>> = extra_section_surfaces
                .iter()
                .map(|(name, color_hex, dash, tin)| ExtraSectionSurfaceInput {
                    name: name.clone(),
                    color_hex: color_hex.clone(),
                    dash: *dash,
                    tin: tin.as_ref(),
                })
                .collect();
            let resolved_design_lines: Vec<(Vec<[f64; 2]>, String)> = if !design_lines.is_empty() {
                design_lines
            } else if let Some(ref src_path) = design_source_dxf {
                load_raw_file(src_path)
                    .map(|(raw, _)| {
                        havex_io::extract_colored_design_lines_from_raw(
                            &raw,
                            havex_io::DEFAULT_DESIGN_LINE_COLOR_HEX,
                            true,
                        )
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let export_input = PlanReviewExportInput {
                report: &report,
                topo_prev: &topo_prev,
                design: &design,
                topo_actual: &topo_actual,
                dz_interval_m,
                dz_min_m,
                dz_max_m,
                show_topo_contours,
                contour_minor_interval_m,
                contour_major_interval_m,
                show_design_boundary: true,
                show_design_lines: true,
                show_blocks: !master_blocks.is_empty(),
                show_block_labels: !master_blocks.is_empty(),
                show_kpi_box: true,
                design_boundary_rings: &[],
                design_lines: &resolved_design_lines,
                eval_boundary: eval_boundary.as_ref(),
                master_blocks: &master_blocks,
                custom_overlays: &custom_overlays,
                extra_section_surfaces: &extra_inputs,
                input_filenames,
                include_viewer,
                geo_ref: effective_geo,
                target_zip_bytes: None,
            };
            let res = match export_plan_review_zip(&export_input, &final_zip) {
                Ok(r) => r,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Plan Review export".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                "Plan Review ZIP exported.",
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::PlanReviewExportDone {
                    result: res,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::ExportHavvr2dZip {
            out_zip,
            title,
            layers,
            geo_ref,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Havvr 2D export".to_string(),
                };
            }
            let final_zip = apply_gps_zip_suffix(&out_zip, geo_ref.is_some());
            send_progress(
                progress_tx,
                job_id,
                0.25,
                "Packing Havvr 2D ZIP",
                format!(
                    "Exporting {} 2D layer(s) to {}...",
                    layers.len(),
                    final_zip.display()
                ),
            );
            let input = Havvr2dExportInput {
                title: &title,
                slug: None,
                layers: &layers,
                geo_ref: geo_ref.as_ref(),
            };
            let res = match export_havvr_2d_zip(&input, &final_zip) {
                Ok(r) => r,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Havvr 2D export".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                "Havvr 2D ZIP exported.",
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::Havvr2dExportDone {
                    result: res,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::ExportHavvr3dZip {
            out_zip,
            title,
            surfaces,
            geo_ref,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Havvr 3D export".to_string(),
                };
            }
            let final_zip = apply_gps_zip_suffix(&out_zip, geo_ref.is_some());
            send_progress(
                progress_tx,
                job_id,
                0.25,
                "Packing Havvr 3D ZIP",
                format!(
                    "Exporting {} 3D TIN surface(s) to {}...",
                    surfaces.len(),
                    final_zip.display()
                ),
            );
            let surf_inputs: Vec<Havvr3dSurfaceInput<'_>> = surfaces
                .iter()
                .map(|item| Havvr3dSurfaceInput {
                    name: item.name.as_str(),
                    color_hex: item.color_hex.as_str(),
                    dash: item.dash,
                    group: item.group.as_deref(),
                    tin: item.tin.as_ref(),
                })
                .collect();
            let input = Havvr3dExportInput {
                title: &title,
                slug: None,
                surfaces: &surf_inputs,
                geo_ref: geo_ref.as_ref(),
            };
            let res = match export_havvr_3d_zip(&input, &final_zip) {
                Ok(r) => r,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Havvr 3D export".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                "Havvr 3D ZIP exported.",
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::Havvr3dExportDone {
                    result: res,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }
        JobRequest::RestoreFromTrash {
            project_root,
            trash_id,
            safe_opts,
        } => {
            // Cooperative cancel is checked strictly BEFORE mutating disk / removing trash.
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Restore from Trash".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.25,
                "Restoring from Trash",
                format!("Restoring '{trash_id}' from Project Trash..."),
            );
            let outcome = match restore_from_trash(&project_root, &trash_id, &safe_opts) {
                Ok(o) => o,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                format!("Restored '{}'.", outcome.final_name),
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::TrashRestored {
                    outcome,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }
        JobRequest::ComputeAnalyseSurfaceMetrics {
            generation,
            surface_id,
            surface_name,
            tin,
            bvh,
            line,
            polygon,
            grade_threshold_percent,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Analyse surface profile".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.25,
                "Analyse Profile",
                format!("Slicing surface '{surface_name}'..."),
            );
            let profile = slice_surface_with_bvh(&surface_name, &tin, &bvh, &line);
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Analyse profile metrics".to_string(),
                };
            }
            let profile_metrics = match measure_surface_profile(
                &profile,
                line.total_length(),
                grade_threshold_percent,
            ) {
                Ok(m) => m,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Analyse surface area".to_string(),
                };
            }
            let surface_area_metrics = if let Some(ref poly) = polygon {
                send_progress(
                    progress_tx,
                    job_id,
                    0.65,
                    "Analyse Surface Area",
                    format!("Clipping '{surface_name}' to polygon..."),
                );
                match measure_surface_area_in_polygon(&tin, &bvh, poly) {
                    Ok(a) => Some(a),
                    Err(e) => {
                        return JobOutcome::Failed {
                            job_id,
                            error: e.to_string(),
                        };
                    }
                }
            } else {
                None
            };
            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                format!("Analyse profile computed on '{surface_name}'."),
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::AnalyseSurfaceMetrics {
                    generation,
                    surface_id,
                    surface_name,
                    profile,
                    profile_metrics,
                    surface_area_metrics,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }
        JobRequest::RunEditSurfaceOp {
            layer_id,
            surface_name,
            op,
            tin,
            bvh,
            entities,
        } => {
            let op_label = match op {
                EditSurfaceOpKind::Drape { .. } => "Drape",
                EditSurfaceOpKind::ProjectToSurface { .. } => "Project To Surface",
            };
            let total = entities.len().max(1);
            let mut outputs = Vec::with_capacity(entities.len());
            let mut outside_vertex_count = 0usize;
            let mut inserted_vertex_count = 0usize;

            for (idx, entity) in entities.into_iter().enumerate() {
                if is_cancelled(cancel) {
                    return JobOutcome::Cancelled {
                        job_id,
                        stage: op_label.to_string(),
                    };
                }
                if idx == 0 || idx % 16 == 0 || idx + 1 == total {
                    let frac = (idx as f32) / (total as f32);
                    send_progress(
                        progress_tx,
                        job_id,
                        frac,
                        op_label,
                        format!("{op_label} on '{surface_name}' ({}/{total})...", idx + 1),
                    );
                }

                match entity {
                    EditSurfaceEntityInput::Point {
                        source_layer_id,
                        entity_id,
                        position,
                    } => {
                        let res = match project_to_surface(&[position], &tin, &bvh) {
                            Ok(r) => r,
                            Err(e) => {
                                return JobOutcome::Failed {
                                    job_id,
                                    error: e.to_string(),
                                };
                            }
                        };
                        outside_vertex_count += res.outside_vertex_count;
                        let new_pos = res.vertices.first().copied().unwrap_or(position);
                        outputs.push(EditSurfaceEntityOutput::Point {
                            source_layer_id,
                            entity_id,
                            position: new_pos,
                        });
                    }
                    EditSurfaceEntityInput::Polyline {
                        source_layer_id,
                        entity_id,
                        vertices,
                        closed,
                    } => {
                        let res = match op {
                            EditSurfaceOpKind::Drape {
                                insert_edge_intersections,
                                sampling_density_m,
                                ..
                            } => drape_polyline_with_density(
                                &vertices,
                                closed,
                                &tin,
                                &bvh,
                                insert_edge_intersections,
                                SamplingDensityOptions::with_spacing(sampling_density_m),
                            ),
                            EditSurfaceOpKind::ProjectToSurface {
                                angle_deg,
                                side,
                                insert_edge_intersections,
                                sampling_density_m,
                                ..
                            } => project_to_surface_with_density(
                                &vertices,
                                closed,
                                &tin,
                                &bvh,
                                angle_deg,
                                side,
                                None,
                                insert_edge_intersections,
                                SamplingDensityOptions::with_spacing(sampling_density_m),
                            ),
                        };
                        let res = match res {
                            Ok(r) => r,
                            Err(e) => {
                                return JobOutcome::Failed {
                                    job_id,
                                    error: e.to_string(),
                                };
                            }
                        };
                        outside_vertex_count += res.outside_vertex_count;
                        inserted_vertex_count += res.inserted_vertex_count;
                        outputs.push(EditSurfaceEntityOutput::Polyline {
                            source_layer_id,
                            entity_id,
                            vertices: res.vertices,
                        });
                    }
                }
            }

            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                format!("{op_label} finished on '{surface_name}'."),
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::EditSurfaceOp {
                    layer_id,
                    surface_name,
                    op,
                    outputs,
                    outside_vertex_count,
                    inserted_vertex_count,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }
        JobRequest::GenerateContours {
            source,
            options,
            style,
            output_group_name,
            output_layer_name,
            append,
            close_on_finish,
        } => {
            if cancel.load(Ordering::Relaxed) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Contour".to_string(),
                };
            }
            let tin_owned: Option<TinMesh>;
            let tin_ref: &TinMesh = match source.as_ref() {
                ContourJobSource::Surface { name, tin } => {
                    send_progress(
                        progress_tx,
                        job_id,
                        0.2,
                        "Contour",
                        format!("Extracting contours from surface '{name}'..."),
                    );
                    tin.as_ref()
                }
                ContourJobSource::CadLayers {
                    layer_names,
                    raw,
                    trim_max_edge_enabled,
                    trim_max_edge_length_m,
                    trim_edge_3d,
                    trim_preserve_breaklines,
                    trim_boundary_only,
                } => {
                    send_progress(
                        progress_tx,
                        job_id,
                        0.1,
                        "Triangulate",
                        format!(
                            "Building temporary TIN from {} CAD layer(s)...",
                            layer_names.len()
                        ),
                    );
                    let mut report = DiagnosticReport::new("contour-source-layers");
                    let sanitized =
                        match sanitize_raw_data(raw, &SanitizeConfig::default(), &mut report) {
                            Ok(s) => s,
                            Err(e) => {
                                return JobOutcome::Failed {
                                    job_id,
                                    error: format!("Failed to sanitize source layer(s): {e}"),
                                };
                            }
                        };
                    if cancel.load(Ordering::Relaxed) {
                        return JobOutcome::Cancelled {
                            job_id,
                            stage: "Triangulate".to_string(),
                        };
                    }
                    let mut mesh =
                        if !sanitized.mesh.triangles.is_empty() && sanitized.vertices.is_empty() {
                            match TinMesh::from_raw_mesh(&sanitized.mesh, 1e-3, 1e-10) {
                                Ok(m) => m,
                                Err(e) => {
                                    return JobOutcome::Failed {
                                        job_id,
                                        error: format!("Failed to build TIN from 3DFACE mesh: {e}"),
                                    };
                                }
                            }
                        } else {
                            match build_cdt(&sanitized.vertices, &sanitized.breaklines, 1e-6) {
                                Ok(m) => m,
                                Err(e) => {
                                    return JobOutcome::Failed {
                                        job_id,
                                        error: format!("Failed to build temporary TIN: {e}"),
                                    };
                                }
                            }
                        };
                    if *trim_max_edge_enabled
                        && trim_max_edge_length_m.is_finite()
                        && *trim_max_edge_length_m > 0.0
                    {
                        let edge_mode = if *trim_edge_3d {
                            EdgeLengthMode::Slope3D
                        } else {
                            EdgeLengthMode::Plan2D
                        };
                        let scope = if *trim_boundary_only {
                            EdgeTrimScope::BoundaryPeel
                        } else {
                            EdgeTrimScope::AllTriangles
                        };
                        if let Ok(trimmed) = filter_max_edge_length_scoped(
                            &mesh,
                            *trim_max_edge_length_m,
                            edge_mode,
                            *trim_preserve_breaklines,
                            scope,
                        ) {
                            mesh = trimmed;
                        }
                    }
                    tin_owned = Some(mesh);
                    match tin_owned.as_ref() {
                        Some(m) => m,
                        None => {
                            return JobOutcome::Failed {
                                job_id,
                                error: "Temporary TIN was not created".to_string(),
                            };
                        }
                    }
                }
            };

            if cancel.load(Ordering::Relaxed) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Contour".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.55,
                "Contour",
                "Extracting & clipping contour isolines...",
            );
            let extracted = match extract_contours_advanced(tin_ref, &options) {
                Ok(r) => r,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: format!("Contour extraction failed: {e}"),
                    };
                }
            };
            if cancel.load(Ordering::Relaxed) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Contour".to_string(),
                };
            }

            let is_levels_mode = matches!(options.mode, ContourMode::Levels(_));
            let z_lo = extracted
                .levels
                .first()
                .copied()
                .unwrap_or(tin_ref.aabb.min.z);
            let z_hi = extracted
                .levels
                .last()
                .copied()
                .unwrap_or(tin_ref.aabb.max.z);
            let z_span = (z_hi - z_lo).max(1e-9);

            let mut out_raw = RawImportData::default();
            for item in &extracted.polylines {
                let poly = &item.polyline;
                let base_spec = if is_levels_mode {
                    &style.value_style
                } else if poly.is_major {
                    &style.major_style
                } else {
                    &style.minor_style
                };

                let color = if style.use_colour_palette {
                    let t = ((poly.elevation - z_lo) / z_span).clamp(0.0, 1.0) as f32;
                    contour_palette_color(t)
                } else {
                    base_spec.color
                };
                let linetype = LineTypePattern::from_dxf_ltype(&base_spec.linetype_name, None);
                let annotation = if style.annotate_contours && (poly.is_major || is_levels_mode) {
                    let text = item
                        .label
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                        .unwrap_or_else(|| format_contour_elevation_label(poly.elevation));
                    Some(ElementAnnotation {
                        text,
                        placement: style.annotation_placement,
                        offset: style.annotation_offset,
                        spacing_m: style.annotation_spacing_m.max(0.0),
                        font_size: style.annotation_font_size.clamp(6.0, 48.0),
                        orient_along_line: style.annotation_orient_along_line,
                    })
                } else {
                    None
                };

                out_raw.strings.polylines.push(Polyline3D {
                    vertices: poly.points.clone(),
                    closed: poly.is_closed,
                    layer: output_layer_name.clone(),
                    string_id: None,
                });
                out_raw.polyline_styles.push(Some(CadEntityStyle {
                    color: Some(color),
                    lineweight_mm: Some(base_spec.lineweight_mm),
                    linetype_name: Some(base_spec.linetype_name.clone()),
                    linetype: Some(linetype),
                    linetype_scale: None,
                    fill_pattern: None,
                    annotation,
                }));
            }

            let level_count = extracted.levels.len();
            let polyline_count = out_raw.strings.polylines.len();
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::ContoursGenerated {
                    output_group_name,
                    output_layer_name,
                    append,
                    close_on_finish,
                    raw: out_raw,
                    level_count,
                    polyline_count,
                    effective_interval: extracted.effective_interval,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }
    }
}

pub(crate) enum BakeSurfaceError {
    Cancelled(String),
    Failed(String),
}

pub(crate) struct BakedSurfaceOutput {
    pub surface_name: String,
    pub cad_layer_id: Option<String>,
    pub source_layer_name: Option<String>,
    pub tin: TinMesh,
    pub bvh: FlatBvh,
    pub hvxsfc_index: Option<HvxSfcIndex>,
    pub hvxsfc_entry: Option<HvxSfcSurfaceEntry>,
    pub audit_recipe: Option<LayerAuditRecipe>,
    pub report: DiagnosticReport,
    pub warnings: usize,
    pub hard_warnings: usize,
}

/// Sanitize `raw` and build a base [`TinMesh`], excluding any closed polylines that match
/// `crop_polygons` so crop boundaries in the same CAD layer/file do not extrapolate the surface
/// across empty areas. Falls back to the unfiltered `raw` if excluding the boundary leaves no
/// triangulatable geometry (e.g., a layer containing only a single 3D closed polygon).
fn build_tin_from_raw_for_crop(
    raw: &RawImportData,
    crop_polygons: &[BoundaryPolygon],
    sanitize_cfg: &SanitizeConfig,
    report: &mut DiagnosticReport,
    surface_name: &str,
) -> Result<TinMesh, String> {
    if raw.mesh.triangles.is_empty() && !crop_polygons.is_empty() {
        if let Some(filtered_raw) =
            exclude_boundary_polylines_from_raw(raw, crop_polygons, sanitize_cfg.snap_tolerance)
        {
            let mut filtered_report = report.clone();
            if let Ok(sanitized) =
                sanitize_raw_data(&filtered_raw, sanitize_cfg, &mut filtered_report)
            {
                if sanitized.vertices.len() >= 3 {
                    if let Ok(tin) = build_cdt(
                        &sanitized.vertices,
                        &sanitized.breaklines,
                        sanitize_cfg.min_triangle_area,
                    ) {
                        *report = filtered_report;
                        return Ok(tin);
                    }
                }
            }
        }
    }

    let sanitized = sanitize_raw_data(raw, sanitize_cfg, report).map_err(|e| e.to_string())?;
    if !sanitized.mesh.triangles.is_empty() {
        TinMesh::from_raw_mesh(
            &sanitized.mesh,
            sanitize_cfg.snap_tolerance,
            sanitize_cfg.min_triangle_area,
        )
        .map_err(|e| e.to_string())
    } else if sanitized.vertices.len() >= 3 {
        build_cdt(
            &sanitized.vertices,
            &sanitized.breaklines,
            sanitize_cfg.min_triangle_area,
        )
        .map_err(|e| e.to_string())
    } else {
        Err(format!(
            "no triangulatable geometry found in '{surface_name}'"
        ))
    }
}

/// Build the un-trimmed, un-cropped base [`TinMesh`] from a [`BuildSurfaceSourcePayload`].
/// Used by the Build TIN live preview to cache the base triangulation per crop selection.
pub(crate) fn build_base_tin_from_source(
    source: BuildSurfaceSourcePayload,
    surface_name: &str,
    crop_polygons: &[BoundaryPolygon],
) -> Result<TinMesh, String> {
    let (raw, mut report) = match source {
        BuildSurfaceSourcePayload::CadLayer { raw, .. } => (raw, DiagnosticReport::new("CAD")),
        BuildSurfaceSourcePayload::ExternalFile { path } => {
            load_raw_file(&path).map_err(|e| e.to_string())?
        }
    };

    let sanitize_cfg = SanitizeConfig::default();
    build_tin_from_raw_for_crop(
        &raw,
        crop_polygons,
        &sanitize_cfg,
        &mut report,
        surface_name,
    )
}

/// Apply optional Trim Long Edges and Crop to Boundary polygons on a base [`TinMesh`].
/// Shared by both `bake_surface_payload` and the Build TIN live preview so preview matches bake 1:1.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_trim_and_crop_to_tin(
    base_tin: &TinMesh,
    trim_max_edge_enabled: bool,
    trim_max_edge_length_m: f64,
    trim_preserve_breaklines: bool,
    trim_boundary_only: bool,
    crop_polygons: &[BoundaryPolygon],
    exclude_polygons: &[BoundaryPolygon],
    progress_ctx: Option<(&AtomicBool, &mpsc::Sender<JobProgress>, u64)>,
) -> Result<TinMesh, BakeSurfaceError> {
    let check_cancel = |stage: &str| -> Result<(), BakeSurfaceError> {
        if let Some((cancel, _, _)) = progress_ctx {
            if is_cancelled(cancel) {
                return Err(BakeSurfaceError::Cancelled(stage.to_string()));
            }
        }
        Ok(())
    };
    let report_prog = |frac: f32, stage: &str, msg: &str| {
        if let Some((_, tx, job_id)) = progress_ctx {
            send_progress(tx, job_id, frac, stage, msg);
        }
    };

    let mut owned: Option<TinMesh> = None;

    if trim_max_edge_enabled && trim_max_edge_length_m.is_finite() && trim_max_edge_length_m > 0.0 {
        check_cancel("Trim Long Edges")?;
        report_prog(0.55, "Trimming Edges", "Filtering long bridge triangles...");
        let scope = if trim_boundary_only {
            EdgeTrimScope::BoundaryPeel
        } else {
            EdgeTrimScope::AllTriangles
        };
        let trimmed = filter_max_edge_length_scoped(
            base_tin,
            trim_max_edge_length_m,
            EdgeLengthMode::Plan2D,
            trim_preserve_breaklines,
            scope,
        )
        .map_err(|e| BakeSurfaceError::Failed(e.to_string()))?;
        owned = Some(trimmed);
    }

    if !crop_polygons.is_empty() || !exclude_polygons.is_empty() {
        check_cancel("Crop Boundary")?;
        report_prog(0.70, "Cropping TIN", "Clipping TIN to boundary polygons...");
        let src = owned.as_ref().unwrap_or(base_tin);
        let pre_bvh = FlatBvh::build(src);
        let cropped =
            clip_tin_to_inclusive_exclusive(src, &pre_bvh, crop_polygons, exclude_polygons, 1e-10)
                .map_err(|e| BakeSurfaceError::Failed(e.to_string()))?;
        owned = Some(cropped);
    }

    let tin = owned.unwrap_or_else(|| base_tin.clone());
    if tin.triangles.is_empty() {
        return Err(BakeSurfaceError::Failed(
            "resulting baked surface has 0 triangles after trim/crop".to_string(),
        ));
    }
    Ok(tin)
}

/// Shared surface baking pipeline:
/// 1. Load/sanitize source geometry (CAD layer or external file)
/// 2. Build TIN (direct 3DFACE mesh or 2.5D CDT)
/// 3. Apply optional Trim Long Edges
/// 4. Apply optional Crop to Boundary polygons
/// 5. Optionally upsert baked mesh into target `.hvxsfc` container
pub(crate) fn bake_surface_payload(
    source: BuildSurfaceSourcePayload,
    options: &BakeSurfaceOptions,
    target_hvxsfc_path: Option<&Path>,
    backup_dir: Option<&Path>,
    progress_ctx: Option<(&AtomicBool, &mpsc::Sender<JobProgress>, u64)>,
) -> Result<BakedSurfaceOutput, BakeSurfaceError> {
    let check_cancel = |stage: &str| -> Result<(), BakeSurfaceError> {
        if let Some((cancel, _, _)) = progress_ctx {
            if is_cancelled(cancel) {
                return Err(BakeSurfaceError::Cancelled(stage.to_string()));
            }
        }
        Ok(())
    };
    let report_prog = |frac: f32, stage: &str, msg: &str| {
        if let Some((_, tx, job_id)) = progress_ctx {
            send_progress(tx, job_id, frac, stage, msg);
        }
    };

    let (raw, mut report, cad_layer_id, source_layer_name, source_path, source_sha256) =
        match source {
            BuildSurfaceSourcePayload::CadLayer {
                cad_layer_id,
                source_layer_name,
                raw,
                source_path,
                source_sha256,
            } => (
                raw,
                DiagnosticReport::new("CAD"),
                Some(cad_layer_id),
                Some(source_layer_name),
                source_path,
                source_sha256,
            ),
            BuildSurfaceSourcePayload::ExternalFile { path } => {
                let (raw, report) =
                    load_raw_file(&path).map_err(|e| BakeSurfaceError::Failed(e.to_string()))?;
                let sha = compute_file_sha256(&path).ok();
                (raw, report, None, None, Some(path), sha)
            }
        };

    check_cancel("Sanitize")?;
    let sanitize_cfg = SanitizeConfig::default();

    check_cancel("Triangulate")?;
    report_prog(0.35, "Triangulating", "Constructing TIN mesh...");
    let all_crop_boundaries: Vec<BoundaryPolygon> = options
        .crop_polygons
        .iter()
        .chain(options.exclude_polygons.iter())
        .cloned()
        .collect();
    let base_tin = build_tin_from_raw_for_crop(
        &raw,
        &all_crop_boundaries,
        &sanitize_cfg,
        &mut report,
        &options.surface_name,
    )
    .map_err(BakeSurfaceError::Failed)?;

    let tin = apply_trim_and_crop_to_tin(
        &base_tin,
        options.trim_max_edge_enabled,
        options.trim_max_edge_length_m,
        options.trim_preserve_breaklines,
        options.trim_boundary_only,
        &options.crop_polygons,
        &options.exclude_polygons,
        progress_ctx,
    )?;

    check_cancel("Build BVH")?;
    report_prog(0.82, "Indexing", "Building spatial BVH...");
    let bvh = FlatBvh::build(&tin);

    let warnings = report.warning_count();
    let hard_warnings = report.hard_warning_count();
    let now_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let audit_recipe = Some(LayerAuditRecipe {
        source_path: source_path.as_ref().map(|p| p.display().to_string()),
        source_sha256: source_sha256.clone(),
        imported_at_unix: Some(now_unix),
        sanitize: source_path.as_ref().map(|p| SanitizeRecipe {
            source_path: p.display().to_string(),
            source_sha256: source_sha256.clone(),
            imported_at_unix: now_unix,
            config: sanitize_cfg,
        }),
        ..LayerAuditRecipe::default()
    });

    let mut resolved_name = options.surface_name.trim().to_string();
    if resolved_name.is_empty() {
        resolved_name = "SURFACE".to_string();
    }

    let (hvxsfc_index, hvxsfc_entry) = if let Some(sfc_path) = target_hvxsfc_path {
        check_cancel("Save .hvxsfc")?;
        report_prog(
            0.90,
            "Saving .hvxsfc",
            &format!("Writing {}...", sfc_path.display()),
        );
        if let Some(parent) = sfc_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| BakeSurfaceError::Failed(format!("mkdir failed: {e}")))?;
            }
        }
        let input = HvxSfcSurfaceInput {
            name: resolved_name.clone(),
            tin: tin.clone(),
            solid_color: options.solid_color,
            audit_recipe: audit_recipe.clone(),
            source_file: source_path
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .map(ToOwned::to_owned),
            source_sha256: source_sha256.clone(),
        };
        let safe_opts = SafeWriteOptions {
            backup_dir: backup_dir.map(Path::to_path_buf),
            max_backups: DEFAULT_MAX_BACKUPS,
            expected_fingerprint: None,
        };
        let (index, final_names, _fp) =
            upsert_surfaces_into_hvxsfc(sfc_path, &[input], options.conflict_policy, &safe_opts)
                .map_err(|e| BakeSurfaceError::Failed(e.to_string()))?;
        if let Some(first_name) = final_names.into_iter().next() {
            resolved_name = first_name;
        }
        let entry = index
            .surfaces
            .iter()
            .find(|e| e.name == resolved_name)
            .cloned();
        (Some(index), entry)
    } else {
        (None, None)
    };

    Ok(BakedSurfaceOutput {
        surface_name: resolved_name,
        cad_layer_id,
        source_layer_name,
        tin,
        bvh,
        hvxsfc_index,
        hvxsfc_entry,
        audit_recipe,
        report,
        warnings,
        hard_warnings,
    })
}

/// Shared file loader for DXF / CSV / `.dat` used by both synchronous helpers and background jobs.
pub(crate) fn load_raw_file(
    path: &Path,
) -> Result<(RawImportData, havex_io::DiagnosticReport), IoError> {
    load_raw_file_layer(path, None)
}

/// Shared file loader with optional layer filter (used for multi-layer formats like `.dgn`).
pub(crate) fn load_raw_file_layer(
    path: &Path,
    layer_name: Option<&str>,
) -> Result<(RawImportData, havex_io::DiagnosticReport), IoError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "dxf" => read_dxf_file(path, &DxfReadOptions::default()),
        "dgn" => read_dgn_file(
            path,
            &DgnReadOptions {
                layer_filter: layer_name.map(|l| vec![l.to_string()]),
            },
        ),
        "dat" => read_ascii_file(path, &AsciiFormatConfig::dat_survey()),
        _ => read_ascii_file(path, &AsciiFormatConfig::csv_xyz()),
    }
}

fn contour_palette_color(t: f32) -> [f32; 4] {
    // 5-stop hypsometric ramp: deep blue -> cyan -> green -> yellow -> red-orange
    let stops: [(f32, [f32; 3]); 5] = [
        (0.00, [0.16, 0.42, 0.90]),
        (0.25, [0.12, 0.78, 0.85]),
        (0.50, [0.22, 0.82, 0.36]),
        (0.75, [0.96, 0.82, 0.18]),
        (1.00, [0.92, 0.28, 0.18]),
    ];
    let t = t.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        if t <= t1 {
            let u = ((t - t0) / (t1 - t0).max(1e-6)).clamp(0.0, 1.0);
            return [
                c0[0] + (c1[0] - c0[0]) * u,
                c0[1] + (c1[1] - c0[1]) * u,
                c0[2] + (c1[2] - c0[2]) * u,
                1.0,
            ];
        }
    }
    [0.92, 0.28, 0.18, 1.0]
}

fn format_contour_elevation_label(z: f64) -> String {
    let s = format!("{z:.3}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" || trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}
