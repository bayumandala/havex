#![allow(clippy::unwrap_used)]

use havex_domain::{CrsInfo, LayerKind, LayerMeta, Project};
use havex_geom::{Aabb3, TinMesh, Vec3};
use havex_io::{
    read_dxf_file, save_project, write_tin_dxf_3dface, DxfReadOptions, HvxGeometry, ProjectBundle,
};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_test_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("havex_m6_2_{tag}_{nanos}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn create_inclined_tin(e0: f64, n0: f64, z_base: f64, slope_x: f64) -> TinMesh {
    let vertices = vec![
        [e0, n0, z_base],
        [e0 + 100.0, n0, z_base + slope_x * 100.0],
        [e0 + 100.0, n0 + 100.0, z_base + slope_x * 100.0],
        [e0, n0 + 100.0, z_base],
    ];
    let pts: Vec<Vec3> = vertices.iter().copied().map(Vec3::from_array).collect();
    TinMesh {
        vertices,
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        aabb: Aabb3::from_points(&pts).unwrap(),
        breakline_edges: Vec::new(),
    }
}

#[test]
fn cli_section_single_and_batch_exports_csv_and_dxf() {
    let dir = temp_test_dir("section");
    let e0 = 500_000.0;
    let n0 = 9_800_000.0;

    let topo_path = dir.join("topo.dxf");
    let base_path = dir.join("pit_base.dxf");
    let roof_path = dir.join("seam_roof.dxf");
    let floor_path = dir.join("seam_floor.dxf");

    write_tin_dxf_3dface(
        &topo_path,
        &create_inclined_tin(e0, n0, 110.0, 0.05),
        "TOPO",
    )
    .unwrap();
    write_tin_dxf_3dface(
        &base_path,
        &create_inclined_tin(e0, n0, 90.0, 0.0),
        "PIT_BASE",
    )
    .unwrap();
    write_tin_dxf_3dface(&roof_path, &create_inclined_tin(e0, n0, 102.0, 0.0), "ROOF").unwrap();
    write_tin_dxf_3dface(
        &floor_path,
        &create_inclined_tin(e0, n0, 98.0, 0.0),
        "FLOOR",
    )
    .unwrap();

    let out_csv = dir.join("batch_sec.csv");
    let out_dxf = dir.join("batch_sec_3d.dxf");
    let seam_arg = format!("SEAM_A={},{}", roof_path.display(), floor_path.display());

    let output = Command::new(env!("CARGO_BIN_EXE_havex-cli"))
        .args([
            "section",
            "--topo",
            topo_path.to_str().unwrap(),
            "--pit-base",
            base_path.to_str().unwrap(),
            "--seam",
            &seam_arg,
            "--from-3dface",
            "--baseline",
            "500020,9800050;500080,9800050",
            "--interval",
            "30",
            "--width",
            "40",
            "--dxf-mode",
            "3d",
            "--out-csv",
            out_csv.to_str().unwrap(),
            "--out-dxf",
            out_dxf.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "cli section failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["mode"], "batch");
    assert_eq!(json["section_count"], 3);
    assert_eq!(json["seam_count"], 1);

    let csv_text = fs::read_to_string(&out_csv).unwrap();
    assert!(csv_text.contains("SEC_001,0.000000,TOPO"));
    assert!(csv_text.contains("SEC_003,60.000000,SEAM_A"));
    assert!(csv_text.contains(",4.000000"));

    let (raw_dxf, _) = read_dxf_file(&out_dxf, &DxfReadOptions::default()).unwrap();
    assert_eq!(raw_dxf.strings.polylines.len(), 12);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_export_from_havex_project_tin_contour_and_section() {
    let dir = temp_test_dir("export");
    let project_dir = dir.join("demo.havex");

    let tin = create_inclined_tin(500_000.0, 9_800_000.0, 100.0, 0.2);
    let mut project = Project::new(
        "Demo",
        CrsInfo {
            epsg: Some(32750),
            name: "WGS 84 / UTM zone 50S".to_string(),
        },
    );
    let mut layer = LayerMeta::new("topo_01", "TOPO", LayerKind::SurfaceTin);
    layer.aabb = Some(tin.aabb);
    project.layers.push(layer);
    let mut bundle = ProjectBundle::new(project);
    bundle
        .geometries
        .insert("topo_01".to_string(), HvxGeometry::TinMesh(tin));
    save_project(&project_dir, &bundle).unwrap();

    // 1. Export TIN 3DFACE DXF from .havex/ project
    let tin_out = dir.join("exported_tin.dxf");
    let res_tin = Command::new(env!("CARGO_BIN_EXE_havex-cli"))
        .args([
            "export",
            "--kind",
            "tin-dxf",
            "--project",
            project_dir.to_str().unwrap(),
            "--out",
            tin_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        res_tin.status.success(),
        "export tin-dxf failed: {}",
        String::from_utf8_lossy(&res_tin.stderr)
    );
    let (raw_tin, _) = read_dxf_file(&tin_out, &DxfReadOptions::default()).unwrap();
    assert_eq!(raw_tin.mesh.triangles.len(), 2);

    // 2. Export 3D POLYLINE contours from .havex/ project
    let cont_out = dir.join("exported_contours.dxf");
    let res_cont = Command::new(env!("CARGO_BIN_EXE_havex-cli"))
        .args([
            "export",
            "--kind",
            "contour-dxf",
            "--project",
            project_dir.to_str().unwrap(),
            "--contour-interval",
            "5",
            "--major-interval",
            "10",
            "--contour-mode",
            "3dpolyline",
            "--out",
            cont_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        res_cont.status.success(),
        "export contour-dxf failed: {}",
        String::from_utf8_lossy(&res_cont.stderr)
    );
    let (raw_cont, _) = read_dxf_file(&cont_out, &DxfReadOptions::default()).unwrap();
    assert!(!raw_cont.strings.polylines.is_empty());

    // 3. Export 2D sheet section DXF + CSV from .havex/ project
    let sec_dxf_out = dir.join("exported_sec_2d.dxf");
    let res_sec_dxf = Command::new(env!("CARGO_BIN_EXE_havex-cli"))
        .args([
            "export",
            "--kind",
            "section-dxf",
            "--project",
            project_dir.to_str().unwrap(),
            "--line",
            "500000,9800050;500100,9800050",
            "--dxf-mode",
            "2d",
            "--ve",
            "2",
            "--out",
            sec_dxf_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        res_sec_dxf.status.success(),
        "export section-dxf failed: {}",
        String::from_utf8_lossy(&res_sec_dxf.stderr)
    );
    let (raw_sec, _) = read_dxf_file(&sec_dxf_out, &DxfReadOptions::default()).unwrap();
    assert_eq!(raw_sec.strings.polylines.len(), 1);

    let sec_csv_out = dir.join("exported_sec.csv");
    let res_sec_csv = Command::new(env!("CARGO_BIN_EXE_havex-cli"))
        .args([
            "export",
            "--kind",
            "section-csv",
            "--project",
            project_dir.to_str().unwrap(),
            "--line",
            "500000,9800050;500100,9800050",
            "--out",
            sec_csv_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        res_sec_csv.status.success(),
        "export section-csv failed: {}",
        String::from_utf8_lossy(&res_sec_csv.stderr)
    );
    let csv_text = fs::read_to_string(&sec_csv_out).unwrap();
    assert!(csv_text.contains("SEC_001,,TOPO,0,0.000000,500000.000000,9800050.000000,100.000000,"));

    let _ = fs::remove_dir_all(&dir);
}
