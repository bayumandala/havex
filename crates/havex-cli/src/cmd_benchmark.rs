use crate::cmd_volume::{load_selected_boundaries, load_surface_tin_with_diagnostics};
use clap::Args;
use havex_domain::{
    evaluate_metric, evaluate_optional_metric, BenchmarkCaseKind, BenchmarkCaseReport,
    BenchmarkCaseSpec, BenchmarkSuiteManifest, BenchmarkSuiteReport, CaseStatus,
    ExpectedBenchmarkMetrics, MetricComparison, SurfaceInputSpec,
};
use havex_geom::{
    compute_multi_seam_sr, compute_overdig_underdig, compute_tin_volume, BoundaryPolygon,
    MultiSeamGeomResult, OverdigGeomResult, SeamInput, SeamWarningSeverity, TinMesh,
    TinVolumeResult,
};
use havex_io::{
    load_benchmark_manifest, write_benchmark_report_csv, write_benchmark_report_markdown,
    DiagnosticReport, Severity as IoSeverity,
};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Args)]
pub struct VerifyBenchmarkArgs {
    /// Path to the golden benchmark suite manifest JSON file.
    #[arg(long)]
    pub manifest: PathBuf,
    /// Run only benchmark cases whose ID contains this substring (case-insensitive).
    #[arg(long)]
    pub filter: Option<String>,
    /// Execute each active case twice and verify bit-for-bit identical numeric outputs (`to_bits()`).
    #[arg(long)]
    pub check_determinism: bool,
    /// Fail the benchmark run if any case is skipped due to missing optional input files.
    #[arg(long)]
    pub strict: bool,
    /// Optional output path to export per-metric benchmark details as CSV.
    #[arg(long)]
    pub out_csv: Option<PathBuf>,
    /// Optional output path to export the Phase 1 Gate audit summary as Markdown.
    #[arg(long)]
    pub out_md: Option<PathBuf>,
    /// Print the `BenchmarkSuiteReport` as JSON to stdout.
    #[arg(long)]
    pub json: bool,
}

/// Execute `havex-cli verify-benchmark`.
///
/// Returns `Ok(true)` if the benchmark suite passed, `Ok(false)` if any case failed (or was skipped
/// under `--strict`), or `Err` for manifest/I/O errors.
pub fn run_verify_benchmark(args: &VerifyBenchmarkArgs) -> Result<bool, String> {
    let suite_start = Instant::now();
    let manifest: BenchmarkSuiteManifest =
        load_benchmark_manifest(&args.manifest).map_err(|e| e.to_string())?;

    let filter_lower = args.filter.as_deref().map(str::to_lowercase);
    let selected_cases: Vec<&BenchmarkCaseSpec> = manifest
        .cases
        .iter()
        .filter(|c| match &filter_lower {
            Some(f) => c.id.to_lowercase().contains(f),
            None => true,
        })
        .collect();

    if selected_cases.is_empty() {
        return Err(format!(
            "no benchmark cases matched filter '{}'",
            args.filter.as_deref().unwrap_or("")
        ));
    }

    let mut case_reports = Vec::with_capacity(selected_cases.len());
    for case in selected_cases {
        let rel_tol = case.rel_tol_pct.unwrap_or(manifest.default_rel_tol_pct);
        let abs_tol = case.abs_tol.unwrap_or(manifest.default_abs_tol);
        let report = execute_case(case, rel_tol, abs_tol, args.check_determinism);
        case_reports.push(report);
    }

    let total_duration_ms = suite_start.elapsed().as_secs_f64() * 1000.0;
    let suite_report = BenchmarkSuiteReport::from_cases(
        manifest.suite_name,
        manifest.reference_software,
        case_reports,
        total_duration_ms,
        args.strict,
    );

    if let Some(csv_path) = &args.out_csv {
        write_benchmark_report_csv(csv_path, &suite_report).map_err(|e| {
            format!(
                "failed to write benchmark CSV '{}': {e}",
                csv_path.display()
            )
        })?;
    }
    if let Some(md_path) = &args.out_md {
        write_benchmark_report_markdown(md_path, &suite_report).map_err(|e| {
            format!(
                "failed to write benchmark Markdown '{}': {e}",
                md_path.display()
            )
        })?;
    }

    if args.json {
        let json_str = serde_json::to_string_pretty(&suite_report)
            .map_err(|e| format!("failed to serialize benchmark JSON report: {e}"))?;
        println!("{json_str}");
    } else {
        print_suite_report_text(
            &suite_report,
            args.out_csv.as_deref(),
            args.out_md.as_deref(),
        );
    }

    Ok(suite_report.overall_passed)
}

fn execute_case(
    case: &BenchmarkCaseSpec,
    rel_tol_pct: f64,
    abs_tol: f64,
    check_determinism: bool,
) -> BenchmarkCaseReport {
    let start = Instant::now();

    let missing = collect_missing_inputs(case);
    if !missing.is_empty() {
        let status = if case.optional_if_missing {
            CaseStatus::SkippedMissingInput
        } else {
            CaseStatus::Fail
        };
        let prefix = if case.optional_if_missing {
            "missing optional input(s)"
        } else {
            "missing required input(s)"
        };
        return BenchmarkCaseReport {
            id: case.id.clone(),
            kind: case.kind,
            status,
            duration_ms: start.elapsed().as_secs_f64() * 1000.0,
            determinism_ok: None,
            warnings_count: 0,
            hard_warnings_count: 0,
            metrics: Vec::new(),
            notes: Some(format!("{prefix}: {}", missing.join(", "))),
        };
    }

    let first_run = run_case_once(case);
    let first = match first_run {
        Ok(out) => out,
        Err(err) => {
            return BenchmarkCaseReport {
                id: case.id.clone(),
                kind: case.kind,
                status: CaseStatus::Fail,
                duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                determinism_ok: None,
                warnings_count: 0,
                hard_warnings_count: 0,
                metrics: Vec::new(),
                notes: Some(err),
            };
        }
    };

    let mut determinism_ok: Option<bool> = None;
    let mut notes: Option<String> = None;

    if check_determinism {
        match run_case_once(case) {
            Ok(second) => {
                let identical = outputs_bit_identical(&first.output, &second.output);
                determinism_ok = Some(identical);
                if !identical {
                    notes = Some(
                        "determinism check failed: second run differed bit-for-bit".to_string(),
                    );
                }
            }
            Err(err) => {
                determinism_ok = Some(false);
                notes = Some(format!("determinism re-run failed: {err}"));
            }
        }
    }

    let metrics = compare_case_metrics(&first.output, &case.expected, rel_tol_pct, abs_tol);
    let metrics_passed = metrics.iter().all(|m| m.passed);
    let det_passed = determinism_ok.unwrap_or(true);
    let status = if metrics_passed && det_passed {
        CaseStatus::Pass
    } else {
        CaseStatus::Fail
    };

    BenchmarkCaseReport {
        id: case.id.clone(),
        kind: case.kind,
        status,
        duration_ms: start.elapsed().as_secs_f64() * 1000.0,
        determinism_ok,
        warnings_count: first.warnings_count,
        hard_warnings_count: first.hard_warnings_count,
        metrics,
        notes,
    }
}

enum CaseOutput {
    Volume(TinVolumeResult),
    MultiSeamSr(MultiSeamGeomResult),
    Overdig(OverdigGeomResult),
}

struct SingleRunResult {
    output: CaseOutput,
    warnings_count: usize,
    hard_warnings_count: usize,
}

fn collect_missing_inputs(case: &BenchmarkCaseSpec) -> Vec<String> {
    let mut paths: Vec<&str> = Vec::new();
    match case.kind {
        BenchmarkCaseKind::Volume => {
            if let Some(s) = &case.inputs.top {
                paths.push(&s.path);
            }
            if let Some(s) = &case.inputs.bottom {
                paths.push(&s.path);
            }
        }
        BenchmarkCaseKind::MultiSeamSr => {
            if let Some(s) = &case.inputs.topo {
                paths.push(&s.path);
            }
            if let Some(s) = &case.inputs.pit_base {
                paths.push(&s.path);
            }
            for seam in &case.inputs.seams {
                paths.push(&seam.roof_source);
                paths.push(&seam.floor_source);
            }
        }
        BenchmarkCaseKind::Overdig => {
            if let Some(s) = &case.inputs.actual {
                paths.push(&s.path);
            }
            if let Some(s) = &case.inputs.design {
                paths.push(&s.path);
            }
        }
    }
    if let Some(b) = &case.inputs.boundary {
        paths.push(&b.path);
    }

    paths
        .into_iter()
        .filter(|p| !Path::new(p).exists())
        .map(str::to_string)
        .collect()
}

fn count_io_warnings(report: &DiagnosticReport) -> (usize, usize) {
    let mut warnings = 0usize;
    let mut hard = 0usize;
    for issue in &report.issues {
        match issue.severity {
            IoSeverity::Info => {}
            IoSeverity::Warning => warnings += 1,
            IoSeverity::HardWarning => {
                warnings += 1;
                hard += 1;
            }
        }
    }
    (warnings, hard)
}

fn load_case_surface(
    spec: &SurfaceInputSpec,
    case: &BenchmarkCaseSpec,
) -> Result<(TinMesh, usize, usize), String> {
    let (tin, diag) = load_surface_tin_with_diagnostics(
        Path::new(&spec.path),
        &spec.layers,
        spec.from_3dface,
        &case.inputs.sanitize,
        case.inputs.max_edge_length,
        case.inputs.edge_length_mode,
        case.inputs.preserve_breaklines,
    )?;
    let (w, hw) = count_io_warnings(&diag);
    Ok((tin, w, hw))
}

fn load_case_boundaries(case: &BenchmarkCaseSpec) -> Result<Option<Vec<BoundaryPolygon>>, String> {
    let Some(b) = &case.inputs.boundary else {
        return Ok(None);
    };
    let (polys, _labels, _sel) = load_selected_boundaries(
        Path::new(&b.path),
        b.layer.as_deref(),
        &b.ids,
        &b.labels,
        b.close_tolerance,
        b.detect_holes,
        case.inputs.sanitize.bulge_chord_error,
    )?;
    Ok(Some(polys))
}

fn run_case_once(case: &BenchmarkCaseSpec) -> Result<SingleRunResult, String> {
    let boundaries = load_case_boundaries(case)?;
    let boundaries_ref = boundaries.as_deref();
    let mut warnings_count = 0usize;
    let mut hard_warnings_count = 0usize;

    match case.kind {
        BenchmarkCaseKind::Volume => {
            let top_spec = case
                .inputs
                .top
                .as_ref()
                .ok_or_else(|| "missing 'inputs.top'".to_string())?;
            let bot_spec = case
                .inputs
                .bottom
                .as_ref()
                .ok_or_else(|| "missing 'inputs.bottom'".to_string())?;
            let (top_tin, w1, hw1) =
                load_case_surface(top_spec, case).map_err(|e| format!("top surface error: {e}"))?;
            let (bot_tin, w2, hw2) = load_case_surface(bot_spec, case)
                .map_err(|e| format!("bottom surface error: {e}"))?;
            warnings_count += w1 + w2;
            hard_warnings_count += hw1 + hw2;

            let res = compute_tin_volume(&top_tin, &bot_tin, boundaries_ref)
                .map_err(|e| format!("volume calculation failed: {e}"))?;

            Ok(SingleRunResult {
                output: CaseOutput::Volume(res),
                warnings_count,
                hard_warnings_count,
            })
        }
        BenchmarkCaseKind::MultiSeamSr => {
            let topo_spec = case
                .inputs
                .topo
                .as_ref()
                .ok_or_else(|| "missing 'inputs.topo'".to_string())?;
            let base_spec = case
                .inputs
                .pit_base
                .as_ref()
                .ok_or_else(|| "missing 'inputs.pit_base'".to_string())?;
            let (topo_tin, w1, hw1) = load_case_surface(topo_spec, case)
                .map_err(|e| format!("topo surface error: {e}"))?;
            let (base_tin, w2, hw2) = load_case_surface(base_spec, case)
                .map_err(|e| format!("pit_base surface error: {e}"))?;
            warnings_count += w1 + w2;
            hard_warnings_count += hw1 + hw2;

            let mut loaded_seams: Vec<(TinMesh, TinMesh)> =
                Vec::with_capacity(case.inputs.seams.len());
            for seam in &case.inputs.seams {
                let roof_spec = SurfaceInputSpec {
                    path: seam.roof_source.clone(),
                    layers: seam.roof_layers.clone(),
                    from_3dface: seam.roof_from_3dface,
                };
                let floor_spec = SurfaceInputSpec {
                    path: seam.floor_source.clone(),
                    layers: seam.floor_layers.clone(),
                    from_3dface: seam.floor_from_3dface,
                };
                let (roof_tin, wr, hwr) = load_case_surface(&roof_spec, case)
                    .map_err(|e| format!("seam '{}' roof error: {e}", seam.name))?;
                let (floor_tin, wf, hwf) = load_case_surface(&floor_spec, case)
                    .map_err(|e| format!("seam '{}' floor error: {e}", seam.name))?;
                warnings_count += wr + wf;
                hard_warnings_count += hwr + hwf;
                loaded_seams.push((roof_tin, floor_tin));
            }

            let seam_inputs: Vec<SeamInput<'_>> = case
                .inputs
                .seams
                .iter()
                .zip(loaded_seams.iter())
                .map(|(spec, (roof, floor))| SeamInput {
                    name: &spec.name,
                    roof,
                    floor,
                    sg: spec.sg,
                    recovery: spec.recovery,
                    cot: spec.cot,
                })
                .collect();

            let res = compute_multi_seam_sr(&topo_tin, &base_tin, &seam_inputs, boundaries_ref)
                .map_err(|e| format!("Multi-Seam SR calculation failed: {e}"))?;

            for w in &res.warnings {
                warnings_count += 1;
                if w.severity == SeamWarningSeverity::HardWarning {
                    hard_warnings_count += 1;
                }
            }

            Ok(SingleRunResult {
                output: CaseOutput::MultiSeamSr(res),
                warnings_count,
                hard_warnings_count,
            })
        }
        BenchmarkCaseKind::Overdig => {
            let actual_spec = case
                .inputs
                .actual
                .as_ref()
                .ok_or_else(|| "missing 'inputs.actual'".to_string())?;
            let design_spec = case
                .inputs
                .design
                .as_ref()
                .ok_or_else(|| "missing 'inputs.design'".to_string())?;
            let (actual_tin, w1, hw1) = load_case_surface(actual_spec, case)
                .map_err(|e| format!("actual surface error: {e}"))?;
            let (design_tin, w2, hw2) = load_case_surface(design_spec, case)
                .map_err(|e| format!("design surface error: {e}"))?;
            warnings_count += w1 + w2;
            hard_warnings_count += hw1 + hw2;

            let res = compute_overdig_underdig(
                &actual_tin,
                &design_tin,
                case.inputs.tolerance_m,
                boundaries_ref,
            )
            .map_err(|e| format!("overdig calculation failed: {e}"))?;

            Ok(SingleRunResult {
                output: CaseOutput::Overdig(res),
                warnings_count,
                hard_warnings_count,
            })
        }
    }
}

fn opt_f64_bits_eq(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x.to_bits() == y.to_bits(),
        (None, None) => true,
        _ => false,
    }
}

fn outputs_bit_identical(a: &CaseOutput, b: &CaseOutput) -> bool {
    match (a, b) {
        (CaseOutput::Volume(x), CaseOutput::Volume(y)) => {
            x.cut_volume_bcm.to_bits() == y.cut_volume_bcm.to_bits()
                && x.fill_volume_bcm.to_bits() == y.fill_volume_bcm.to_bits()
                && x.net_volume_bcm.to_bits() == y.net_volume_bcm.to_bits()
                && x.cut_area_m2.to_bits() == y.cut_area_m2.to_bits()
                && x.fill_area_m2.to_bits() == y.fill_area_m2.to_bits()
                && x.coplanar_area_m2.to_bits() == y.coplanar_area_m2.to_bits()
                && x.covered_area_m2.to_bits() == y.covered_area_m2.to_bits()
                && opt_f64_bits_eq(x.boundary_area_m2, y.boundary_area_m2)
                && x.uncovered_area_m2.to_bits() == y.uncovered_area_m2.to_bits()
        }
        (CaseOutput::MultiSeamSr(x), CaseOutput::MultiSeamSr(y)) => {
            x.total_excavation_bcm.to_bits() == y.total_excavation_bcm.to_bits()
                && x.total_coal_bcm.to_bits() == y.total_coal_bcm.to_bits()
                && x.total_coal_ton.to_bits() == y.total_coal_ton.to_bits()
                && x.waste_bcm.to_bits() == y.waste_bcm.to_bits()
                && opt_f64_bits_eq(x.stripping_ratio, y.stripping_ratio)
                && x.global_covered_area_m2.to_bits() == y.global_covered_area_m2.to_bits()
                && x.cut_footprint_area_m2.to_bits() == y.cut_footprint_area_m2.to_bits()
                && opt_f64_bits_eq(x.boundary_area_m2, y.boundary_area_m2)
                && x.global_uncovered_area_m2.to_bits() == y.global_uncovered_area_m2.to_bits()
                && x.seams.len() == y.seams.len()
                && x.seams.iter().zip(y.seams.iter()).all(|(sx, sy)| {
                    sx.coal_volume_bcm.to_bits() == sy.coal_volume_bcm.to_bits()
                        && sx.coal_tonnage_mt.to_bits() == sy.coal_tonnage_mt.to_bits()
                        && sx.coal_area_m2.to_bits() == sy.coal_area_m2.to_bits()
                        && sx.below_cot_volume_bcm.to_bits() == sy.below_cot_volume_bcm.to_bits()
                        && sx.below_cot_area_m2.to_bits() == sy.below_cot_area_m2.to_bits()
                        && sx.seam_covered_area_m2.to_bits() == sy.seam_covered_area_m2.to_bits()
                        && sx.seam_uncovered_area_m2.to_bits()
                            == sy.seam_uncovered_area_m2.to_bits()
                        && sx.inverted_area_m2.to_bits() == sy.inverted_area_m2.to_bits()
                        && sx.overlap_clamped_area_m2.to_bits()
                            == sy.overlap_clamped_area_m2.to_bits()
                })
        }
        (CaseOutput::Overdig(x), CaseOutput::Overdig(y)) => {
            x.tolerance_m.to_bits() == y.tolerance_m.to_bits()
                && x.overdig_area_m2.to_bits() == y.overdig_area_m2.to_bits()
                && x.overdig_volume_bcm.to_bits() == y.overdig_volume_bcm.to_bits()
                && x.overdig_excess_beyond_tol_bcm.to_bits()
                    == y.overdig_excess_beyond_tol_bcm.to_bits()
                && x.on_grade_area_m2.to_bits() == y.on_grade_area_m2.to_bits()
                && x.on_grade_net_volume_bcm.to_bits() == y.on_grade_net_volume_bcm.to_bits()
                && x.underdig_area_m2.to_bits() == y.underdig_area_m2.to_bits()
                && x.underdig_volume_bcm.to_bits() == y.underdig_volume_bcm.to_bits()
                && x.underdig_excess_beyond_tol_bcm.to_bits()
                    == y.underdig_excess_beyond_tol_bcm.to_bits()
                && x.covered_area_m2.to_bits() == y.covered_area_m2.to_bits()
                && opt_f64_bits_eq(x.boundary_area_m2, y.boundary_area_m2)
                && x.uncovered_area_m2.to_bits() == y.uncovered_area_m2.to_bits()
                && opt_f64_bits_eq(x.min_dz_m, y.min_dz_m)
                && opt_f64_bits_eq(x.max_dz_m, y.max_dz_m)
                && opt_f64_bits_eq(x.mean_dz_m, y.mean_dz_m)
        }
        _ => false,
    }
}

fn push_if_expected(
    out: &mut Vec<MetricComparison>,
    name: &str,
    actual: f64,
    expected: Option<f64>,
    rel_tol_pct: f64,
    abs_tol: f64,
) {
    if let Some(exp) = expected {
        out.push(evaluate_metric(name, actual, exp, rel_tol_pct, abs_tol));
    }
}

fn push_opt_if_expected(
    out: &mut Vec<MetricComparison>,
    name: &str,
    actual: Option<f64>,
    expected: Option<f64>,
    rel_tol_pct: f64,
    abs_tol: f64,
) {
    if let Some(exp) = expected {
        out.push(evaluate_optional_metric(
            name,
            actual,
            Some(exp),
            rel_tol_pct,
            abs_tol,
        ));
    }
}

fn compare_case_metrics(
    output: &CaseOutput,
    exp: &ExpectedBenchmarkMetrics,
    rel_tol_pct: f64,
    abs_tol: f64,
) -> Vec<MetricComparison> {
    let mut metrics = Vec::new();
    match output {
        CaseOutput::Volume(r) => {
            push_if_expected(
                &mut metrics,
                "cut_volume_bcm",
                r.cut_volume_bcm,
                exp.cut_volume_bcm,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "fill_volume_bcm",
                r.fill_volume_bcm,
                exp.fill_volume_bcm,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "net_volume_bcm",
                r.net_volume_bcm,
                exp.net_volume_bcm,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "cut_area_m2",
                r.cut_area_m2,
                exp.cut_area_m2,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "fill_area_m2",
                r.fill_area_m2,
                exp.fill_area_m2,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "coplanar_area_m2",
                r.coplanar_area_m2,
                exp.coplanar_area_m2,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "covered_area_m2",
                r.covered_area_m2,
                exp.covered_area_m2,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "uncovered_area_m2",
                r.uncovered_area_m2,
                exp.uncovered_area_m2,
                rel_tol_pct,
                abs_tol,
            );
        }
        CaseOutput::MultiSeamSr(r) => {
            push_if_expected(
                &mut metrics,
                "total_excavation_bcm",
                r.total_excavation_bcm,
                exp.total_excavation_bcm,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "total_coal_bcm",
                r.total_coal_bcm,
                exp.total_coal_bcm,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "total_coal_ton",
                r.total_coal_ton,
                exp.total_coal_ton,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "waste_bcm",
                r.waste_bcm,
                exp.waste_bcm,
                rel_tol_pct,
                abs_tol,
            );
            if let Some(exp_sr) = exp.stripping_ratio {
                metrics.push(evaluate_optional_metric(
                    "stripping_ratio",
                    r.stripping_ratio,
                    exp_sr.as_option(),
                    rel_tol_pct,
                    abs_tol,
                ));
            }
            push_if_expected(
                &mut metrics,
                "global_covered_area_m2",
                r.global_covered_area_m2,
                exp.global_covered_area_m2,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "global_uncovered_area_m2",
                r.global_uncovered_area_m2,
                exp.global_uncovered_area_m2,
                rel_tol_pct,
                abs_tol,
            );
        }
        CaseOutput::Overdig(r) => {
            push_if_expected(
                &mut metrics,
                "overdig_area_m2",
                r.overdig_area_m2,
                exp.overdig_area_m2,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "overdig_volume_bcm",
                r.overdig_volume_bcm,
                exp.overdig_volume_bcm,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "overdig_excess_beyond_tol_bcm",
                r.overdig_excess_beyond_tol_bcm,
                exp.overdig_excess_beyond_tol_bcm,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "on_grade_area_m2",
                r.on_grade_area_m2,
                exp.on_grade_area_m2,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "on_grade_net_volume_bcm",
                r.on_grade_net_volume_bcm,
                exp.on_grade_net_volume_bcm,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "underdig_area_m2",
                r.underdig_area_m2,
                exp.underdig_area_m2,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "underdig_volume_bcm",
                r.underdig_volume_bcm,
                exp.underdig_volume_bcm,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "underdig_excess_beyond_tol_bcm",
                r.underdig_excess_beyond_tol_bcm,
                exp.underdig_excess_beyond_tol_bcm,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "covered_area_m2",
                r.covered_area_m2,
                exp.covered_area_m2,
                rel_tol_pct,
                abs_tol,
            );
            push_if_expected(
                &mut metrics,
                "uncovered_area_m2",
                r.uncovered_area_m2,
                exp.uncovered_area_m2,
                rel_tol_pct,
                abs_tol,
            );
            push_opt_if_expected(
                &mut metrics,
                "min_dz_m",
                r.min_dz_m,
                exp.min_dz_m,
                rel_tol_pct,
                abs_tol,
            );
            push_opt_if_expected(
                &mut metrics,
                "max_dz_m",
                r.max_dz_m,
                exp.max_dz_m,
                rel_tol_pct,
                abs_tol,
            );
            push_opt_if_expected(
                &mut metrics,
                "mean_dz_m",
                r.mean_dz_m,
                exp.mean_dz_m,
                rel_tol_pct,
                abs_tol,
            );
        }
    }
    metrics
}

fn print_suite_report_text(
    report: &BenchmarkSuiteReport,
    out_csv: Option<&Path>,
    out_md: Option<&Path>,
) {
    let gate = if report.overall_passed {
        "PASS"
    } else {
        "FAIL"
    };
    println!("Golden Benchmark Suite: {}", report.suite_name);
    println!("  Reference Software: {}", report.reference_software);
    println!("  Overall Gate:       {gate}");
    println!(
        "  Cases:              {} passed, {} failed, {} skipped ({} total)",
        report.passed_cases, report.failed_cases, report.skipped_cases, report.total_cases
    );
    println!("  Total Duration:     {:.2} ms", report.total_duration_ms);

    for case in &report.cases {
        let det = match case.determinism_ok {
            Some(true) => "det=PASS",
            Some(false) => "det=FAIL",
            None => "det=-",
        };
        println!(
            "  [{:<7}] {:<24} ({:<13}) {:.2} ms  warn={} (hard={})  {}",
            case.status.as_str(),
            case.id,
            case.kind.as_str(),
            case.duration_ms,
            case.warnings_count,
            case.hard_warnings_count,
            det
        );
        if let Some(note) = &case.notes {
            println!("      note: {note}");
        }
        for m in &case.metrics {
            let status = if m.passed { "PASS" } else { "FAIL" };
            let actual_str = m
                .actual
                .map_or_else(|| "N/A".to_string(), |v| format!("{v:.6}"));
            let exp_str = m
                .expected
                .map_or_else(|| "N/A".to_string(), |v| format!("{v:.6}"));
            let rel_str = m
                .rel_diff_pct
                .map_or_else(|| "-".to_string(), |v| format!("{v:.6}%"));
            println!(
                "      [{status}] {:<30} actual={:<14} expected={:<14} rel_diff={}",
                m.metric_name, actual_str, exp_str, rel_str
            );
        }
    }

    if let Some(p) = out_csv {
        println!("  Exported CSV:       {}", p.display());
    }
    if let Some(p) = out_md {
        println!("  Exported Markdown:  {}", p.display());
    }
}
