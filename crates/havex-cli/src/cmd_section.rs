use crate::cmd_inspect::{load_input, AsciiOverrideArgs, InputFormat};
use crate::cmd_tin::EdgeModeArg;
use crate::cmd_volume::load_surface_tin_with_diagnostics;
use clap::{Args, ValueEnum};
use havex_domain::SanitizeConfig;
use havex_geom::{
    slice_batch_multi_seam, slice_batch_surfaces, slice_multi_seam_section, slice_surfaces,
    BatchSectionConfig, BatchSectionItem, FlatBvh, MultiSeamSectionResult, SeamSectionSpec,
    SectionPolyline, SurfaceSectionInput, SurfaceSectionProfile, TinMesh, Vec2,
};
use havex_io::{
    load_project, write_batch_sections_csv, write_batch_sections_dxf, write_section_csv,
    write_section_dxf, HvxGeometry, SectionDxfMode, SectionDxfOptions,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SectionDxfModeArg {
    /// 2D engineering sheet (`X = chainage`, `Y = Z * ve`, `Z = 0`).
    #[value(name = "2d")]
    Sheet2D,
    /// 3D UTM coordinates (`Easting, Northing, Z`).
    #[value(name = "3d")]
    Utm3D,
}

#[derive(Debug, Args)]
pub struct SectionArgs {
    /// Repeatable surface input (`PATH` or `NAME=PATH`) in DXF, CSV, or `.dat` format.
    #[arg(long = "surface")]
    pub surfaces: Vec<String>,
    /// Optional `.havex/` project directory whose TIN surface layers will be sliced.
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// Optional comma-separated layer IDs or names to select when using `--project`.
    #[arg(long, value_delimiter = ',')]
    pub project_layers: Vec<String>,
    /// Optional Topo surface file path (enables multi-seam clamping when used with `--seam`).
    #[arg(long)]
    pub topo: Option<PathBuf>,
    /// Optional Pit Base surface file path (enables multi-seam clamping when used with `--seam`).
    #[arg(long)]
    pub pit_base: Option<PathBuf>,
    /// Repeatable coal seam specification ordered top-to-bottom: `NAME=ROOF_PATH,FLOOR_PATH`.
    #[arg(long = "seam")]
    pub seams: Vec<String>,
    /// Force building input TINs directly from `3DFACE` triangles instead of running 2.5D CDT.
    #[arg(long)]
    pub from_3dface: bool,
    /// Optional maximum edge length filter in meters.
    #[arg(long)]
    pub max_edge_length: Option<f64>,
    /// Distance metric for `--max-edge-length` (`2d` or `3d`).
    #[arg(long, value_enum, default_value_t = EdgeModeArg::Plan2D)]
    pub edge_mode: EdgeModeArg,
    /// Exempt locked breakline edges from `--max-edge-length` removal.
    #[arg(long)]
    pub preserve_breaklines: bool,
    /// Single cross-section cut line as semicolon-separated `E,N` vertices (`e1,n1;e2,n2;...`).
    #[arg(long, allow_hyphen_values = true)]
    pub line: Option<String>,
    /// Single cross-section cut line loaded from the first polyline in a DXF/CSV/`.dat` file.
    #[arg(long)]
    pub line_file: Option<PathBuf>,
    /// Batch baseline polyline as semicolon-separated `E,N` vertices (`e1,n1;e2,n2;...`).
    #[arg(long, allow_hyphen_values = true)]
    pub baseline: Option<String>,
    /// Batch baseline polyline loaded from the first polyline in a DXF/CSV/`.dat` file.
    #[arg(long)]
    pub baseline_file: Option<PathBuf>,
    /// Station interval along baseline in meters (required in batch mode).
    #[arg(long)]
    pub interval: Option<f64>,
    /// Symmetric total corridor width in meters (sets left = right = width / 2).
    #[arg(long)]
    pub width: Option<f64>,
    /// Perpendicular corridor width to the left of baseline tangent in meters.
    #[arg(long)]
    pub left_width: Option<f64>,
    /// Perpendicular corridor width to the right of baseline tangent in meters.
    #[arg(long)]
    pub right_width: Option<f64>,
    /// Starting station offset along baseline in meters.
    #[arg(long, default_value_t = 0.0)]
    pub start_station: f64,
    /// Append an extra section at the exact end of the baseline when not an interval multiple.
    #[arg(long)]
    pub include_end: bool,
    /// Section identifier used in single-section CSV export.
    #[arg(long, default_value = "SEC_001")]
    pub section_id: String,
    /// Optional output path to export section points as CSV.
    #[arg(long)]
    pub out_csv: Option<PathBuf>,
    /// Optional output path to export section profiles as ASCII DXF.
    #[arg(long)]
    pub out_dxf: Option<PathBuf>,
    /// DXF coordinate mode (`2d` sheet or `3d` UTM).
    #[arg(long, value_enum, default_value_t = SectionDxfModeArg::Utm3D)]
    pub dxf_mode: SectionDxfModeArg,
    /// Vertical exaggeration multiplier for `--dxf-mode 2d`.
    #[arg(long, default_value_t = 1.0)]
    pub ve: f64,
    /// Row spacing in meters for batch `--dxf-mode 2d` (`0` = auto).
    #[arg(long, default_value_t = 0.0)]
    pub row_spacing: f64,
    /// Column spacing in meters for batch `--dxf-mode 2d` (`0` = auto).
    #[arg(long, default_value_t = 0.0)]
    pub col_spacing: f64,
    /// Number of columns per row for batch `--dxf-mode 2d`.
    #[arg(long, default_value_t = 1)]
    pub columns: usize,
    /// Optional DXF layer name prefix.
    #[arg(long)]
    pub layer_prefix: Option<String>,
    /// Print summary as JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Serialize)]
struct SectionSummaryReport {
    mode: String,
    section_count: usize,
    surface_count: usize,
    seam_count: usize,
    total_samples: usize,
    elapsed_ms: f64,
    out_csv: Option<String>,
    out_dxf: Option<String>,
}

pub(crate) struct LoadedTinSurface {
    pub name: String,
    pub mesh: TinMesh,
    pub bvh: FlatBvh,
}

struct LoadedSeam {
    name: String,
    roof: LoadedTinSurface,
    floor: LoadedTinSurface,
}

pub(crate) enum SectionExecutionResult {
    Single {
        section_id: String,
        profiles: Vec<SurfaceSectionProfile>,
        multi_seam: Option<Box<MultiSeamSectionResult>>,
    },
    Batch {
        items: Vec<BatchSectionItem>,
    },
}

pub fn run_section(args: &SectionArgs) -> Result<(), String> {
    let start = Instant::now();
    let dxf_options = build_section_dxf_options(
        args.dxf_mode,
        args.ve,
        args.row_spacing,
        args.col_spacing,
        args.columns,
        args.layer_prefix.clone(),
    )?;

    let (exec, surface_count, seam_count) = execute_section_slicing(args)?;

    match &exec {
        SectionExecutionResult::Single {
            section_id,
            profiles,
            multi_seam,
        } => {
            if let Some(out_csv) = &args.out_csv {
                let seams = multi_seam
                    .as_ref()
                    .map_or(&[][..], |ms| ms.seams.as_slice());
                write_section_csv(out_csv, section_id, None, profiles, seams)
                    .map_err(|e| format!("failed to write section CSV: {e}"))?;
            }
            if let Some(out_dxf) = &args.out_dxf {
                write_section_dxf(out_dxf, profiles, &dxf_options)
                    .map_err(|e| format!("failed to write section DXF: {e}"))?;
            }
        }
        SectionExecutionResult::Batch { items } => {
            if let Some(out_csv) = &args.out_csv {
                write_batch_sections_csv(out_csv, items)
                    .map_err(|e| format!("failed to write batch section CSV: {e}"))?;
            }
            if let Some(out_dxf) = &args.out_dxf {
                write_batch_sections_dxf(out_dxf, items, &dxf_options)
                    .map_err(|e| format!("failed to write batch section DXF: {e}"))?;
            }
        }
    }

    let (mode, section_count, total_samples) = match &exec {
        SectionExecutionResult::Single { profiles, .. } => {
            let n: usize = profiles
                .iter()
                .flat_map(|p| p.segments.iter())
                .map(|s| s.samples.len())
                .sum();
            ("single".to_string(), 1usize, n)
        }
        SectionExecutionResult::Batch { items } => {
            let n: usize = items
                .iter()
                .flat_map(|it| it.profiles.iter())
                .flat_map(|p| p.segments.iter())
                .map(|s| s.samples.len())
                .sum();
            ("batch".to_string(), items.len(), n)
        }
    };

    let report = SectionSummaryReport {
        mode,
        section_count,
        surface_count,
        seam_count,
        total_samples,
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        out_csv: args.out_csv.as_ref().map(|p| p.display().to_string()),
        out_dxf: args.out_dxf.as_ref().map(|p| p.display().to_string()),
    };

    if args.json {
        let json_str = serde_json::to_string_pretty(&report)
            .map_err(|e| format!("failed to serialize section summary JSON: {e}"))?;
        println!("{json_str}");
    } else {
        println!("Cross-Section Summary ({})", report.mode);
        println!("  Sections:      {}", report.section_count);
        println!("  Surfaces:      {}", report.surface_count);
        if report.seam_count > 0 {
            println!("  Seams:         {}", report.seam_count);
        }
        println!("  Total Samples: {}", report.total_samples);
        println!("  Duration:      {:.2} ms", report.elapsed_ms);
        if let Some(ref p) = report.out_csv {
            println!("  Exported CSV:  {p}");
        }
        if let Some(ref p) = report.out_dxf {
            println!("  Exported DXF:  {p}");
        }
    }

    Ok(())
}

pub(crate) fn build_section_dxf_options(
    dxf_mode: SectionDxfModeArg,
    ve: f64,
    row_spacing: f64,
    col_spacing: f64,
    columns: usize,
    layer_prefix: Option<String>,
) -> Result<SectionDxfOptions, String> {
    let mode = match dxf_mode {
        SectionDxfModeArg::Sheet2D => {
            if !ve.is_finite() || ve <= 0.0 {
                return Err(format!("--ve must be finite and > 0, got {ve}"));
            }
            SectionDxfMode::Sheet2D {
                vertical_exaggeration: ve,
                row_spacing_m: row_spacing,
                col_spacing_m: col_spacing,
                columns: columns.max(1),
            }
        }
        SectionDxfModeArg::Utm3D => SectionDxfMode::Utm3D,
    };
    Ok(SectionDxfOptions { mode, layer_prefix })
}

pub(crate) fn execute_section_slicing(
    args: &SectionArgs,
) -> Result<(SectionExecutionResult, usize, usize), String> {
    let has_single = args.line.is_some() || args.line_file.is_some();
    let has_batch = args.baseline.is_some() || args.baseline_file.is_some();
    if has_single && has_batch {
        return Err(
            "specify either single section (--line/--line-file) OR batch section (--baseline/--baseline-file), not both"
                .to_string(),
        );
    }
    if !has_single && !has_batch {
        return Err(
            "missing section geometry: provide (--line/--line-file) or (--baseline/--baseline-file)"
                .to_string(),
        );
    }

    let sanitize_cfg = SanitizeConfig::default();
    let mut loaded_surfaces: Vec<LoadedTinSurface> = Vec::new();

    if let Some(project_dir) = &args.project {
        loaded_surfaces.extend(load_project_tin_surfaces(
            project_dir,
            &args.project_layers,
        )?);
    }

    for spec in &args.surfaces {
        let (name, path) = parse_named_path(spec)?;
        loaded_surfaces.push(load_tin_surface(
            &name,
            &path,
            args.from_3dface,
            &sanitize_cfg,
            args.max_edge_length,
            args.edge_mode,
            args.preserve_breaklines,
        )?);
    }

    let loaded_topo = match &args.topo {
        Some(path) => Some(load_tin_surface(
            "TOPO",
            path,
            args.from_3dface,
            &sanitize_cfg,
            args.max_edge_length,
            args.edge_mode,
            args.preserve_breaklines,
        )?),
        None => None,
    };
    let loaded_pit_base = match &args.pit_base {
        Some(path) => Some(load_tin_surface(
            "PIT_BASE",
            path,
            args.from_3dface,
            &sanitize_cfg,
            args.max_edge_length,
            args.edge_mode,
            args.preserve_breaklines,
        )?),
        None => None,
    };

    let mut loaded_seams: Vec<LoadedSeam> = Vec::with_capacity(args.seams.len());
    for spec in &args.seams {
        let (name, roof_path, floor_path) = parse_seam_paths(spec)?;
        let roof = load_tin_surface(
            &format!("{name} (Roof)"),
            &roof_path,
            args.from_3dface,
            &sanitize_cfg,
            args.max_edge_length,
            args.edge_mode,
            args.preserve_breaklines,
        )?;
        let floor = load_tin_surface(
            &format!("{name} (Floor)"),
            &floor_path,
            args.from_3dface,
            &sanitize_cfg,
            args.max_edge_length,
            args.edge_mode,
            args.preserve_breaklines,
        )?;
        loaded_seams.push(LoadedSeam { name, roof, floor });
    }

    let use_multi_seam =
        !loaded_seams.is_empty() || loaded_topo.is_some() || loaded_pit_base.is_some();
    if loaded_surfaces.is_empty() && !use_multi_seam {
        return Err(
            "no surfaces provided: specify --surface, --project, or --topo/--pit-base/--seam"
                .to_string(),
        );
    }

    let total_surface_count = loaded_surfaces.len()
        + usize::from(loaded_topo.is_some())
        + usize::from(loaded_pit_base.is_some())
        + loaded_seams.len() * 2;
    let seam_count = loaded_seams.len();

    let surface_inputs: Vec<SurfaceSectionInput<'_>> = loaded_surfaces
        .iter()
        .map(|s| SurfaceSectionInput {
            name: s.name.as_str(),
            mesh: &s.mesh,
            bvh: &s.bvh,
        })
        .collect();
    let topo_ref = loaded_topo
        .as_ref()
        .map(|s| (s.name.as_str(), &s.mesh, &s.bvh));
    let base_ref = loaded_pit_base
        .as_ref()
        .map(|s| (s.name.as_str(), &s.mesh, &s.bvh));
    let seam_specs: Vec<SeamSectionSpec<'_>> = loaded_seams
        .iter()
        .map(|s| SeamSectionSpec {
            name: s.name.as_str(),
            roof: &s.roof.mesh,
            roof_bvh: &s.roof.bvh,
            floor: &s.floor.mesh,
            floor_bvh: &s.floor.bvh,
        })
        .collect();

    if has_single {
        let cut_line = resolve_polyline(args.line.as_deref(), args.line_file.as_deref())?;
        let mut profiles = slice_surfaces(&surface_inputs, &cut_line);
        let multi_seam = if use_multi_seam {
            let ms = slice_multi_seam_section(&cut_line, topo_ref, base_ref, &seam_specs);
            if let Some(ref p) = ms.topo {
                profiles.push(p.clone());
            }
            if let Some(ref p) = ms.pit_base {
                profiles.push(p.clone());
            }
            profiles.extend(ms.seam_roofs.iter().cloned());
            profiles.extend(ms.seam_floors.iter().cloned());
            Some(Box::new(ms))
        } else {
            None
        };
        Ok((
            SectionExecutionResult::Single {
                section_id: args.section_id.clone(),
                profiles,
                multi_seam,
            },
            total_surface_count,
            seam_count,
        ))
    } else {
        let baseline = resolve_polyline(args.baseline.as_deref(), args.baseline_file.as_deref())?;
        let batch_cfg = build_batch_config(
            args.interval,
            args.width,
            args.left_width,
            args.right_width,
            args.start_station,
            args.include_end,
        )?;

        let mut items = if use_multi_seam {
            slice_batch_multi_seam(&baseline, &batch_cfg, topo_ref, base_ref, &seam_specs)
                .map_err(|e| format!("batch multi-seam section failed: {e}"))?
        } else {
            slice_batch_surfaces(&baseline, &batch_cfg, &surface_inputs)
                .map_err(|e| format!("batch surface section failed: {e}"))?
        };

        if use_multi_seam && !surface_inputs.is_empty() {
            let extra = slice_batch_surfaces(&baseline, &batch_cfg, &surface_inputs)
                .map_err(|e| format!("batch extra surface section failed: {e}"))?;
            for (dst, src) in items.iter_mut().zip(extra) {
                let mut combined = src.profiles;
                combined.append(&mut dst.profiles);
                dst.profiles = combined;
            }
        }

        Ok((
            SectionExecutionResult::Batch { items },
            total_surface_count,
            seam_count,
        ))
    }
}

pub(crate) fn build_batch_config(
    interval: Option<f64>,
    width: Option<f64>,
    left_width: Option<f64>,
    right_width: Option<f64>,
    start_station: f64,
    include_end: bool,
) -> Result<BatchSectionConfig, String> {
    let interval_m = interval.ok_or_else(|| "--interval is required in batch mode".to_string())?;
    let (lw, rw) = match (width, left_width, right_width) {
        (Some(w), None, None) => (0.5 * w, 0.5 * w),
        (None, Some(l), Some(r)) => (l, r),
        (None, Some(l), None) => (l, 0.0),
        (None, None, Some(r)) => (0.0, r),
        (Some(_), _, _) => {
            return Err(
                "specify either --width OR (--left-width/--right-width), not both".to_string(),
            )
        }
        (None, None, None) => return Err(
            "corridor width required in batch mode: provide --width or --left-width/--right-width"
                .to_string(),
        ),
    };
    Ok(BatchSectionConfig {
        interval_m,
        left_width_m: lw,
        right_width_m: rw,
        start_station_m: start_station,
        include_end_station: include_end,
    })
}

pub(crate) fn resolve_polyline(
    inline: Option<&str>,
    file: Option<&Path>,
) -> Result<SectionPolyline, String> {
    match (inline, file) {
        (Some(_), Some(_)) => {
            Err("specify either inline coordinates OR file path, not both".to_string())
        }
        (Some(raw), None) => parse_polyline_inline(raw),
        (None, Some(path)) => load_polyline_from_file(path),
        (None, None) => Err("missing polyline coordinates or file".to_string()),
    }
}

pub(crate) fn parse_polyline_inline(raw: &str) -> Result<SectionPolyline, String> {
    let mut pts = Vec::new();
    for (idx, token) in raw.split(';').enumerate() {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.split(',').map(str::trim).collect();
        if parts.len() != 2 {
            return Err(format!(
                "invalid vertex #{idx} '{trimmed}': expected 'easting,northing'"
            ));
        }
        let e = parts[0]
            .parse::<f64>()
            .map_err(|_| format!("invalid easting '{}' at vertex #{idx}", parts[0]))?;
        let n = parts[1]
            .parse::<f64>()
            .map_err(|_| format!("invalid northing '{}' at vertex #{idx}", parts[1]))?;
        pts.push(Vec2::new(e, n));
    }
    SectionPolyline::new(pts).map_err(|e| format!("invalid section polyline: {e}"))
}

fn load_polyline_from_file(path: &Path) -> Result<SectionPolyline, String> {
    let (raw, _diag) = load_input(path, InputFormat::Auto, 0.05, &AsciiOverrideArgs::default())
        .map_err(|e| format!("failed to read polyline file '{}': {e}", path.display()))?;

    if let Some(poly) = raw.strings.polylines.first() {
        let pts: Vec<Vec2> = poly.vertices.iter().map(|v| v.xy()).collect();
        return SectionPolyline::new(pts)
            .map_err(|e| format!("invalid polyline in '{}': {e}", path.display()));
    }
    if raw.points.len() >= 2 {
        let pts: Vec<Vec2> = raw.points.points.iter().map(|v| v.xy()).collect();
        return SectionPolyline::new(pts)
            .map_err(|e| format!("invalid point-chain polyline in '{}': {e}", path.display()));
    }
    Err(format!(
        "no valid polyline (>= 2 vertices) found in '{}'",
        path.display()
    ))
}

pub(crate) fn load_project_tin_surfaces(
    project_dir: &Path,
    layer_filter: &[String],
) -> Result<Vec<LoadedTinSurface>, String> {
    let bundle = load_project(project_dir)
        .map_err(|e| format!("failed to load project '{}': {e}", project_dir.display()))?;

    let mut out = Vec::new();
    for meta in &bundle.project.layers {
        if !layer_filter.is_empty()
            && !layer_filter
                .iter()
                .any(|f| f.eq_ignore_ascii_case(&meta.id) || f.eq_ignore_ascii_case(&meta.name))
        {
            continue;
        }
        if let Some(HvxGeometry::TinMesh(mesh)) = bundle.geometries.get(&meta.id) {
            let bvh = FlatBvh::build(mesh);
            out.push(LoadedTinSurface {
                name: meta.name.clone(),
                mesh: mesh.clone(),
                bvh,
            });
        }
    }
    if out.is_empty() {
        return Err(format!(
            "no matching TIN surface layers found in project '{}'",
            project_dir.display()
        ));
    }
    Ok(out)
}

pub(crate) fn load_tin_surface(
    name: &str,
    path: &Path,
    from_3dface: bool,
    sanitize_cfg: &SanitizeConfig,
    max_edge_length: Option<f64>,
    edge_mode: EdgeModeArg,
    preserve_breaklines: bool,
) -> Result<LoadedTinSurface, String> {
    let (mesh, _diag) = load_surface_tin_with_diagnostics(
        path,
        &[],
        from_3dface,
        sanitize_cfg,
        max_edge_length,
        edge_mode.into(),
        preserve_breaklines,
    )?;
    let bvh = FlatBvh::build(&mesh);
    Ok(LoadedTinSurface {
        name: name.to_string(),
        mesh,
        bvh,
    })
}

fn parse_named_path(spec: &str) -> Result<(String, PathBuf), String> {
    if let Some((name, path_str)) = spec.split_once('=') {
        let n = name.trim();
        let p = path_str.trim();
        if n.is_empty() || p.is_empty() {
            return Err(format!(
                "invalid --surface '{spec}': expected 'NAME=PATH' or 'PATH'"
            ));
        }
        Ok((n.to_string(), PathBuf::from(p)))
    } else {
        let path = PathBuf::from(spec.trim());
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("SURFACE")
            .to_string();
        Ok((name, path))
    }
}

fn parse_seam_paths(spec: &str) -> Result<(String, PathBuf, PathBuf), String> {
    let (name_raw, paths_raw) = spec
        .split_once('=')
        .ok_or_else(|| format!("invalid --seam '{spec}': expected 'NAME=ROOF_PATH,FLOOR_PATH'"))?;
    let name = name_raw.trim();
    let (roof_raw, floor_raw) = paths_raw
        .split_once(',')
        .ok_or_else(|| format!("invalid --seam '{spec}': expected 'NAME=ROOF_PATH,FLOOR_PATH'"))?;
    let roof = roof_raw.trim();
    let floor = floor_raw.trim();
    if name.is_empty() || roof.is_empty() || floor.is_empty() {
        return Err(format!(
            "invalid --seam '{spec}': name, roof path, and floor path must be non-empty"
        ));
    }
    Ok((name.to_string(), PathBuf::from(roof), PathBuf::from(floor)))
}
