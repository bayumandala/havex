use crate::error::IoError;
use havex_domain::{
    format_sr, ExportConventions, MultiSeamSrBlockReport, MultiSeamSrReport, OverdigReport,
    OverdigRowReport, SeamReport, UnitSettings, VolumeReport, VolumeRowReport,
};
use havex_geom::{BatchSectionItem, SeamSectionProfile, SurfaceSectionProfile};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

const VOLUME_CSV_HEADER: &str = "label,cut_volume_bcm,fill_volume_bcm,net_volume_bcm,cut_area_m2,fill_area_m2,coplanar_area_m2,covered_area_m2,boundary_area_m2,uncovered_area_m2";
const VOLUME_ELEV_CSV_HEADER: &str = "label,bench_label,min_z,max_z,cut_volume_bcm,fill_volume_bcm,net_volume_bcm,cut_area_m2,fill_area_m2,coplanar_area_m2,covered_area_m2,boundary_area_m2,uncovered_area_m2";
const SR_SUMMARY_CSV_HEADER: &str = "label,total_excavation_bcm,total_coal_bcm,total_coal_ton,waste_bcm,stripping_ratio,global_covered_area_m2,cut_footprint_area_m2,boundary_area_m2,global_uncovered_area_m2";
const SR_SUMMARY_ELEV_CSV_HEADER: &str = "label,bench_label,min_z,max_z,total_excavation_bcm,total_coal_bcm,total_coal_ton,waste_bcm,stripping_ratio,global_covered_area_m2,cut_footprint_area_m2,boundary_area_m2,global_uncovered_area_m2";
const SR_SEAM_CSV_HEADER: &str = "label,seam_name,sg,recovery,cot_m,coal_volume_bcm,coal_tonnage_mt,below_cot_bcm,seam_covered_area_m2,seam_uncovered_area_m2,inverted_area_m2,overlap_clamped_area_m2";
const SR_SEAM_ELEV_CSV_HEADER: &str = "label,bench_label,min_z,max_z,seam_name,sg,recovery,cot_m,coal_volume_bcm,coal_tonnage_mt,below_cot_bcm,seam_covered_area_m2,seam_uncovered_area_m2,inverted_area_m2,overlap_clamped_area_m2";
const OVERDIG_CSV_HEADER: &str = "label,tolerance_m,overdig_area_m2,overdig_volume_bcm,overdig_excess_beyond_tol_bcm,on_grade_area_m2,on_grade_net_volume_bcm,underdig_area_m2,underdig_volume_bcm,underdig_excess_beyond_tol_bcm,covered_area_m2,boundary_area_m2,uncovered_area_m2,min_dz_m,max_dz_m,mean_dz_m";
const SECTION_CSV_HEADER: &str =
    "section_id,station_m,layer,segment_index,chainage_m,easting,northing,z,seam_thickness_m";

/// Write a [`VolumeReport`] (single-row or multi-row `--per-boundary` + `TOTAL`) to a CSV file.
pub fn write_volume_report_csv(
    path: impl AsRef<Path>,
    report: &VolumeReport,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    write_volume_report_csv_writer(file, report)
}

/// Write a [`VolumeReport`] as CSV into any `Write` sink using buffered I/O.
pub fn write_volume_report_csv_writer<W: Write>(
    writer: W,
    report: &VolumeReport,
) -> Result<(), IoError> {
    let mut out = BufWriter::new(writer);
    let has_elevation =
        report.rows.iter().any(|r| r.bench_label.is_some()) || report.total.bench_label.is_some();
    if has_elevation {
        writeln!(out, "{VOLUME_ELEV_CSV_HEADER}")?;
    } else {
        writeln!(out, "{VOLUME_CSV_HEADER}")?;
    }

    if report.rows.is_empty() {
        write_volume_row(&mut out, &report.total, has_elevation)?;
    } else if report.rows.len() == 1 {
        write_volume_row(&mut out, &report.rows[0], has_elevation)?;
    } else {
        for row in &report.rows {
            write_volume_row(&mut out, row, has_elevation)?;
        }
        write_volume_row(&mut out, &report.total, has_elevation)?;
    }

    out.flush()?;
    Ok(())
}

fn write_volume_row<W: Write>(
    out: &mut W,
    row: &VolumeRowReport,
    has_elevation: bool,
) -> Result<(), IoError> {
    let escaped_label = escape_csv_field(&row.label);
    let boundary_area = match row.boundary_area_m2 {
        Some(v) => format!("{v:.6}"),
        None => String::new(),
    };
    if has_elevation {
        let bench = row
            .bench_label
            .as_deref()
            .map(escape_csv_field)
            .unwrap_or_default();
        writeln!(
            out,
            "{},{},{},{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{},{:.6}",
            escaped_label,
            bench,
            format_opt_f64(row.min_z),
            format_opt_f64(row.max_z),
            row.cut_volume_bcm,
            row.fill_volume_bcm,
            row.net_volume_bcm,
            row.cut_area_m2,
            row.fill_area_m2,
            row.coplanar_area_m2,
            row.covered_area_m2,
            boundary_area,
            row.uncovered_area_m2
        )?;
    } else {
        writeln!(
            out,
            "{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{},{:.6}",
            escaped_label,
            row.cut_volume_bcm,
            row.fill_volume_bcm,
            row.net_volume_bcm,
            row.cut_area_m2,
            row.fill_area_m2,
            row.coplanar_area_m2,
            row.covered_area_m2,
            boundary_area,
            row.uncovered_area_m2
        )?;
    }
    Ok(())
}

fn format_opt_f64(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{v:.6}"),
        _ => String::new(),
    }
}

/// Write a [`MultiSeamSrReport`] (global summary + per-seam breakdown) to a CSV file.
pub fn write_multi_seam_sr_csv(
    path: impl AsRef<Path>,
    report: &MultiSeamSrReport,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    write_multi_seam_sr_csv_writer(file, report)
}

/// Write a [`MultiSeamSrReport`] as deterministic CSV into any `Write` sink using buffered I/O.
pub fn write_multi_seam_sr_csv_writer<W: Write>(
    writer: W,
    report: &MultiSeamSrReport,
) -> Result<(), IoError> {
    let mut out = BufWriter::new(writer);
    let has_elevation =
        report.rows.iter().any(|r| r.bench_label.is_some()) || report.total.bench_label.is_some();

    if has_elevation {
        writeln!(out, "{SR_SUMMARY_ELEV_CSV_HEADER}")?;
    } else {
        writeln!(out, "{SR_SUMMARY_CSV_HEADER}")?;
    }
    let active_blocks: Vec<&MultiSeamSrBlockReport> = if report.rows.is_empty() {
        vec![&report.total]
    } else if report.rows.len() == 1 {
        vec![&report.rows[0]]
    } else {
        let mut blocks: Vec<&MultiSeamSrBlockReport> = report.rows.iter().collect();
        blocks.push(&report.total);
        blocks
    };

    for block in &active_blocks {
        write_sr_summary_row(&mut out, block, has_elevation)?;
    }

    writeln!(out)?;
    if has_elevation {
        writeln!(out, "{SR_SEAM_ELEV_CSV_HEADER}")?;
    } else {
        writeln!(out, "{SR_SEAM_CSV_HEADER}")?;
    }
    for block in &active_blocks {
        for seam in &block.seams {
            write_sr_seam_row(&mut out, block, seam, has_elevation)?;
        }
    }

    out.flush()?;
    Ok(())
}

fn write_sr_summary_row<W: Write>(
    out: &mut W,
    block: &MultiSeamSrBlockReport,
    has_elevation: bool,
) -> Result<(), IoError> {
    if has_elevation {
        let bench = block
            .bench_label
            .as_deref()
            .map(escape_csv_field)
            .unwrap_or_default();
        writeln!(
            out,
            "{},{},{},{},{:.6},{:.6},{:.6},{:.6},{},{:.6},{:.6},{},{:.6}",
            escape_csv_field(&block.label),
            bench,
            format_opt_f64(block.min_z),
            format_opt_f64(block.max_z),
            block.total_excavation_bcm,
            block.total_coal_bcm,
            block.total_coal_ton,
            block.waste_bcm,
            format_sr(block.stripping_ratio),
            block.global_covered_area_m2,
            block.cut_footprint_area_m2,
            format_opt_f64(block.boundary_area_m2),
            block.global_uncovered_area_m2
        )?;
    } else {
        writeln!(
            out,
            "{},{:.6},{:.6},{:.6},{:.6},{},{:.6},{:.6},{},{:.6}",
            escape_csv_field(&block.label),
            block.total_excavation_bcm,
            block.total_coal_bcm,
            block.total_coal_ton,
            block.waste_bcm,
            format_sr(block.stripping_ratio),
            block.global_covered_area_m2,
            block.cut_footprint_area_m2,
            format_opt_f64(block.boundary_area_m2),
            block.global_uncovered_area_m2
        )?;
    }
    Ok(())
}

fn write_sr_seam_row<W: Write>(
    out: &mut W,
    block: &MultiSeamSrBlockReport,
    seam: &SeamReport,
    has_elevation: bool,
) -> Result<(), IoError> {
    if has_elevation {
        let bench = block
            .bench_label
            .as_deref()
            .map(escape_csv_field)
            .unwrap_or_default();
        writeln!(
            out,
            "{},{},{},{},{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}",
            escape_csv_field(&block.label),
            bench,
            format_opt_f64(block.min_z),
            format_opt_f64(block.max_z),
            escape_csv_field(&seam.seam_name),
            seam.sg,
            seam.recovery,
            seam.cot_m,
            seam.coal_volume_bcm,
            seam.coal_tonnage_mt,
            seam.below_cot_bcm,
            seam.seam_covered_area_m2,
            seam.seam_uncovered_area_m2,
            seam.inverted_area_m2,
            seam.overlap_clamped_area_m2
        )?;
    } else {
        writeln!(
            out,
            "{},{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}",
            escape_csv_field(&block.label),
            escape_csv_field(&seam.seam_name),
            seam.sg,
            seam.recovery,
            seam.cot_m,
            seam.coal_volume_bcm,
            seam.coal_tonnage_mt,
            seam.below_cot_bcm,
            seam.seam_covered_area_m2,
            seam.seam_uncovered_area_m2,
            seam.inverted_area_m2,
            seam.overlap_clamped_area_m2
        )?;
    }
    Ok(())
}

/// Write an [`OverdigReport`] (single-row or `--per-boundary` + `TOTAL`) to a CSV file.
pub fn write_overdig_report_csv(
    path: impl AsRef<Path>,
    report: &OverdigReport,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    write_overdig_report_csv_writer(file, report)
}

/// Write an [`OverdigReport`] as deterministic CSV into any `Write` sink using buffered I/O.
pub fn write_overdig_report_csv_writer<W: Write>(
    writer: W,
    report: &OverdigReport,
) -> Result<(), IoError> {
    let mut out = BufWriter::new(writer);
    writeln!(out, "{OVERDIG_CSV_HEADER}")?;

    if report.rows.is_empty() {
        write_overdig_row(&mut out, &report.total)?;
    } else if report.rows.len() == 1 {
        write_overdig_row(&mut out, &report.rows[0])?;
    } else {
        for row in &report.rows {
            write_overdig_row(&mut out, row)?;
        }
        write_overdig_row(&mut out, &report.total)?;
    }

    out.flush()?;
    Ok(())
}

fn write_overdig_row<W: Write>(out: &mut W, row: &OverdigRowReport) -> Result<(), IoError> {
    writeln!(
        out,
        "{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{},{:.6},{},{},{}",
        escape_csv_field(&row.label),
        row.tolerance_m,
        row.overdig_area_m2,
        row.overdig_volume_bcm,
        row.overdig_excess_beyond_tol_bcm,
        row.on_grade_area_m2,
        row.on_grade_net_volume_bcm,
        row.underdig_area_m2,
        row.underdig_volume_bcm,
        row.underdig_excess_beyond_tol_bcm,
        row.covered_area_m2,
        format_opt_f64(row.boundary_area_m2),
        row.uncovered_area_m2,
        format_opt_f64(row.min_dz_m),
        format_opt_f64(row.max_dz_m),
        format_opt_f64(row.mean_dz_m)
    )?;
    Ok(())
}

fn escape_csv_field(field: &str) -> String {
    escape_csv_field_with_delim(field, ',')
}

fn escape_csv_field_with_delim(field: &str, delim: char) -> String {
    if field.contains([delim, '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

fn format_opt_f64_prec(value: Option<f64>, prec: usize) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{v:.prec$}"),
        _ => String::new(),
    }
}

/// Write a [`VolumeReport`] to CSV using project [`UnitSettings`] and [`ExportConventions`].
pub fn write_volume_report_csv_with_options(
    path: impl AsRef<Path>,
    report: &VolumeReport,
    units: &UnitSettings,
    export: &ExportConventions,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    write_volume_report_csv_writer_with_options(file, report, units, export)
}

/// Write a [`VolumeReport`] to any `Write` sink using [`UnitSettings`] and [`ExportConventions`].
pub fn write_volume_report_csv_writer_with_options<W: Write>(
    writer: W,
    report: &VolumeReport,
    units: &UnitSettings,
    export: &ExportConventions,
) -> Result<(), IoError> {
    let mut out = BufWriter::new(writer);
    let d = export.csv_delimiter.as_char();
    let p = export.sanitized().csv_decimals as usize;
    let vu = units.volume.csv_suffix();
    let au = units.area.csv_suffix();
    let has_elevation =
        report.rows.iter().any(|r| r.bench_label.is_some()) || report.total.bench_label.is_some();

    if has_elevation {
        writeln!(
            out,
            "label{d}bench_label{d}min_z{d}max_z{d}cut_volume_{vu}{d}fill_volume_{vu}{d}net_volume_{vu}{d}cut_area_{au}{d}fill_area_{au}{d}coplanar_area_{au}{d}covered_area_{au}{d}boundary_area_{au}{d}uncovered_area_{au}"
        )?;
    } else {
        writeln!(
            out,
            "label{d}cut_volume_{vu}{d}fill_volume_{vu}{d}net_volume_{vu}{d}cut_area_{au}{d}fill_area_{au}{d}coplanar_area_{au}{d}covered_area_{au}{d}boundary_area_{au}{d}uncovered_area_{au}"
        )?;
    }

    let write_row = |out: &mut BufWriter<W>, row: &VolumeRowReport| -> Result<(), IoError> {
        let label = escape_csv_field_with_delim(&row.label, d);
        let boundary_area =
            format_opt_f64_prec(row.boundary_area_m2.map(|v| units.area_from_m2(v)), p);
        if has_elevation {
            let bench = row
                .bench_label
                .as_deref()
                .map(|s| escape_csv_field_with_delim(s, d))
                .unwrap_or_default();
            let min_z = format_opt_f64_prec(row.min_z.map(|v| units.length_from_m(v)), p);
            let max_z = format_opt_f64_prec(row.max_z.map(|v| units.length_from_m(v)), p);
            writeln!(
                out,
                "{label}{d}{bench}{d}{min_z}{d}{max_z}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{boundary_area}{d}{:.p$}",
                units.volume_from_bcm(row.cut_volume_bcm),
                units.volume_from_bcm(row.fill_volume_bcm),
                units.volume_from_bcm(row.net_volume_bcm),
                units.area_from_m2(row.cut_area_m2),
                units.area_from_m2(row.fill_area_m2),
                units.area_from_m2(row.coplanar_area_m2),
                units.area_from_m2(row.covered_area_m2),
                units.area_from_m2(row.uncovered_area_m2),
            )?;
        } else {
            writeln!(
                out,
                "{label}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{boundary_area}{d}{:.p$}",
                units.volume_from_bcm(row.cut_volume_bcm),
                units.volume_from_bcm(row.fill_volume_bcm),
                units.volume_from_bcm(row.net_volume_bcm),
                units.area_from_m2(row.cut_area_m2),
                units.area_from_m2(row.fill_area_m2),
                units.area_from_m2(row.coplanar_area_m2),
                units.area_from_m2(row.covered_area_m2),
                units.area_from_m2(row.uncovered_area_m2),
            )?;
        }
        Ok(())
    };

    if report.rows.is_empty() {
        write_row(&mut out, &report.total)?;
    } else if report.rows.len() == 1 {
        write_row(&mut out, &report.rows[0])?;
    } else {
        for row in &report.rows {
            write_row(&mut out, row)?;
        }
        write_row(&mut out, &report.total)?;
    }

    out.flush()?;
    Ok(())
}

/// Write a [`MultiSeamSrReport`] to CSV using project [`UnitSettings`] and [`ExportConventions`].
pub fn write_multi_seam_sr_csv_with_options(
    path: impl AsRef<Path>,
    report: &MultiSeamSrReport,
    units: &UnitSettings,
    export: &ExportConventions,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    write_multi_seam_sr_csv_writer_with_options(file, report, units, export)
}

/// Write a [`MultiSeamSrReport`] to any `Write` sink using [`UnitSettings`] and [`ExportConventions`].
pub fn write_multi_seam_sr_csv_writer_with_options<W: Write>(
    writer: W,
    report: &MultiSeamSrReport,
    units: &UnitSettings,
    export: &ExportConventions,
) -> Result<(), IoError> {
    let mut out = BufWriter::new(writer);
    let d = export.csv_delimiter.as_char();
    let p = export.sanitized().csv_decimals as usize;
    let vu = units.volume.csv_suffix();
    let mu = units.mass.csv_suffix();
    let au = units.area.csv_suffix();
    let lu = units.length.symbol();
    let has_elevation =
        report.rows.iter().any(|r| r.bench_label.is_some()) || report.total.bench_label.is_some();

    if has_elevation {
        writeln!(
            out,
            "label{d}bench_label{d}min_z{d}max_z{d}total_excavation_{vu}{d}total_coal_{vu}{d}total_coal_{mu}{d}waste_{vu}{d}stripping_ratio_{vu}_per_{mu}{d}global_covered_area_{au}{d}cut_footprint_area_{au}{d}boundary_area_{au}{d}global_uncovered_area_{au}"
        )?;
    } else {
        writeln!(
            out,
            "label{d}total_excavation_{vu}{d}total_coal_{vu}{d}total_coal_{mu}{d}waste_{vu}{d}stripping_ratio_{vu}_per_{mu}{d}global_covered_area_{au}{d}cut_footprint_area_{au}{d}boundary_area_{au}{d}global_uncovered_area_{au}"
        )?;
    }

    let active_blocks: Vec<&MultiSeamSrBlockReport> = if report.rows.is_empty() {
        vec![&report.total]
    } else if report.rows.len() == 1 {
        vec![&report.rows[0]]
    } else {
        let mut blocks: Vec<&MultiSeamSrBlockReport> = report.rows.iter().collect();
        blocks.push(&report.total);
        blocks
    };

    for block in &active_blocks {
        let sr_str = match block.stripping_ratio {
            Some(v) if v.is_finite() => format!("{:.p$}", units.sr_from_bcm_per_mt(v)),
            _ => "N/A".to_string(),
        };
        if has_elevation {
            let bench = block
                .bench_label
                .as_deref()
                .map(|s| escape_csv_field_with_delim(s, d))
                .unwrap_or_default();
            let min_z = format_opt_f64_prec(block.min_z.map(|v| units.length_from_m(v)), p);
            let max_z = format_opt_f64_prec(block.max_z.map(|v| units.length_from_m(v)), p);
            writeln!(
                out,
                "{}{d}{bench}{d}{min_z}{d}{max_z}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{sr_str}{d}{:.p$}{d}{:.p$}{d}{}{d}{:.p$}",
                escape_csv_field_with_delim(&block.label, d),
                units.volume_from_bcm(block.total_excavation_bcm),
                units.volume_from_bcm(block.total_coal_bcm),
                units.mass_from_mt(block.total_coal_ton),
                units.volume_from_bcm(block.waste_bcm),
                units.area_from_m2(block.global_covered_area_m2),
                units.area_from_m2(block.cut_footprint_area_m2),
                format_opt_f64_prec(block.boundary_area_m2.map(|v| units.area_from_m2(v)), p),
                units.area_from_m2(block.global_uncovered_area_m2),
            )?;
        } else {
            writeln!(
                out,
                "{}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{sr_str}{d}{:.p$}{d}{:.p$}{d}{}{d}{:.p$}",
                escape_csv_field_with_delim(&block.label, d),
                units.volume_from_bcm(block.total_excavation_bcm),
                units.volume_from_bcm(block.total_coal_bcm),
                units.mass_from_mt(block.total_coal_ton),
                units.volume_from_bcm(block.waste_bcm),
                units.area_from_m2(block.global_covered_area_m2),
                units.area_from_m2(block.cut_footprint_area_m2),
                format_opt_f64_prec(block.boundary_area_m2.map(|v| units.area_from_m2(v)), p),
                units.area_from_m2(block.global_uncovered_area_m2),
            )?;
        }
    }

    writeln!(out)?;
    if has_elevation {
        writeln!(
            out,
            "label{d}bench_label{d}min_z{d}max_z{d}seam_name{d}sg{d}recovery{d}cot_{lu}{d}coal_volume_{vu}{d}coal_tonnage_{mu}{d}below_cot_{vu}{d}seam_covered_area_{au}{d}seam_uncovered_area_{au}{d}inverted_area_{au}{d}overlap_clamped_area_{au}"
        )?;
    } else {
        writeln!(
            out,
            "label{d}seam_name{d}sg{d}recovery{d}cot_{lu}{d}coal_volume_{vu}{d}coal_tonnage_{mu}{d}below_cot_{vu}{d}seam_covered_area_{au}{d}seam_uncovered_area_{au}{d}inverted_area_{au}{d}overlap_clamped_area_{au}"
        )?;
    }
    for block in &active_blocks {
        let bench = if has_elevation {
            block
                .bench_label
                .as_deref()
                .map(|s| escape_csv_field_with_delim(s, d))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let min_z = if has_elevation {
            format_opt_f64_prec(block.min_z.map(|v| units.length_from_m(v)), p)
        } else {
            String::new()
        };
        let max_z = if has_elevation {
            format_opt_f64_prec(block.max_z.map(|v| units.length_from_m(v)), p)
        } else {
            String::new()
        };
        for seam in &block.seams {
            if has_elevation {
                writeln!(
                    out,
                    "{}{d}{bench}{d}{min_z}{d}{max_z}{d}{}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}",
                    escape_csv_field_with_delim(&block.label, d),
                    escape_csv_field_with_delim(&seam.seam_name, d),
                    seam.sg,
                    seam.recovery,
                    units.length_from_m(seam.cot_m),
                    units.volume_from_bcm(seam.coal_volume_bcm),
                    units.mass_from_mt(seam.coal_tonnage_mt),
                    units.volume_from_bcm(seam.below_cot_bcm),
                    units.area_from_m2(seam.seam_covered_area_m2),
                    units.area_from_m2(seam.seam_uncovered_area_m2),
                    units.area_from_m2(seam.inverted_area_m2),
                    units.area_from_m2(seam.overlap_clamped_area_m2),
                )?;
            } else {
                writeln!(
                    out,
                    "{}{d}{}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}",
                    escape_csv_field_with_delim(&block.label, d),
                    escape_csv_field_with_delim(&seam.seam_name, d),
                    seam.sg,
                    seam.recovery,
                    units.length_from_m(seam.cot_m),
                    units.volume_from_bcm(seam.coal_volume_bcm),
                    units.mass_from_mt(seam.coal_tonnage_mt),
                    units.volume_from_bcm(seam.below_cot_bcm),
                    units.area_from_m2(seam.seam_covered_area_m2),
                    units.area_from_m2(seam.seam_uncovered_area_m2),
                    units.area_from_m2(seam.inverted_area_m2),
                    units.area_from_m2(seam.overlap_clamped_area_m2),
                )?;
            }
        }
    }

    out.flush()?;
    Ok(())
}

/// Write an [`OverdigReport`] to CSV using project [`UnitSettings`] and [`ExportConventions`].
pub fn write_overdig_report_csv_with_options(
    path: impl AsRef<Path>,
    report: &OverdigReport,
    units: &UnitSettings,
    export: &ExportConventions,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    write_overdig_report_csv_writer_with_options(file, report, units, export)
}

/// Write an [`OverdigReport`] to any `Write` sink using [`UnitSettings`] and [`ExportConventions`].
pub fn write_overdig_report_csv_writer_with_options<W: Write>(
    writer: W,
    report: &OverdigReport,
    units: &UnitSettings,
    export: &ExportConventions,
) -> Result<(), IoError> {
    let mut out = BufWriter::new(writer);
    let d = export.csv_delimiter.as_char();
    let p = export.sanitized().csv_decimals as usize;
    let lu = units.length.symbol();
    let au = units.area.csv_suffix();
    let vu = units.volume.csv_suffix();

    writeln!(
        out,
        "label{d}tolerance_{lu}{d}overdig_area_{au}{d}overdig_volume_{vu}{d}overdig_excess_beyond_tol_{vu}{d}on_grade_area_{au}{d}on_grade_net_volume_{vu}{d}underdig_area_{au}{d}underdig_volume_{vu}{d}underdig_excess_beyond_tol_{vu}{d}covered_area_{au}{d}boundary_area_{au}{d}uncovered_area_{au}{d}min_dz_{lu}{d}max_dz_{lu}{d}mean_dz_{lu}"
    )?;

    let write_row = |out: &mut BufWriter<W>, row: &OverdigRowReport| -> Result<(), IoError> {
        writeln!(
            out,
            "{}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{}{d}{:.p$}{d}{}{d}{}{d}{}",
            escape_csv_field_with_delim(&row.label, d),
            units.length_from_m(row.tolerance_m),
            units.area_from_m2(row.overdig_area_m2),
            units.volume_from_bcm(row.overdig_volume_bcm),
            units.volume_from_bcm(row.overdig_excess_beyond_tol_bcm),
            units.area_from_m2(row.on_grade_area_m2),
            units.volume_from_bcm(row.on_grade_net_volume_bcm),
            units.area_from_m2(row.underdig_area_m2),
            units.volume_from_bcm(row.underdig_volume_bcm),
            units.volume_from_bcm(row.underdig_excess_beyond_tol_bcm),
            units.area_from_m2(row.covered_area_m2),
            format_opt_f64_prec(row.boundary_area_m2.map(|v| units.area_from_m2(v)), p),
            units.area_from_m2(row.uncovered_area_m2),
            format_opt_f64_prec(row.min_dz_m.map(|v| units.length_from_m(v)), p),
            format_opt_f64_prec(row.max_dz_m.map(|v| units.length_from_m(v)), p),
            format_opt_f64_prec(row.mean_dz_m.map(|v| units.length_from_m(v)), p),
        )?;
        Ok(())
    };

    if report.rows.is_empty() {
        write_row(&mut out, &report.total)?;
    } else if report.rows.len() == 1 {
        write_row(&mut out, &report.rows[0])?;
    } else {
        for row in &report.rows {
            write_row(&mut out, row)?;
        }
        write_row(&mut out, &report.total)?;
    }

    out.flush()?;
    Ok(())
}

/// Write a single cross-section CSV using [`ExportConventions`] (coordinates remain canonical meters).
pub fn write_section_csv_with_options(
    path: impl AsRef<Path>,
    section_id: &str,
    station_m: Option<f64>,
    profiles: &[SurfaceSectionProfile],
    seams: &[SeamSectionProfile],
    export: &ExportConventions,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    write_section_csv_writer_with_options(file, section_id, station_m, profiles, seams, export)
}

/// Write a single cross-section CSV into any `Write` sink using [`ExportConventions`].
pub fn write_section_csv_writer_with_options<W: Write>(
    writer: W,
    section_id: &str,
    station_m: Option<f64>,
    profiles: &[SurfaceSectionProfile],
    seams: &[SeamSectionProfile],
    export: &ExportConventions,
) -> Result<(), IoError> {
    let mut out = BufWriter::new(writer);
    let d = export.csv_delimiter.as_char();
    let p = export.sanitized().csv_decimals as usize;
    writeln!(
        out,
        "section_id{d}station_m{d}layer{d}segment_index{d}chainage_m{d}easting{d}northing{d}z{d}seam_thickness_m"
    )?;
    write_section_rows_with_options(&mut out, section_id, station_m, profiles, seams, d, p)?;
    out.flush()?;
    Ok(())
}

/// Write batch cross-sections CSV using [`ExportConventions`] (coordinates remain canonical meters).
pub fn write_batch_sections_csv_with_options(
    path: impl AsRef<Path>,
    items: &[BatchSectionItem],
    export: &ExportConventions,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    write_batch_sections_csv_writer_with_options(file, items, export)
}

/// Write batch cross-sections CSV into any `Write` sink using [`ExportConventions`].
pub fn write_batch_sections_csv_writer_with_options<W: Write>(
    writer: W,
    items: &[BatchSectionItem],
    export: &ExportConventions,
) -> Result<(), IoError> {
    let mut out = BufWriter::new(writer);
    let d = export.csv_delimiter.as_char();
    let p = export.sanitized().csv_decimals as usize;
    writeln!(
        out,
        "section_id{d}station_m{d}layer{d}segment_index{d}chainage_m{d}easting{d}northing{d}z{d}seam_thickness_m"
    )?;
    for item in items {
        let seams = item
            .multi_seam
            .as_ref()
            .map_or(&[][..], |ms| ms.seams.as_slice());
        write_section_rows_with_options(
            &mut out,
            &item.section_line.id,
            Some(item.section_line.station_m),
            &item.profiles,
            seams,
            d,
            p,
        )?;
    }
    out.flush()?;
    Ok(())
}

fn write_section_rows_with_options<W: Write>(
    out: &mut W,
    section_id: &str,
    station_m: Option<f64>,
    profiles: &[SurfaceSectionProfile],
    seams: &[SeamSectionProfile],
    d: char,
    p: usize,
) -> Result<(), IoError> {
    let escaped_id = escape_csv_field_with_delim(section_id, d);
    let station_str = format_opt_f64_prec(station_m, p);

    for profile in profiles {
        let escaped_layer = escape_csv_field_with_delim(&profile.name, d);
        for (seg_idx, seg) in profile.segments.iter().enumerate() {
            for s in &seg.samples {
                writeln!(
                    out,
                    "{escaped_id}{d}{station_str}{d}{escaped_layer}{d}{seg_idx}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}",
                    s.chainage, s.easting, s.northing, s.z
                )?;
            }
        }
    }

    for seam in seams {
        let escaped_layer = escape_csv_field_with_delim(&seam.name, d);
        for (seg_idx, iv) in seam.intervals.iter().enumerate() {
            for s in &iv.samples {
                writeln!(
                    out,
                    "{escaped_id}{d}{station_str}{d}{escaped_layer}{d}{seg_idx}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}{d}{:.p$}",
                    s.chainage, s.easting, s.northing, s.z_roof, s.thickness
                )?;
            }
        }
    }

    Ok(())
}

/// Write a single cross-section's sampled points (surfaces + optional seam thicknesses) to CSV.
pub fn write_section_csv(
    path: impl AsRef<Path>,
    section_id: &str,
    station_m: Option<f64>,
    profiles: &[SurfaceSectionProfile],
    seams: &[SeamSectionProfile],
) -> Result<(), IoError> {
    let file = File::create(path)?;
    write_section_csv_writer(file, section_id, station_m, profiles, seams)
}

/// Write a single cross-section's sampled points as deterministic CSV into any `Write` sink.
pub fn write_section_csv_writer<W: Write>(
    writer: W,
    section_id: &str,
    station_m: Option<f64>,
    profiles: &[SurfaceSectionProfile],
    seams: &[SeamSectionProfile],
) -> Result<(), IoError> {
    let mut out = BufWriter::new(writer);
    writeln!(out, "{SECTION_CSV_HEADER}")?;
    write_section_rows(&mut out, section_id, station_m, profiles, seams)?;
    out.flush()?;
    Ok(())
}

/// Write a batch of cross-sections (all stations, surfaces, and optional seam thicknesses) to CSV.
pub fn write_batch_sections_csv(
    path: impl AsRef<Path>,
    items: &[BatchSectionItem],
) -> Result<(), IoError> {
    let file = File::create(path)?;
    write_batch_sections_csv_writer(file, items)
}

/// Write a batch of cross-sections as deterministic CSV into any `Write` sink.
pub fn write_batch_sections_csv_writer<W: Write>(
    writer: W,
    items: &[BatchSectionItem],
) -> Result<(), IoError> {
    let mut out = BufWriter::new(writer);
    writeln!(out, "{SECTION_CSV_HEADER}")?;
    for item in items {
        let seams = item
            .multi_seam
            .as_ref()
            .map_or(&[][..], |ms| ms.seams.as_slice());
        write_section_rows(
            &mut out,
            &item.section_line.id,
            Some(item.section_line.station_m),
            &item.profiles,
            seams,
        )?;
    }
    out.flush()?;
    Ok(())
}

fn write_section_rows<W: Write>(
    out: &mut W,
    section_id: &str,
    station_m: Option<f64>,
    profiles: &[SurfaceSectionProfile],
    seams: &[SeamSectionProfile],
) -> Result<(), IoError> {
    let escaped_id = escape_csv_field(section_id);
    let station_str = format_opt_f64(station_m);

    for profile in profiles {
        let escaped_layer = escape_csv_field(&profile.name);
        for (seg_idx, seg) in profile.segments.iter().enumerate() {
            for s in &seg.samples {
                writeln!(
                    out,
                    "{escaped_id},{station_str},{escaped_layer},{seg_idx},{:.6},{:.6},{:.6},{:.6},",
                    s.chainage, s.easting, s.northing, s.z
                )?;
            }
        }
    }

    for seam in seams {
        let escaped_layer = escape_csv_field(&seam.name);
        for (seg_idx, iv) in seam.intervals.iter().enumerate() {
            for s in &iv.samples {
                writeln!(
                    out,
                    "{escaped_id},{station_str},{escaped_layer},{seg_idx},{:.6},{:.6},{:.6},{:.6},{:.6}",
                    s.chainage, s.easting, s.northing, s.z_roof, s.thickness
                )?;
            }
        }
    }

    Ok(())
}

/// Named table section for structured Analyse CSV export.
#[derive(Debug, Clone)]
pub struct AnalyseCsvSection<'a> {
    pub title: &'a str,
    pub headers: &'a [&'a str],
    pub rows: Vec<Vec<String>>,
}

/// Write structured Analyse result tables to a CSV file (comma-delimited).
pub fn write_analyse_csv(
    path: impl AsRef<Path>,
    sections: &[AnalyseCsvSection<'_>],
) -> Result<(), IoError> {
    write_analyse_csv_with_delimiter(path, sections, ',')
}

/// Write structured Analyse result tables to a CSV file using a custom delimiter (e.g. `,` or `;`).
pub fn write_analyse_csv_with_delimiter(
    path: impl AsRef<Path>,
    sections: &[AnalyseCsvSection<'_>],
    delimiter: char,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    write_analyse_csv_writer_with_delimiter(file, sections, delimiter)
}

/// Write structured Analyse result tables as CSV to any `Write` sink (comma-delimited).
pub fn write_analyse_csv_writer<W: Write>(
    writer: W,
    sections: &[AnalyseCsvSection<'_>],
) -> Result<(), IoError> {
    write_analyse_csv_writer_with_delimiter(writer, sections, ',')
}

/// Write structured Analyse result tables as CSV to any `Write` sink using a custom delimiter.
pub fn write_analyse_csv_writer_with_delimiter<W: Write>(
    writer: W,
    sections: &[AnalyseCsvSection<'_>],
    delimiter: char,
) -> Result<(), IoError> {
    let mut out = BufWriter::new(writer);
    let mut wrote_any = false;
    let mut delim_buf = [0u8; 4];
    let delim_str = delimiter.encode_utf8(&mut delim_buf);
    for section in sections {
        if section.rows.is_empty() {
            continue;
        }
        if wrote_any {
            writeln!(out)?;
        }
        wrote_any = true;
        writeln!(
            out,
            "Section{delim_str}{}",
            escape_csv_field_with_delim(section.title, delimiter)
        )?;
        let header_line: Vec<String> = section
            .headers
            .iter()
            .map(|h| escape_csv_field_with_delim(h, delimiter))
            .collect();
        writeln!(out, "{}", header_line.join(delim_str))?;
        for row in &section.rows {
            let line: Vec<String> = row
                .iter()
                .map(|cell| escape_csv_field_with_delim(cell, delimiter))
                .collect();
            writeln!(out, "{}", line.join(delim_str))?;
        }
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use havex_domain::{BoundarySelection, VolumeConfig, VolumeRecipe};

    fn sample_recipe(per_boundary: bool) -> VolumeRecipe {
        VolumeRecipe {
            computed_at_unix: 0,
            config: VolumeConfig {
                top_source: "top.dxf".to_string(),
                bottom_source: "bot.dxf".to_string(),
                boundary_source: None,
                boundary_selection: BoundarySelection::None,
                per_boundary,
                grid_check_cell_size: None,
            },
        }
    }

    #[test]
    fn write_single_row_volume_csv() {
        let row = VolumeRowReport {
            label: "GLOBAL".to_string(),
            bench_label: None,
            min_z: None,
            max_z: None,
            cut_volume_bcm: 1000.0,
            fill_volume_bcm: 250.5,
            net_volume_bcm: 749.5,
            cut_area_m2: 100.0,
            fill_area_m2: 50.0,
            coplanar_area_m2: 0.0,
            covered_area_m2: 150.0,
            boundary_area_m2: None,
            uncovered_area_m2: 0.0,
        };
        let report = VolumeReport {
            recipe: sample_recipe(false),
            rows: vec![row.clone()],
            total: row,
            grid_sanity: None,
            elapsed_ms: 1.5,
        };

        let mut buf = Vec::new();
        write_volume_report_csv_writer(&mut buf, &report).unwrap();
        let text = String::from_utf8(buf).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], VOLUME_CSV_HEADER);
        assert_eq!(
            lines[1],
            "GLOBAL,1000.000000,250.500000,749.500000,100.000000,50.000000,0.000000,150.000000,,0.000000"
        );
    }

    #[test]
    fn write_per_boundary_volume_csv_with_total_and_escaping() {
        let r1 = VolumeRowReport {
            label: "BLK, \"A\"".to_string(),
            bench_label: None,
            min_z: None,
            max_z: None,
            cut_volume_bcm: 400.0,
            fill_volume_bcm: 0.0,
            net_volume_bcm: 400.0,
            cut_area_m2: 40.0,
            fill_area_m2: 0.0,
            coplanar_area_m2: 0.0,
            covered_area_m2: 40.0,
            boundary_area_m2: Some(50.0),
            uncovered_area_m2: 10.0,
        };
        let r2 = VolumeRowReport {
            label: "BLK_B".to_string(),
            bench_label: None,
            min_z: None,
            max_z: None,
            cut_volume_bcm: 600.0,
            fill_volume_bcm: 100.0,
            net_volume_bcm: 500.0,
            cut_area_m2: 60.0,
            fill_area_m2: 20.0,
            coplanar_area_m2: 0.0,
            covered_area_m2: 80.0,
            boundary_area_m2: Some(80.0),
            uncovered_area_m2: 0.0,
        };
        let total = VolumeRowReport {
            label: "TOTAL".to_string(),
            bench_label: None,
            min_z: None,
            max_z: None,
            cut_volume_bcm: 1000.0,
            fill_volume_bcm: 100.0,
            net_volume_bcm: 900.0,
            cut_area_m2: 100.0,
            fill_area_m2: 20.0,
            coplanar_area_m2: 0.0,
            covered_area_m2: 120.0,
            boundary_area_m2: Some(130.0),
            uncovered_area_m2: 10.0,
        };
        let report = VolumeReport {
            recipe: sample_recipe(true),
            rows: vec![r1, r2],
            total,
            grid_sanity: None,
            elapsed_ms: 2.0,
        };

        let mut buf = Vec::new();
        write_volume_report_csv_writer(&mut buf, &report).unwrap();
        let text = String::from_utf8(buf).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[1].starts_with("\"BLK, \"\"A\"\"\",400.000000,"));
        assert!(lines[2].starts_with("BLK_B,600.000000,"));
        assert!(lines[3].starts_with("TOTAL,1000.000000,100.000000,900.000000,"));
    }

    #[test]
    fn write_multi_seam_sr_csv_handles_na_and_seams() {
        use havex_domain::{MultiSeamConfig, MultiSeamSrRecipe};

        let zero_coal_block = MultiSeamSrBlockReport {
            label: "GLOBAL".to_string(),
            bench_label: None,
            min_z: None,
            max_z: None,
            total_excavation_bcm: 5000.0,
            total_coal_bcm: 0.0,
            total_coal_ton: 0.0,
            waste_bcm: 5000.0,
            stripping_ratio: None,
            global_covered_area_m2: 200.0,
            cut_footprint_area_m2: 200.0,
            boundary_area_m2: None,
            global_uncovered_area_m2: 0.0,
            seams: vec![SeamReport {
                seam_name: "SEAM_A".to_string(),
                sg: 1.3,
                recovery: 0.95,
                cot_m: 0.5,
                coal_volume_bcm: 0.0,
                coal_tonnage_mt: 0.0,
                coal_area_m2: 0.0,
                below_cot_bcm: 12.5,
                below_cot_area_m2: 50.0,
                seam_covered_area_m2: 150.0,
                seam_uncovered_area_m2: 50.0,
                inverted_area_m2: 10.0,
                overlap_clamped_area_m2: 0.0,
            }],
            warnings: Vec::new(),
        };

        let report = MultiSeamSrReport {
            recipe: MultiSeamSrRecipe {
                computed_at_unix: 0,
                config: MultiSeamConfig {
                    topo_source: "topo.dxf".to_string(),
                    pit_base_source: "pit.dxf".to_string(),
                    topo_layers: Vec::new(),
                    pit_base_layers: Vec::new(),
                    topo_from_3dface: false,
                    pit_base_from_3dface: false,
                    seams: Vec::new(),
                    boundary_source: None,
                    boundary_selection: BoundarySelection::None,
                    per_boundary: false,
                },
            },
            rows: vec![zero_coal_block.clone()],
            total: zero_coal_block,
            elapsed_ms: 3.2,
        };

        let mut buf1 = Vec::new();
        let mut buf2 = Vec::new();
        write_multi_seam_sr_csv_writer(&mut buf1, &report).unwrap();
        write_multi_seam_sr_csv_writer(&mut buf2, &report).unwrap();
        assert_eq!(buf1, buf2, "CSV output must be deterministic");

        let text = String::from_utf8(buf1).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], SR_SUMMARY_CSV_HEADER);
        assert_eq!(
            lines[1],
            "GLOBAL,5000.000000,0.000000,0.000000,5000.000000,N/A,200.000000,200.000000,,0.000000"
        );
        assert_eq!(lines[2], "");
        assert_eq!(lines[3], SR_SEAM_CSV_HEADER);
        assert_eq!(
            lines[4],
            "GLOBAL,SEAM_A,1.300000,0.950000,0.500000,0.000000,0.000000,12.500000,150.000000,50.000000,10.000000,0.000000"
        );
    }

    #[test]
    fn write_overdig_csv_single_and_per_boundary() {
        use havex_domain::{OverdigConfig, OverdigRecipe};

        let r1 = OverdigRowReport {
            label: "PIT_N".to_string(),
            tolerance_m: 0.2,
            overdig_area_m2: 40.0,
            overdig_volume_bcm: 24.0,
            overdig_excess_beyond_tol_bcm: 16.0,
            on_grade_area_m2: 20.0,
            on_grade_net_volume_bcm: 0.0,
            underdig_area_m2: 40.0,
            underdig_volume_bcm: 24.0,
            underdig_excess_beyond_tol_bcm: 16.0,
            covered_area_m2: 100.0,
            boundary_area_m2: Some(110.0),
            uncovered_area_m2: 10.0,
            min_dz_m: Some(-1.0),
            max_dz_m: Some(1.0),
            mean_dz_m: Some(0.0),
        };
        let r2 = OverdigRowReport {
            label: "PIT_S".to_string(),
            tolerance_m: 0.2,
            overdig_area_m2: 0.0,
            overdig_volume_bcm: 0.0,
            overdig_excess_beyond_tol_bcm: 0.0,
            on_grade_area_m2: 50.0,
            on_grade_net_volume_bcm: 2.5,
            underdig_area_m2: 0.0,
            underdig_volume_bcm: 0.0,
            underdig_excess_beyond_tol_bcm: 0.0,
            covered_area_m2: 50.0,
            boundary_area_m2: Some(50.0),
            uncovered_area_m2: 0.0,
            min_dz_m: Some(0.0),
            max_dz_m: Some(0.1),
            mean_dz_m: Some(0.05),
        };
        let total = OverdigRowReport {
            label: "TOTAL".to_string(),
            tolerance_m: 0.2,
            overdig_area_m2: 40.0,
            overdig_volume_bcm: 24.0,
            overdig_excess_beyond_tol_bcm: 16.0,
            on_grade_area_m2: 70.0,
            on_grade_net_volume_bcm: 2.5,
            underdig_area_m2: 40.0,
            underdig_volume_bcm: 24.0,
            underdig_excess_beyond_tol_bcm: 16.0,
            covered_area_m2: 150.0,
            boundary_area_m2: Some(160.0),
            uncovered_area_m2: 10.0,
            min_dz_m: Some(-1.0),
            max_dz_m: Some(1.0),
            mean_dz_m: Some(2.5 / 150.0),
        };

        let report = OverdigReport {
            recipe: OverdigRecipe {
                computed_at_unix: 0,
                config: OverdigConfig {
                    actual_source: "actual.dxf".to_string(),
                    design_source: "design.dxf".to_string(),
                    tolerance_m: 0.2,
                    boundary_source: None,
                    boundary_selection: BoundarySelection::None,
                    per_boundary: true,
                    grid_check_cell_size: None,
                },
            },
            rows: vec![r1, r2],
            total,
            grid_sanity: None,
            elapsed_ms: 1.8,
        };

        let mut buf = Vec::new();
        write_overdig_report_csv_writer(&mut buf, &report).unwrap();
        let text = String::from_utf8(buf).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0], OVERDIG_CSV_HEADER);
        assert!(lines[1].starts_with("PIT_N,0.200000,40.000000,24.000000,16.000000,"));
        assert!(lines[2].starts_with("PIT_S,0.200000,0.000000,0.000000,0.000000,50.000000,"));
        assert!(lines[3].starts_with("TOTAL,0.200000,40.000000,24.000000,16.000000,70.000000,"));
    }

    #[test]
    fn write_volume_csv_with_imperial_units_and_semicolon_delimiter() {
        use havex_domain::{
            CsvDelimiter, ExportConventions, UnitSettings, CUBIC_METERS_PER_CUBIC_YARD,
            SQ_METERS_PER_ACRE,
        };

        let row = VolumeRowReport {
            label: "BLOCK;1".to_string(),
            bench_label: None,
            min_z: None,
            max_z: None,
            cut_volume_bcm: CUBIC_METERS_PER_CUBIC_YARD * 10.0,
            fill_volume_bcm: 0.0,
            net_volume_bcm: CUBIC_METERS_PER_CUBIC_YARD * 10.0,
            cut_area_m2: SQ_METERS_PER_ACRE * 2.0,
            fill_area_m2: 0.0,
            coplanar_area_m2: 0.0,
            covered_area_m2: SQ_METERS_PER_ACRE * 2.0,
            boundary_area_m2: Some(SQ_METERS_PER_ACRE * 2.0),
            uncovered_area_m2: 0.0,
        };
        let report = VolumeReport {
            recipe: sample_recipe(false),
            rows: vec![row.clone()],
            total: row,
            grid_sanity: None,
            elapsed_ms: 0.5,
        };
        let units = UnitSettings::imperial_us();
        let export = ExportConventions {
            csv_delimiter: CsvDelimiter::Semicolon,
            csv_decimals: 2,
            ..ExportConventions::default()
        };

        let mut buf = Vec::new();
        write_volume_report_csv_writer_with_options(&mut buf, &report, &units, &export).unwrap();
        let text = String::from_utf8(buf).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("cut_volume_bcy;fill_volume_bcy;"));
        assert!(lines[0].contains("cut_area_ac;"));
        assert!(lines[1].starts_with("\"BLOCK;1\";10.00;0.00;10.00;2.00;"));
    }
}
