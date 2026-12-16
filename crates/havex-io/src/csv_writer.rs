use crate::error::IoError;
use havex_domain::{VolumeReport, VolumeRowReport};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

const VOLUME_CSV_HEADER: &str = "label,cut_volume_bcm,fill_volume_bcm,net_volume_bcm,cut_area_m2,fill_area_m2,coplanar_area_m2,covered_area_m2,boundary_area_m2,uncovered_area_m2";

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
    writeln!(out, "{VOLUME_CSV_HEADER}")?;

    if report.rows.is_empty() {
        write_volume_row(&mut out, &report.total)?;
    } else if report.rows.len() == 1 {
        write_volume_row(&mut out, &report.rows[0])?;
    } else {
        for row in &report.rows {
            write_volume_row(&mut out, row)?;
        }
        write_volume_row(&mut out, &report.total)?;
    }

    out.flush()?;
    Ok(())
}

fn write_volume_row<W: Write>(out: &mut W, row: &VolumeRowReport) -> Result<(), IoError> {
    let escaped_label = escape_csv_field(&row.label);
    let boundary_area = match row.boundary_area_m2 {
        Some(v) => format!("{v:.6}"),
        None => String::new(),
    };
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
    Ok(())
}

fn escape_csv_field(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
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
}
