use crate::cmd_inspect::{load_input, AsciiOverrideArgs, InputFormat, ZRuleArg};
use clap::{Args, ValueEnum};
use havex_domain::{BoundarySelection, EdgeLengthMode, SanitizeConfig, TinBuildConfig};
use havex_geom::{
    build_cdt, clip_tin_to_boundaries, filter_max_edge_length_with_options, Aabb3, BoundaryFeature,
    BoundaryPolygon, FlatBvh, PointCloud, RawTriangleMesh, StringSet, TinMesh,
};
use havex_io::{
    exclude_boundary_polylines_from_raw, extract_boundary_features_with_mode, sanitize_raw_data,
    write_tin_dxf_3dface_with_breaklines, BoundaryHoleMode, DiagnosticReport, IoError,
    RawImportData, Severity,
};
use serde::Serialize;
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum EdgeModeArg {
    #[value(name = "2d")]
    Plan2D,
    #[value(name = "3d")]
    Slope3D,
}

impl From<EdgeModeArg> for EdgeLengthMode {
    fn from(value: EdgeModeArg) -> Self {
        match value {
            EdgeModeArg::Plan2D => Self::Plan2D,
            EdgeModeArg::Slope3D => Self::Slope3D,
        }
    }
}

#[derive(Debug, Args)]
pub struct BuildTinArgs {
    /// Input survey file path (DXF ASCII, CSV, or `.dat`).
    pub input: PathBuf,
    /// Input format override (default: infer from file extension).
    #[arg(long, value_enum, default_value_t = InputFormat::Auto)]
    pub format: InputFormat,
    /// Optional comma-separated list of layer names to include from multi-layer inputs.
    #[arg(long, value_delimiter = ',')]
    pub layers: Vec<String>,
    /// Force building TIN directly from `3DFACE` triangles instead of running 2.5D CDT.
    #[arg(long)]
    pub from_3dface: bool,
    /// XY spatial snap tolerance in meters.
    #[arg(long, default_value_t = 0.001)]
    pub snap_tolerance: f64,
    /// Z aggregation policy for snapped duplicate XY points.
    #[arg(long, value_enum, default_value_t = ZRuleArg::Average)]
    pub z_rule: ZRuleArg,
    /// Z conflict threshold in meters for snapped duplicates.
    #[arg(long, default_value_t = 0.05)]
    pub z_conflict_threshold: f64,
    /// Elevation difference threshold (m) for breakline crossing Hard Warnings.
    #[arg(long, default_value_t = 0.10)]
    pub breakline_z_warning: f64,
    /// Minimum valid elevation (m).
    #[arg(long, default_value_t = -999.0)]
    pub min_z: f64,
    /// Maximum valid elevation (m).
    #[arg(long, default_value_t = 9_999.0)]
    pub max_z: f64,
    /// Quarantine points with exact Z == 0.0.
    #[arg(long)]
    pub reject_zero_z: bool,
    /// Maximum chord error (m) for DXF `LWPOLYLINE` BULGE tessellation.
    #[arg(long, default_value_t = 0.05)]
    pub bulge_chord_error: f64,
    /// Minimum valid 2D triangle area (m^2).
    #[arg(long, default_value_t = 1e-10)]
    pub min_triangle_area: f64,
    #[command(flatten)]
    pub ascii: AsciiOverrideArgs,
    /// Optional maximum edge length filter in meters.
    #[arg(long)]
    pub max_edge_length: Option<f64>,
    /// Distance metric for `--max-edge-length` (`2d` or `3d`).
    #[arg(long, value_enum, default_value_t = EdgeModeArg::Plan2D)]
    pub edge_mode: EdgeModeArg,
    /// Exempt locked breakline edges from `--max-edge-length` removal (preserves long straight bench walls).
    #[arg(long)]
    pub preserve_breaklines: bool,
    /// Optional closed boundary polygon file (DXF/CSV/`.dat`) for exact TIN clipping.
    #[arg(long)]
    pub clip_boundary: Option<PathBuf>,
    /// Optional layer name filter when reading `--clip-boundary`.
    #[arg(long)]
    pub clip_layer: Option<String>,
    /// Optional comma-separated 1-based boundary feature IDs to clip against (default: all features).
    #[arg(long, value_delimiter = ',')]
    pub clip_ids: Vec<u32>,
    /// Optional comma-separated boundary feature labels (case-insensitive) to clip against.
    #[arg(long, value_delimiter = ',')]
    pub clip_labels: Vec<String>,
    /// Maximum 2D distance (m) between first and last vertex to auto-detect a closed boundary loop.
    #[arg(long, default_value_t = 0.001)]
    pub close_tolerance: f64,
    /// Enable even-odd nesting to treat nested closed rings as interior holes (default: independent features).
    #[arg(long)]
    pub detect_holes: bool,
    /// Optional output path to export TIN as ASCII DXF R12 `3DFACE`.
    #[arg(long)]
    pub out_dxf: Option<PathBuf>,
    /// DXF layer name for exported `3DFACE` triangles.
    #[arg(long, default_value = "HAVEX_TIN")]
    pub dxf_layer: String,
    /// Optional DXF layer name to also export locked breakline edges as `LINE` entities.
    #[arg(long)]
    pub breakline_layer: Option<String>,
    /// Print build report as JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
    /// Optional path to write JSON build + diagnostic report.
    #[arg(long)]
    pub report_out: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
struct TinMeshStats {
    source_mode: String,
    vertex_count: usize,
    triangle_count: usize,
    breakline_edge_count: usize,
    area_2d: f64,
    area_3d: f64,
    aabb: Aabb3,
    elapsed_ms: f64,
    warnings: usize,
    hard_warnings: usize,
}

#[derive(Debug, Serialize)]
struct BuildTinReport {
    stats: TinMeshStats,
    tin_config: TinBuildConfig,
    diagnostics: DiagnosticReport,
}

pub fn run_build_tin(args: &BuildTinArgs) -> Result<(), String> {
    let start = Instant::now();

    let (raw_full, mut report) = load_input(
        &args.input,
        args.format,
        args.bulge_chord_error,
        &args.ascii,
    )
    .map_err(|e| e.to_string())?;

    let raw = if args.layers.is_empty() {
        raw_full
    } else {
        filter_raw_by_layers(&raw_full, &args.layers)
    };

    let sanitize_cfg = SanitizeConfig {
        snap_tolerance: args.snap_tolerance,
        z_aggregation: args.z_rule.into(),
        z_conflict_threshold: args.z_conflict_threshold,
        breakline_z_warning_threshold: args.breakline_z_warning,
        min_z: args.min_z,
        max_z: args.max_z,
        reject_zero_z: args.reject_zero_z,
        bulge_chord_error: args.bulge_chord_error,
        min_triangle_area: args.min_triangle_area,
    };

    let mut boundary_selection = BoundarySelection::None;
    let mut clip_summary: Option<(String, Vec<String>)> = None;
    let mut selected_clip_polys: Vec<BoundaryPolygon> = Vec::new();
    if let Some(boundary_path) = &args.clip_boundary {
        let (b_raw, _b_rep) = load_input(
            boundary_path,
            InputFormat::Auto,
            args.bulge_chord_error,
            &AsciiOverrideArgs::default(),
        )
        .map_err(|e| format!("failed to read clip boundary: {e}"))?;
        let hole_mode = if args.detect_holes {
            BoundaryHoleMode::AutoNestedHoles
        } else {
            BoundaryHoleMode::Independent
        };
        let features = extract_boundary_features_with_mode(
            &b_raw,
            args.clip_layer.as_deref(),
            args.close_tolerance,
            hole_mode,
        )
        .map_err(|e| format!("failed to extract clip boundaries: {e}"))?;

        let layer_id = args
            .clip_layer
            .clone()
            .unwrap_or_else(|| boundary_path.display().to_string());

        let (selected_polys, used_labels, selection) =
            select_clip_features(features, &args.clip_ids, &args.clip_labels, layer_id)
                .map_err(|e| e.to_string())?;
        boundary_selection = selection;

        if selected_polys.is_empty() {
            return Err("no matching closed boundary features found for clipping".to_string());
        }

        let mode_str = match hole_mode {
            BoundaryHoleMode::Independent => "independent",
            BoundaryHoleMode::AutoNestedHoles => "auto_nested_holes",
        }
        .to_string();
        clip_summary = Some((mode_str, used_labels));
        selected_clip_polys = selected_polys;
    }

    let mut mesh_opt: Option<TinMesh> = None;
    let mut source_mode = "cdt".to_string();
    if !args.from_3dface && raw.mesh.triangles.is_empty() && !selected_clip_polys.is_empty() {
        if let Some(filtered_raw) =
            exclude_boundary_polylines_from_raw(&raw, &selected_clip_polys, args.close_tolerance)
        {
            let mut filtered_report = report.clone();
            if let Ok(sanitized_f) =
                sanitize_raw_data(&filtered_raw, &sanitize_cfg, &mut filtered_report)
            {
                if sanitized_f.vertices.len() >= 3 {
                    if let Ok(cdt) = build_cdt(
                        &sanitized_f.vertices,
                        &sanitized_f.breaklines,
                        args.min_triangle_area,
                    ) {
                        report = filtered_report;
                        mesh_opt = Some(cdt);
                    }
                }
            }
        }
    }

    let mut mesh: TinMesh = if let Some(m) = mesh_opt {
        m
    } else {
        let sanitized =
            sanitize_raw_data(&raw, &sanitize_cfg, &mut report).map_err(|e| e.to_string())?;

        let use_3dface = args.from_3dface
            || (sanitized.vertices.is_empty()
                && sanitized.breaklines.is_empty()
                && sanitized.mesh.triangle_count() > 0);

        source_mode = if use_3dface { "3dface" } else { "cdt" }.to_string();

        if use_3dface {
            TinMesh::from_raw_mesh(&sanitized.mesh, args.snap_tolerance, args.min_triangle_area)
                .map_err(|e| e.to_string())?
        } else {
            build_cdt(
                &sanitized.vertices,
                &sanitized.breaklines,
                args.min_triangle_area,
            )
            .map_err(|e| e.to_string())?
        }
    };

    let edge_mode: EdgeLengthMode = args.edge_mode.into();
    if let Some(max_edge) = args.max_edge_length {
        mesh = filter_max_edge_length_with_options(
            &mesh,
            max_edge,
            edge_mode,
            args.preserve_breaklines,
        )
        .map_err(|e| e.to_string())?;
    }

    if !selected_clip_polys.is_empty() {
        let bvh = FlatBvh::build(&mesh);
        mesh = clip_tin_to_boundaries(&mesh, &bvh, &selected_clip_polys, args.min_triangle_area)
            .map_err(|e| format!("failed to clip TIN: {e}"))?;
    }

    if let Some(out_dxf) = &args.out_dxf {
        write_tin_dxf_3dface_with_breaklines(
            out_dxf,
            &mesh,
            &args.dxf_layer,
            args.breakline_layer.as_deref(),
        )
        .map_err(|e| format!("failed to write DXF output: {e}"))?;
    }

    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    let mut warnings = 0usize;
    let mut hard_warnings = 0usize;
    for issue in &report.issues {
        match issue.severity {
            Severity::Warning => warnings += 1,
            Severity::HardWarning => hard_warnings += 1,
            Severity::Info => {}
        }
    }

    let tin_config = TinBuildConfig {
        max_edge_length: args.max_edge_length,
        edge_length_mode: edge_mode,
        clip_boundary_id: args.clip_boundary.as_ref().map(|p| p.display().to_string()),
        boundary_selection,
        min_triangle_area: args.min_triangle_area,
        layer_filter: args.layers.clone(),
    };

    let build_report = BuildTinReport {
        stats: TinMeshStats {
            source_mode,
            vertex_count: mesh.vertex_count(),
            triangle_count: mesh.triangle_count(),
            breakline_edge_count: mesh.breakline_edges.len(),
            area_2d: mesh.area_2d(),
            area_3d: mesh.area_3d(),
            aabb: mesh.aabb,
            elapsed_ms,
            warnings,
            hard_warnings,
        },
        tin_config,
        diagnostics: report,
    };

    if let Some(report_path) = &args.report_out {
        let json_str = serde_json::to_string_pretty(&build_report)
            .map_err(|e| format!("failed to serialize JSON report: {e}"))?;
        fs::write(report_path, json_str)
            .map_err(|e| format!("failed to write report file: {e}"))?;
    }

    if args.json {
        let json_str = serde_json::to_string_pretty(&build_report)
            .map_err(|e| format!("failed to serialize JSON report: {e}"))?;
        println!("{json_str}");
    } else {
        let s = &build_report.stats;
        println!("TIN Build Summary (mode: {})", s.source_mode);
        println!("  Vertices:        {}", s.vertex_count);
        println!("  Triangles:       {}", s.triangle_count);
        println!("  Breaklines:      {}", s.breakline_edge_count);
        println!("  2D Area:         {:.3} m^2", s.area_2d);
        println!("  3D Area:         {:.3} m^2", s.area_3d);
        println!(
            "  AABB Easting:    [{:.3}, {:.3}]",
            s.aabb.min.x, s.aabb.max.x
        );
        println!(
            "  AABB Northing:   [{:.3}, {:.3}]",
            s.aabb.min.y, s.aabb.max.y
        );
        println!(
            "  AABB Elevation:  [{:.3}, {:.3}]",
            s.aabb.min.z, s.aabb.max.z
        );
        println!("  Duration:        {:.2} ms", s.elapsed_ms);
        println!(
            "  Sanitize Status: {} warnings, {} hard warnings",
            s.warnings, s.hard_warnings
        );
        if let Some((mode_str, labels)) = &clip_summary {
            println!(
                "  Clip Boundary:   {} feature(s) [mode: {}] ({})",
                labels.len(),
                mode_str,
                labels.join(", ")
            );
        }
        if let Some(out_dxf) = &args.out_dxf {
            println!("  Exported DXF:    {}", out_dxf.display());
        }
    }

    Ok(())
}

pub(crate) fn select_clip_features(
    features: Vec<BoundaryFeature>,
    clip_ids: &[u32],
    clip_labels: &[String],
    layer_id: String,
) -> Result<(Vec<BoundaryPolygon>, Vec<String>, BoundarySelection), IoError> {
    if clip_ids.is_empty() && clip_labels.is_empty() {
        let labels: Vec<String> = features.iter().map(|f| f.label.clone()).collect();
        let polys: Vec<BoundaryPolygon> = features.into_iter().map(|f| f.polygon).collect();
        return Ok((polys, labels, BoundarySelection::AllInLayer { layer_id }));
    }

    let wanted_ids: BTreeSet<u32> = clip_ids.iter().copied().collect();
    let mut missing_labels: Vec<String> = Vec::new();
    for lbl in clip_labels {
        let needle = lbl.trim();
        if !features
            .iter()
            .any(|f| f.label.eq_ignore_ascii_case(needle))
        {
            missing_labels.push(needle.to_string());
        }
    }
    if !missing_labels.is_empty() {
        return Err(IoError::InvalidConfig(format!(
            "clip boundary label(s) not found: {}",
            missing_labels.join(", ")
        )));
    }

    let mut matched_ids: BTreeSet<u32> = BTreeSet::new();
    let mut polys: Vec<BoundaryPolygon> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    for feat in features {
        let id_match = wanted_ids.contains(&feat.id);
        let label_match = clip_labels
            .iter()
            .any(|lbl| feat.label.eq_ignore_ascii_case(lbl.trim()));
        if id_match || label_match {
            matched_ids.insert(feat.id);
            labels.push(feat.label);
            polys.push(feat.polygon);
        }
    }
    Ok((
        polys,
        labels,
        BoundarySelection::SelectedFeatures {
            layer_id,
            feature_ids: matched_ids.into_iter().collect(),
        },
    ))
}

pub(crate) fn filter_raw_by_layers(raw: &RawImportData, layers: &[String]) -> RawImportData {
    let allowed: BTreeSet<&str> = layers.iter().map(String::as_str).collect();

    let mut points = PointCloud::new();
    let mut point_colors = Vec::new();
    let mut point_markers = Vec::new();
    for (idx, (pt, layer)) in raw
        .points
        .points
        .iter()
        .zip(raw.points.layers.iter())
        .enumerate()
    {
        if allowed.contains(layer.as_str()) {
            points.push(*pt, layer.clone());
            point_colors.push(raw.point_colors.get(idx).copied().flatten());
            point_markers.push(raw.point_markers.get(idx).copied().flatten());
        }
    }

    let mut strings = StringSet::new();
    let mut polyline_styles = Vec::new();
    for (idx, poly) in raw.strings.polylines.iter().enumerate() {
        if allowed.contains(poly.layer.as_str()) {
            strings.polylines.push(poly.clone());
            polyline_styles.push(raw.polyline_styles.get(idx).cloned().flatten());
        }
    }

    let mut mesh = RawTriangleMesh::new();
    let mut mesh_triangle_colors = Vec::new();
    for (idx, (tri, layer)) in raw
        .mesh
        .triangles
        .iter()
        .zip(raw.mesh.layers.iter())
        .enumerate()
    {
        if allowed.contains(layer.as_str()) {
            if let (Some(&a), Some(&b), Some(&c)) = (
                raw.mesh.vertices.get(tri[0] as usize),
                raw.mesh.vertices.get(tri[1] as usize),
                raw.mesh.vertices.get(tri[2] as usize),
            ) {
                mesh.push_triangle(a, b, c, layer.clone());
                mesh_triangle_colors.push(raw.mesh_triangle_colors.get(idx).copied().flatten());
            }
        }
    }

    let texts = raw
        .texts
        .iter()
        .filter(|t| allowed.contains(t.layer.as_str()))
        .cloned()
        .collect();

    let layer_styles = raw
        .layer_styles
        .iter()
        .filter(|(k, _)| allowed.contains(k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();

    RawImportData {
        points,
        strings,
        mesh,
        texts,
        layer_styles,
        polyline_styles,
        point_colors,
        point_markers,
        mesh_triangle_colors,
        entity_ids: Default::default(),
        entity_metadata: Default::default(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use havex_geom::{Aabb2, Vec2};

    fn sample_features() -> Vec<BoundaryFeature> {
        let mk = |id: u32, label: &str| BoundaryFeature {
            id,
            label: label.to_string(),
            source_layer: "BLOCKS".to_string(),
            polygon: BoundaryPolygon {
                exterior: vec![
                    Vec2::new(0.0, 0.0),
                    Vec2::new(10.0, 0.0),
                    Vec2::new(10.0, 10.0),
                    Vec2::new(0.0, 10.0),
                ],
                holes: vec![],
            },
            aabb: Aabb2::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0)),
            area_2d: 100.0,
            exterior_z: Vec::new(),
            holes_z: Vec::new(),
        };
        vec![mk(1, "P814_B11"), mk(2, "P814_B12"), mk(3, "BLOCKS#3")]
    }

    #[test]
    fn select_clip_features_case_insensitive_labels_and_missing_error() {
        let (polys, labels, sel) = select_clip_features(
            sample_features(),
            &[],
            &["p814_b11".to_string(), "P814_B12".to_string()],
            "BLOCKS".to_string(),
        )
        .unwrap();
        assert_eq!(polys.len(), 2);
        assert_eq!(labels, vec!["P814_B11", "P814_B12"]);
        assert_eq!(
            sel,
            BoundarySelection::SelectedFeatures {
                layer_id: "BLOCKS".to_string(),
                feature_ids: vec![1, 2],
            }
        );

        let err = select_clip_features(
            sample_features(),
            &[],
            &["P814_B11".to_string(), "NON_EXISTENT_BLK".to_string()],
            "BLOCKS".to_string(),
        )
        .unwrap_err();
        assert!(matches!(err, IoError::InvalidConfig(_)));
        assert!(err.to_string().contains("NON_EXISTENT_BLK"));
    }
}
