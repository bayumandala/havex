#![allow(clippy::unwrap_used)]

use havex_geom::{
    slice_batch_multi_seam, Aabb3, BatchSectionConfig, ContourPolyline, FlatBvh, SeamSectionSpec,
    SectionPolyline, TinMesh, Vec2, Vec3,
};
use havex_io::{
    read_dxf_reader, write_batch_sections_csv_writer, write_batch_sections_dxf_writer,
    write_contours_dxf_with_mode_writer, write_section_csv_writer, write_section_dxf_writer,
    ContourDxfMode, DxfReadOptions, SectionDxfMode, SectionDxfOptions,
};
use std::io::Cursor;

fn plane_tin(e0: f64, n0: f64, z: f64) -> (TinMesh, FlatBvh) {
    let vertices = vec![
        [e0, n0, z],
        [e0 + 100.0, n0, z],
        [e0 + 100.0, n0 + 100.0, z],
        [e0, n0 + 100.0, z],
    ];
    let pts: Vec<Vec3> = vertices.iter().copied().map(Vec3::from_array).collect();
    let mesh = TinMesh {
        vertices,
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        aabb: Aabb3::from_points(&pts).unwrap(),
        breakline_edges: Vec::new(),
    };
    let bvh = FlatBvh::build(&mesh);
    (mesh, bvh)
}

#[test]
fn contour_dxf_3dpolyline_precision_and_roundtrip() {
    let contours = vec![
        ContourPolyline {
            elevation: 125.123456,
            is_major: true,
            is_closed: false,
            points: vec![
                Vec3::new(500_010.123456, 9_800_000.654321, 125.123456),
                Vec3::new(500_050.000001, 9_800_020.999999, 125.123456),
            ],
        },
        ContourPolyline {
            elevation: 120.0,
            is_major: false,
            is_closed: true,
            points: vec![
                Vec3::new(500_000.0, 9_800_000.0, 120.0),
                Vec3::new(500_010.0, 9_800_000.0, 120.0),
                Vec3::new(500_010.0, 9_800_010.0, 120.0),
            ],
        },
    ];

    let mut buf = Vec::new();
    write_contours_dxf_with_mode_writer(
        &mut buf,
        &contours,
        "MAJ_CONT",
        "MIN_CONT",
        ContourDxfMode::Polyline3D,
    )
    .unwrap();
    let text = String::from_utf8(buf.clone()).unwrap();
    assert!(text.contains("500010.123456"));
    assert!(text.contains("9800000.654321"));
    assert!(text.contains("125.123456"));

    let (raw, _diag) = read_dxf_reader(Cursor::new(&buf), &DxfReadOptions::default()).unwrap();
    assert_eq!(raw.strings.polylines.len(), 2);
    assert_eq!(raw.strings.polylines[0].layer, "MAJ_CONT");
    assert!(!raw.strings.polylines[0].closed);
    assert!((raw.strings.polylines[0].vertices[0].x - 500_010.123456).abs() < 1e-6);
    assert!((raw.strings.polylines[0].vertices[0].z - 125.123456).abs() < 1e-6);
    assert_eq!(raw.strings.polylines[1].layer, "MIN_CONT");
    assert!(raw.strings.polylines[1].closed);
}

#[test]
fn section_dxf_2d_and_3d_roundtrip_and_csv_export() {
    let e0 = 500_000.0;
    let n0 = 9_800_000.0;
    let (topo, topo_bvh) = plane_tin(e0, n0, 110.25);
    let (base, base_bvh) = plane_tin(e0, n0, 90.0);
    let (roof, roof_bvh) = plane_tin(e0, n0, 102.5);
    let (floor, floor_bvh) = plane_tin(e0, n0, 98.0);

    let baseline = SectionPolyline::from_line(
        Vec2::new(e0 + 20.0, n0 + 50.0),
        Vec2::new(e0 + 80.0, n0 + 50.0),
    )
    .unwrap();
    let cfg = BatchSectionConfig::symmetric(30.0, 40.0);
    let items = slice_batch_multi_seam(
        &baseline,
        &cfg,
        Some(("TOPO", &topo, &topo_bvh)),
        Some(("PIT_BASE", &base, &base_bvh)),
        &[SeamSectionSpec {
            name: "SEAM_A",
            roof: &roof,
            roof_bvh: &roof_bvh,
            floor: &floor,
            floor_bvh: &floor_bvh,
        }],
    )
    .unwrap();
    assert_eq!(items.len(), 3);

    // 1. 3D UTM DXF round-trip
    let mut dxf_3d = Vec::new();
    let opts_3d = SectionDxfOptions {
        mode: SectionDxfMode::Utm3D,
        layer_prefix: None,
    };
    write_batch_sections_dxf_writer(&mut dxf_3d, &items, &opts_3d).unwrap();
    let (raw_3d, _) = read_dxf_reader(Cursor::new(&dxf_3d), &DxfReadOptions::default()).unwrap();
    // 3 stations x 4 surfaces (TOPO, PIT_BASE, SEAM_A_Roof, SEAM_A_Floor) = 12 polylines
    assert_eq!(raw_3d.strings.polylines.len(), 12);
    assert_eq!(raw_3d.strings.polylines[0].layer, "TOPO");
    assert!((raw_3d.strings.polylines[0].vertices[0].z - 110.25).abs() < 1e-6);
    assert!((raw_3d.strings.polylines[0].vertices[0].x - (e0 + 20.0)).abs() < 1e-6);

    // 2. 2D Sheet DXF round-trip (single + batch with VE = 2.0)
    let mut dxf_2d_single = Vec::new();
    let opts_2d = SectionDxfOptions {
        mode: SectionDxfMode::Sheet2D {
            vertical_exaggeration: 2.0,
            row_spacing_m: 100.0,
            col_spacing_m: 80.0,
            columns: 2,
        },
        layer_prefix: Some("SEC".to_string()),
    };
    write_section_dxf_writer(&mut dxf_2d_single, &items[0].profiles, &opts_2d).unwrap();
    let (raw_2d_s, _) =
        read_dxf_reader(Cursor::new(&dxf_2d_single), &DxfReadOptions::default()).unwrap();
    assert_eq!(raw_2d_s.strings.polylines.len(), 4);
    assert_eq!(raw_2d_s.strings.polylines[0].layer, "SEC_TOPO");
    assert!((raw_2d_s.strings.polylines[0].vertices[0].y - 220.5).abs() < 1e-6);

    let mut dxf_2d_batch = Vec::new();
    write_batch_sections_dxf_writer(&mut dxf_2d_batch, &items, &opts_2d).unwrap();
    let (raw_2d_b, _) =
        read_dxf_reader(Cursor::new(&dxf_2d_batch), &DxfReadOptions::default()).unwrap();
    assert_eq!(raw_2d_b.strings.polylines.len(), 12);
    // Station 2 (index 1, col 1, row 0) shifted by +80.0 in X; station 3 (index 2, col 0, row 1) shifted by -100.0 in Y.
    assert!((raw_2d_b.strings.polylines[4].vertices[0].x - 80.0).abs() < 1e-6);
    assert!((raw_2d_b.strings.polylines[8].vertices[0].y - (220.5 - 100.0)).abs() < 1e-6);

    // 3. Single & Batch CSV export
    let mut csv_single = Vec::new();
    let seams0 = &items[0].multi_seam.as_ref().unwrap().seams;
    write_section_csv_writer(
        &mut csv_single,
        "SEC_001",
        Some(0.0),
        &items[0].profiles,
        seams0,
    )
    .unwrap();
    let csv_s_text = String::from_utf8(csv_single).unwrap();
    let s_lines: Vec<&str> = csv_s_text.lines().collect();
    assert_eq!(
        s_lines[0],
        "section_id,station_m,layer,segment_index,chainage_m,easting,northing,z,seam_thickness_m"
    );
    assert!(s_lines
        .iter()
        .any(|l| l.contains("SEAM_A") && l.ends_with(",4.500000")));

    let mut csv_batch = Vec::new();
    write_batch_sections_csv_writer(&mut csv_batch, &items).unwrap();
    let csv_b_text = String::from_utf8(csv_batch).unwrap();
    assert!(csv_b_text.contains("SEC_001,0.000000,TOPO"));
    assert!(csv_b_text.contains("SEC_002,30.000000,TOPO"));
    assert!(csv_b_text.contains("SEC_003,60.000000,SEAM_A"));
}
