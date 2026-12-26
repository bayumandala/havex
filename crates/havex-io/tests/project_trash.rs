#![allow(clippy::unwrap_used)]

use havex_geom::{Aabb3, PointCloud, Polyline3D, RawTriangleMesh, StringSet, TinMesh, Vec3};
use havex_io::{
    compute_file_fingerprint, create_empty_hvxgrp_file, create_empty_hvxsfc_file, empty_trash,
    extract_raw_layer, extract_raw_surface, inspect_hvxgrp_file, inspect_hvxsfc_file, list_trash,
    purge_trash_entry, read_hvxgrp_layer_by_name, read_hvxsfc_surface_by_name, restore_from_trash,
    trash_container_file, trash_layer, upsert_layers_into_hvxgrp, write_hvxsfc_file,
    HvxGrpLayerInput, HvxSfcSurfaceInput, IoError, LayerConflictPolicy, RawImportData,
    SafeWriteOptions, TrashItemKind, TrashManifest, HAVEX_INTERNAL_DIR, PROJECT_TRASH_DIR,
    TRASH_SCHEMA_VERSION,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempProject {
    root: PathBuf,
}

impl TempProject {
    fn new(label: &str) -> Self {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let root = std::env::temp_dir().join(format!("havex_trash_test_{label}_{pid}_{seq}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("group")).unwrap();
        fs::create_dir_all(root.join("surface")).unwrap();
        Self { root }
    }

    fn path(&self) -> &Path {
        &self.root
    }

    fn trash_dir(&self) -> PathBuf {
        self.root.join(HAVEX_INTERNAL_DIR).join(PROJECT_TRASH_DIR)
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn sample_utm_raw_layer(offset_e: f64, offset_n: f64, layer_name: &str) -> RawImportData {
    let e0 = 500_123.456_789 + offset_e;
    let n0 = 9_812_345.678_901 + offset_n;
    let z0 = 124.375;

    let mut points = PointCloud::new();
    points.push(Vec3::new(e0, n0, z0), layer_name);
    points.push(Vec3::new(e0 + 15.125, n0 + 22.625, z0 + 3.5), layer_name);

    let poly = Polyline3D {
        vertices: vec![
            Vec3::new(e0, n0, z0),
            Vec3::new(e0 + 40.5, n0 + 10.25, z0 + 1.125),
            Vec3::new(e0 + 40.5, n0 + 55.75, z0 - 0.875),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("STR-01".to_string()),
    };

    let mesh = RawTriangleMesh {
        vertices: vec![
            Vec3::new(e0 + 1.0, n0 + 1.0, z0),
            Vec3::new(e0 + 11.0, n0 + 1.0, z0 + 2.0),
            Vec3::new(e0 + 6.0, n0 + 9.0, z0 + 1.5),
        ],
        triangles: vec![[0, 1, 2]],
        layers: vec![layer_name.to_string()],
    };

    RawImportData {
        points,
        strings: StringSet {
            polylines: vec![poly],
        },
        mesh,
        texts: Vec::new(),
        layer_styles: Default::default(),
        polyline_styles: vec![None],
        point_colors: vec![None, None],
        point_markers: vec![None, None],
        mesh_triangle_colors: vec![None],
        entity_ids: Default::default(),
        entity_metadata: Default::default(),
    }
}

fn sample_utm_tin(offset_e: f64, offset_n: f64) -> TinMesh {
    let e0 = 501_250.312_5 + offset_e;
    let n0 = 9_804_512.687_5 + offset_n;
    let mut tin = TinMesh {
        vertices: vec![
            [e0, n0, 88.125],
            [e0 + 50.25, n0 + 0.5, 91.625],
            [e0 + 25.75, n0 + 42.125, 95.375],
            [e0 + 75.5, n0 + 40.875, 89.25],
        ],
        triangles: vec![[0, 1, 2], [1, 3, 2]],
        aabb: Aabb3::new(Vec3::ZERO, Vec3::ZERO),
        breakline_edges: vec![[1, 2]],
    };
    tin.recompute_aabb();
    tin
}

fn assert_vec3_bit_exact(a: Vec3, b: Vec3) {
    assert_eq!(
        a.x.to_bits(),
        b.x.to_bits(),
        "X bits differ: {} vs {}",
        a.x,
        b.x
    );
    assert_eq!(
        a.y.to_bits(),
        b.y.to_bits(),
        "Y bits differ: {} vs {}",
        a.y,
        b.y
    );
    assert_eq!(
        a.z.to_bits(),
        b.z.to_bits(),
        "Z bits differ: {} vs {}",
        a.z,
        b.z
    );
}

#[test]
fn t1_hvxgrp_layer_trash_and_restore_is_byte_and_bit_exact() {
    let proj = TempProject::new("t1");
    let grp_path = proj.path().join("group").join("pit_design.hvxgrp");
    let opts = SafeWriteOptions::default();

    let layer_a = sample_utm_raw_layer(0.0, 0.0, "CREST");
    let layer_b = sample_utm_raw_layer(100.0, 200.0, "TOE");

    let (_idx, _names, fp) = upsert_layers_into_hvxgrp(
        &grp_path,
        &[
            HvxGrpLayerInput {
                name: "CREST".to_string(),
                data: layer_a.clone(),
                source_file: Some("pit.dxf".to_string()),
                source_sha256: None,
            },
            HvxGrpLayerInput {
                name: "TOE".to_string(),
                data: layer_b,
                source_file: None,
                source_sha256: None,
            },
        ],
        LayerConflictPolicy::Overwrite,
        &opts,
    )
    .unwrap();

    let (orig_origin, _orig_entry, orig_compressed) =
        extract_raw_layer(&grp_path, "CREST").unwrap();
    let orig_decoded =
        read_hvxgrp_layer_by_name(&grp_path, &inspect_hvxgrp_file(&grp_path).unwrap(), "CREST")
            .unwrap();

    let trash_opts = SafeWriteOptions {
        expected_fingerprint: Some(fp),
        ..Default::default()
    };
    let entry = trash_layer(
        proj.path(),
        &grp_path,
        "CREST",
        TrashItemKind::CadLayer,
        "pit_design",
        &trash_opts,
    )
    .unwrap();

    // Source container no longer has CREST, still has TOE.
    let after_trash_idx = inspect_hvxgrp_file(&grp_path).unwrap();
    assert_eq!(after_trash_idx.layers.len(), 1);
    assert_eq!(after_trash_idx.layers[0].name, "TOE");

    let listed = list_trash(proj.path()).unwrap();
    assert_eq!(listed.entries.len(), 1);
    assert!(listed.corrupt.is_empty());
    assert_eq!(listed.entries[0].manifest.trash_id, entry.manifest.trash_id);

    let outcome = restore_from_trash(proj.path(), &entry.manifest.trash_id, &opts).unwrap();
    assert_eq!(outcome.kind, TrashItemKind::CadLayer);
    assert_eq!(outcome.final_name, "CREST");
    assert!(!outcome.renamed);
    assert!(!outcome.recreated_container);

    // Restored compressed chunk is byte-identical & coordinates are bit-exact.
    let (restored_origin, _restored_entry, restored_compressed) =
        extract_raw_layer(&grp_path, "CREST").unwrap();
    assert_eq!(restored_origin[0].to_bits(), orig_origin[0].to_bits());
    assert_eq!(restored_origin[1].to_bits(), orig_origin[1].to_bits());
    assert_eq!(restored_origin[2].to_bits(), orig_origin[2].to_bits());
    assert_eq!(restored_compressed, orig_compressed);

    let restored_decoded =
        read_hvxgrp_layer_by_name(&grp_path, &inspect_hvxgrp_file(&grp_path).unwrap(), "CREST")
            .unwrap();
    assert_eq!(
        restored_decoded.points.points.len(),
        orig_decoded.points.points.len()
    );
    for (a, b) in restored_decoded
        .points
        .points
        .iter()
        .zip(&orig_decoded.points.points)
    {
        assert_vec3_bit_exact(*a, *b);
    }
    for (pa, pb) in restored_decoded
        .strings
        .polylines
        .iter()
        .zip(&orig_decoded.strings.polylines)
    {
        for (a, b) in pa.vertices.iter().zip(&pb.vertices) {
            assert_vec3_bit_exact(*a, *b);
        }
    }

    // Trash entry was removed after successful restore.
    assert!(list_trash(proj.path()).unwrap().entries.is_empty());
}

#[test]
fn t2_hvxsfc_surface_trash_and_restore_is_byte_and_bit_exact() {
    let proj = TempProject::new("t2");
    let sfc_path = proj.path().join("surface").join("topo.hvxsfc");
    let opts = SafeWriteOptions::default();

    let tin_a = sample_utm_tin(0.0, 0.0);
    let tin_b = sample_utm_tin(250.0, 500.0);

    let (_idx, fp) = write_hvxsfc_file(
        &sfc_path,
        None,
        &[
            HvxSfcSurfaceInput {
                name: "TOPO_2026".to_string(),
                tin: tin_a,
                solid_color: [0.5, 0.7, 0.4, 1.0],
                audit_recipe: None,
                source_file: Some("topo.dxf".to_string()),
                source_sha256: None,
            },
            HvxSfcSurfaceInput {
                name: "PIT_DESIGN".to_string(),
                tin: tin_b,
                solid_color: [0.7, 0.5, 0.3, 1.0],
                audit_recipe: None,
                source_file: None,
                source_sha256: None,
            },
        ],
        &opts,
    )
    .unwrap();

    let (orig_origin, _orig_entry, orig_compressed) =
        extract_raw_surface(&sfc_path, "TOPO_2026").unwrap();
    let orig_surface = read_hvxsfc_surface_by_name(
        &sfc_path,
        &inspect_hvxsfc_file(&sfc_path).unwrap(),
        "TOPO_2026",
    )
    .unwrap();

    let trash_opts = SafeWriteOptions {
        expected_fingerprint: Some(fp),
        ..Default::default()
    };
    let entry = trash_layer(
        proj.path(),
        &sfc_path,
        "TOPO_2026",
        TrashItemKind::Surface,
        "topo",
        &trash_opts,
    )
    .unwrap();

    assert_eq!(inspect_hvxsfc_file(&sfc_path).unwrap().surfaces.len(), 1);

    let outcome = restore_from_trash(proj.path(), &entry.manifest.trash_id, &opts).unwrap();
    assert_eq!(outcome.kind, TrashItemKind::Surface);
    assert_eq!(outcome.final_name, "TOPO_2026");
    assert!(!outcome.renamed);
    assert!(!outcome.recreated_container);

    let (restored_origin, _restored_entry, restored_compressed) =
        extract_raw_surface(&sfc_path, "TOPO_2026").unwrap();
    assert_eq!(restored_origin[0].to_bits(), orig_origin[0].to_bits());
    assert_eq!(restored_origin[1].to_bits(), orig_origin[1].to_bits());
    assert_eq!(restored_origin[2].to_bits(), orig_origin[2].to_bits());
    assert_eq!(restored_compressed, orig_compressed);

    let restored_surface = read_hvxsfc_surface_by_name(
        &sfc_path,
        &inspect_hvxsfc_file(&sfc_path).unwrap(),
        "TOPO_2026",
    )
    .unwrap();
    assert_eq!(
        restored_surface.tin.vertices.len(),
        orig_surface.tin.vertices.len()
    );
    for (a, b) in restored_surface
        .tin
        .vertices
        .iter()
        .zip(&orig_surface.tin.vertices)
    {
        assert_eq!(a[0].to_bits(), b[0].to_bits());
        assert_eq!(a[1].to_bits(), b[1].to_bits());
        assert_eq!(a[2].to_bits(), b[2].to_bits());
    }
}

#[test]
fn t3_container_file_trash_and_restore_for_hvxgrp_and_hvxsfc() {
    let proj = TempProject::new("t3");
    let grp_path = proj.path().join("group").join("survey.hvxgrp");
    let sfc_path = proj.path().join("surface").join("seam.hvxsfc");
    let opts = SafeWriteOptions::default();

    let (_idx, _names, grp_fp) = upsert_layers_into_hvxgrp(
        &grp_path,
        &[HvxGrpLayerInput {
            name: "BENCH_1".to_string(),
            data: sample_utm_raw_layer(0.0, 0.0, "BENCH_1"),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &opts,
    )
    .unwrap();
    let grp_bytes_orig = fs::read(&grp_path).unwrap();

    let (_idx, sfc_fp) = write_hvxsfc_file(
        &sfc_path,
        None,
        &[HvxSfcSurfaceInput {
            name: "SEAM_A".to_string(),
            tin: sample_utm_tin(0.0, 0.0),
            solid_color: [0.3, 0.3, 0.3, 1.0],
            audit_recipe: None,
            source_file: None,
            source_sha256: None,
        }],
        &opts,
    )
    .unwrap();
    let sfc_bytes_orig = fs::read(&sfc_path).unwrap();

    let grp_trash = trash_container_file(
        proj.path(),
        &grp_path,
        TrashItemKind::CadGroupFile,
        "survey",
        Some(&grp_fp),
    )
    .unwrap();
    assert!(!grp_path.exists());

    let sfc_trash = trash_container_file(
        proj.path(),
        &sfc_path,
        TrashItemKind::SurfaceGroupFile,
        "seam",
        Some(&sfc_fp),
    )
    .unwrap();
    assert!(!sfc_path.exists());

    let grp_out = restore_from_trash(proj.path(), &grp_trash.manifest.trash_id, &opts).unwrap();
    assert_eq!(grp_out.restored_container_path, grp_path);
    assert_eq!(grp_out.final_name, "survey.hvxgrp");
    assert!(!grp_out.renamed);
    assert_eq!(fs::read(&grp_path).unwrap(), grp_bytes_orig);

    let sfc_out = restore_from_trash(proj.path(), &sfc_trash.manifest.trash_id, &opts).unwrap();
    assert_eq!(sfc_out.restored_container_path, sfc_path);
    assert_eq!(sfc_out.final_name, "seam.hvxsfc");
    assert!(!sfc_out.renamed);
    assert_eq!(fs::read(&sfc_path).unwrap(), sfc_bytes_orig);
}

#[test]
fn t4_restore_recreates_deleted_container_with_original_origin() {
    let proj = TempProject::new("t4");
    let grp_path = proj.path().join("group").join("recreate.hvxgrp");
    let sfc_path = proj.path().join("surface").join("recreate.hvxsfc");
    let opts = SafeWriteOptions::default();

    upsert_layers_into_hvxgrp(
        &grp_path,
        &[HvxGrpLayerInput {
            name: "ROAD".to_string(),
            data: sample_utm_raw_layer(0.0, 0.0, "ROAD"),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &opts,
    )
    .unwrap();
    let (grp_origin, _, grp_chunk) = extract_raw_layer(&grp_path, "ROAD").unwrap();
    let grp_entry = trash_layer(
        proj.path(),
        &grp_path,
        "ROAD",
        TrashItemKind::CadLayer,
        "recreate",
        &opts,
    )
    .unwrap();
    fs::remove_file(&grp_path).unwrap();

    let grp_out = restore_from_trash(proj.path(), &grp_entry.manifest.trash_id, &opts).unwrap();
    assert!(grp_out.recreated_container);
    assert!(!grp_out.renamed);
    let (restored_grp_origin, _, restored_grp_chunk) =
        extract_raw_layer(&grp_path, "ROAD").unwrap();
    assert_eq!(restored_grp_origin, grp_origin);
    assert_eq!(restored_grp_chunk, grp_chunk);

    // Same for .hvxsfc
    write_hvxsfc_file(
        &sfc_path,
        None,
        &[HvxSfcSurfaceInput {
            name: "FLOOR".to_string(),
            tin: sample_utm_tin(0.0, 0.0),
            solid_color: [0.4, 0.6, 0.5, 1.0],
            audit_recipe: None,
            source_file: None,
            source_sha256: None,
        }],
        &opts,
    )
    .unwrap();
    let (sfc_origin, _, sfc_chunk) = extract_raw_surface(&sfc_path, "FLOOR").unwrap();
    let sfc_entry = trash_layer(
        proj.path(),
        &sfc_path,
        "FLOOR",
        TrashItemKind::Surface,
        "recreate",
        &opts,
    )
    .unwrap();
    fs::remove_file(&sfc_path).unwrap();

    let sfc_out = restore_from_trash(proj.path(), &sfc_entry.manifest.trash_id, &opts).unwrap();
    assert!(sfc_out.recreated_container);
    assert!(!sfc_out.renamed);
    let (restored_sfc_origin, _, restored_sfc_chunk) =
        extract_raw_surface(&sfc_path, "FLOOR").unwrap();
    assert_eq!(restored_sfc_origin, sfc_origin);
    assert_eq!(restored_sfc_chunk, sfc_chunk);
}

#[test]
fn t5_restore_into_container_with_different_origin_preserves_utm_world_coords() {
    let proj = TempProject::new("t5");
    let grp_path = proj.path().join("group").join("shifted.hvxgrp");
    let sfc_path = proj.path().join("surface").join("shifted.hvxsfc");
    let opts = SafeWriteOptions::default();

    // 1. CAD layer
    let orig_layer = sample_utm_raw_layer(0.0, 0.0, "BOUNDARY");
    upsert_layers_into_hvxgrp(
        &grp_path,
        &[HvxGrpLayerInput {
            name: "BOUNDARY".to_string(),
            data: orig_layer.clone(),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &opts,
    )
    .unwrap();
    let grp_entry = trash_layer(
        proj.path(),
        &grp_path,
        "BOUNDARY",
        TrashItemKind::CadLayer,
        "shifted",
        &opts,
    )
    .unwrap();

    // Replace container with a drastically different UTM origin (+10,000m E, +20,000m N, +50m Z).
    let new_origin = [510_000.0, 9_830_000.0, 50.0];
    create_empty_hvxgrp_file(&grp_path, new_origin, &opts).unwrap();

    let grp_out = restore_from_trash(proj.path(), &grp_entry.manifest.trash_id, &opts).unwrap();
    assert!(!grp_out.recreated_container);
    let grp_idx = inspect_hvxgrp_file(&grp_path).unwrap();
    assert_eq!(grp_idx.origin, new_origin);
    let restored_layer = read_hvxgrp_layer_by_name(&grp_path, &grp_idx, "BOUNDARY").unwrap();
    for (a, b) in restored_layer
        .points
        .points
        .iter()
        .zip(&orig_layer.points.points)
    {
        assert!((a.x - b.x).abs() < 1e-9, "X drifted: {} vs {}", a.x, b.x);
        assert!((a.y - b.y).abs() < 1e-9, "Y drifted: {} vs {}", a.y, b.y);
        assert!((a.z - b.z).abs() < 1e-9, "Z drifted: {} vs {}", a.z, b.z);
    }

    // 2. TIN surface
    let orig_tin = sample_utm_tin(0.0, 0.0);
    write_hvxsfc_file(
        &sfc_path,
        None,
        &[HvxSfcSurfaceInput {
            name: "ROOF".to_string(),
            tin: orig_tin.clone(),
            solid_color: [0.6, 0.4, 0.2, 1.0],
            audit_recipe: None,
            source_file: None,
            source_sha256: None,
        }],
        &opts,
    )
    .unwrap();
    let sfc_entry = trash_layer(
        proj.path(),
        &sfc_path,
        "ROOF",
        TrashItemKind::Surface,
        "shifted",
        &opts,
    )
    .unwrap();

    create_empty_hvxsfc_file(&sfc_path, new_origin, &opts).unwrap();
    restore_from_trash(proj.path(), &sfc_entry.manifest.trash_id, &opts).unwrap();

    let sfc_idx = inspect_hvxsfc_file(&sfc_path).unwrap();
    assert_eq!(sfc_idx.origin, new_origin);
    let restored_sfc = read_hvxsfc_surface_by_name(&sfc_path, &sfc_idx, "ROOF").unwrap();
    for (a, b) in restored_sfc.tin.vertices.iter().zip(&orig_tin.vertices) {
        assert!(
            (a[0] - b[0]).abs() < 1e-9,
            "X drifted: {} vs {}",
            a[0],
            b[0]
        );
        assert!(
            (a[1] - b[1]).abs() < 1e-9,
            "Y drifted: {} vs {}",
            a[1],
            b[1]
        );
        assert!(
            (a[2] - b[2]).abs() < 1e-9,
            "Z drifted: {} vs {}",
            a[2],
            b[2]
        );
    }
}

#[test]
fn t6_restore_name_conflict_auto_renames_without_overwriting() {
    let proj = TempProject::new("t6");
    let grp_path = proj.path().join("group").join("conflict.hvxgrp");
    let opts = SafeWriteOptions::default();

    let orig_layer = sample_utm_raw_layer(0.0, 0.0, "WALL");
    upsert_layers_into_hvxgrp(
        &grp_path,
        &[HvxGrpLayerInput {
            name: "WALL".to_string(),
            data: orig_layer.clone(),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &opts,
    )
    .unwrap();
    let layer_trash = trash_layer(
        proj.path(),
        &grp_path,
        "WALL",
        TrashItemKind::CadLayer,
        "conflict",
        &opts,
    )
    .unwrap();

    // User creates a new layer with the same name "WALL".
    let replacement_layer = sample_utm_raw_layer(500.0, 500.0, "WALL");
    upsert_layers_into_hvxgrp(
        &grp_path,
        &[HvxGrpLayerInput {
            name: "WALL".to_string(),
            data: replacement_layer.clone(),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &opts,
    )
    .unwrap();

    let out = restore_from_trash(proj.path(), &layer_trash.manifest.trash_id, &opts).unwrap();
    assert!(out.renamed);
    assert_eq!(out.final_name, "WALL (2)");
    let idx = inspect_hvxgrp_file(&grp_path).unwrap();
    assert_eq!(idx.layers.len(), 2);
    // Existing WALL was not overwritten.
    let kept = read_hvxgrp_layer_by_name(&grp_path, &idx, "WALL").unwrap();
    assert_vec3_bit_exact(kept.points.points[0], replacement_layer.points.points[0]);

    // Group file conflict -> <stem>_restored_1.hvxgrp
    let file_trash = trash_container_file(
        proj.path(),
        &grp_path,
        TrashItemKind::CadGroupFile,
        "conflict",
        None,
    )
    .unwrap();
    create_empty_hvxgrp_file(&grp_path, [0.0, 0.0, 0.0], &opts).unwrap();
    let file_out = restore_from_trash(proj.path(), &file_trash.manifest.trash_id, &opts).unwrap();
    assert!(file_out.renamed);
    assert_eq!(file_out.final_name, "conflict_restored_1.hvxgrp");
    assert!(file_out.restored_container_path.is_file());
    assert!(grp_path.is_file());
}

#[test]
fn t7_structured_errors_for_corrupt_tampered_and_traversal_inputs() {
    let proj = TempProject::new("t7");
    let opts = SafeWriteOptions::default();

    // 1. Container outside project_root
    let outside_dir = std::env::temp_dir().join(format!(
        "havex_trash_outside_{}",
        TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&outside_dir).unwrap();
    let outside_file = outside_dir.join("outside.hvxgrp");
    create_empty_hvxgrp_file(&outside_file, [0.0, 0.0, 0.0], &opts).unwrap();

    let err = trash_container_file(
        proj.path(),
        &outside_file,
        TrashItemKind::CadGroupFile,
        "outside",
        None,
    )
    .unwrap_err();
    assert!(
        matches!(err, IoError::TrashPathOutsideProject(_)),
        "got {err:?}"
    );
    let _ = fs::remove_dir_all(&outside_dir);

    // Prepare a valid trash entry to tamper with
    let grp_path = proj.path().join("group").join("err_case.hvxgrp");
    upsert_layers_into_hvxgrp(
        &grp_path,
        &[HvxGrpLayerInput {
            name: "L1".to_string(),
            data: sample_utm_raw_layer(0.0, 0.0, "L1"),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &opts,
    )
    .unwrap();
    let entry = trash_layer(
        proj.path(),
        &grp_path,
        "L1",
        TrashItemKind::CadLayer,
        "err_case",
        &opts,
    )
    .unwrap();

    // 2. Tampered payload.bin -> TrashPayloadHashMismatch (and trash entry is NOT deleted)
    let orig_payload = fs::read(&entry.payload_path).unwrap();
    let mut tampered = orig_payload.clone();
    tampered[0] ^= 0xFF;
    fs::write(&entry.payload_path, &tampered).unwrap();
    let err = restore_from_trash(proj.path(), &entry.manifest.trash_id, &opts).unwrap_err();
    assert!(
        matches!(err, IoError::TrashPayloadHashMismatch { .. }),
        "got {err:?}"
    );
    assert!(entry.entry_dir.is_dir());
    // Restore original payload for subsequent sub-checks
    fs::write(&entry.payload_path, &orig_payload).unwrap();

    // 3. Unknown schema_version -> UnsupportedTrashSchemaVersion
    let manifest_path = entry.entry_dir.join("manifest.json");
    let orig_manifest_json = fs::read(&manifest_path).unwrap();
    let mut bad_ver: TrashManifest = serde_json::from_slice(&orig_manifest_json).unwrap();
    bad_ver.schema_version = TRASH_SCHEMA_VERSION + 99;
    fs::write(&manifest_path, serde_json::to_vec(&bad_ver).unwrap()).unwrap();
    let err = restore_from_trash(proj.path(), &entry.manifest.trash_id, &opts).unwrap_err();
    assert!(
        matches!(
            err,
            IoError::UnsupportedTrashSchemaVersion { found, supported }
            if found == TRASH_SCHEMA_VERSION + 99 && supported == TRASH_SCHEMA_VERSION
        ),
        "got {err:?}"
    );

    // 4. Path traversal in original_rel_path (`..` and absolute)
    for bad_rel in [
        "../escape.hvxgrp",
        "group/../../escape.hvxgrp",
        "/abs/path.hvxgrp",
    ] {
        let mut bad_rel_manifest: TrashManifest =
            serde_json::from_slice(&orig_manifest_json).unwrap();
        bad_rel_manifest.original_rel_path = bad_rel.to_string();
        fs::write(
            &manifest_path,
            serde_json::to_vec(&bad_rel_manifest).unwrap(),
        )
        .unwrap();
        let err = restore_from_trash(proj.path(), &entry.manifest.trash_id, &opts).unwrap_err();
        assert!(
            matches!(err, IoError::TrashPathOutsideProject(_)),
            "for '{bad_rel}', got {err:?}"
        );
    }

    // 5. Corrupt manifest.json -> TrashManifestCorrupt
    fs::write(&manifest_path, b"{not valid json").unwrap();
    let err = restore_from_trash(proj.path(), &entry.manifest.trash_id, &opts).unwrap_err();
    assert!(
        matches!(err, IoError::TrashManifestCorrupt { .. }),
        "got {err:?}"
    );

    // 6. Missing trash_id -> TrashEntryNotFound
    let err = restore_from_trash(proj.path(), "nonexistent_id", &opts).unwrap_err();
    assert!(matches!(err, IoError::TrashEntryNotFound(_)), "got {err:?}");

    // 7. Traversal in trash_id -> TrashPathOutsideProject
    let err = restore_from_trash(proj.path(), "../evil", &opts).unwrap_err();
    assert!(
        matches!(err, IoError::TrashPathOutsideProject(_)),
        "got {err:?}"
    );
}

#[test]
fn t8_list_trash_tolerates_corrupt_entry_and_reports_it() {
    let proj = TempProject::new("t8");
    let grp_path = proj.path().join("group").join("mixed.hvxgrp");
    let opts = SafeWriteOptions::default();

    upsert_layers_into_hvxgrp(
        &grp_path,
        &[HvxGrpLayerInput {
            name: "GOOD".to_string(),
            data: sample_utm_raw_layer(0.0, 0.0, "GOOD"),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &opts,
    )
    .unwrap();
    let valid_entry = trash_layer(
        proj.path(),
        &grp_path,
        "GOOD",
        TrashItemKind::CadLayer,
        "mixed",
        &opts,
    )
    .unwrap();

    // Inject a corrupt entry folder alongside the valid one.
    let corrupt_dir = proj.trash_dir().join("999_corrupt_folder");
    fs::create_dir_all(&corrupt_dir).unwrap();
    fs::write(corrupt_dir.join("manifest.json"), b"broken").unwrap();

    let listed = list_trash(proj.path()).unwrap();
    assert_eq!(listed.entries.len(), 1);
    assert_eq!(
        listed.entries[0].manifest.trash_id,
        valid_entry.manifest.trash_id
    );
    assert_eq!(listed.corrupt.len(), 1);
    assert_eq!(listed.corrupt[0].dir_name, "999_corrupt_folder");

    // Purge single entry & empty remaining
    purge_trash_entry(proj.path(), &valid_entry.manifest.trash_id).unwrap();
    assert!(list_trash(proj.path()).unwrap().entries.is_empty());

    let removed = empty_trash(proj.path()).unwrap();
    assert_eq!(removed, 1);
    assert!(list_trash(proj.path()).unwrap().corrupt.is_empty());
}

#[test]
fn t9_failed_source_delete_cleans_up_trash_and_keeps_source_intact() {
    let proj = TempProject::new("t9");
    let grp_path = proj.path().join("group").join("guarded.hvxgrp");
    let opts = SafeWriteOptions::default();

    let (_idx, _names, stale_fp) = upsert_layers_into_hvxgrp(
        &grp_path,
        &[HvxGrpLayerInput {
            name: "KEEP_ME".to_string(),
            data: sample_utm_raw_layer(0.0, 0.0, "KEEP_ME"),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &opts,
    )
    .unwrap();

    // Modify container externally so `stale_fp` no longer matches.
    upsert_layers_into_hvxgrp(
        &grp_path,
        &[HvxGrpLayerInput {
            name: "EXTRA".to_string(),
            data: sample_utm_raw_layer(10.0, 10.0, "EXTRA"),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &opts,
    )
    .unwrap();

    let stale_opts = SafeWriteOptions {
        expected_fingerprint: Some(stale_fp.clone()),
        ..Default::default()
    };

    // 1. Fingerprint mismatch on trash_layer -> error, no trash left behind, source intact.
    let err = trash_layer(
        proj.path(),
        &grp_path,
        "KEEP_ME",
        TrashItemKind::CadLayer,
        "guarded",
        &stale_opts,
    )
    .unwrap_err();
    assert!(matches!(err, IoError::ExternalModificationConflict { .. }));
    assert!(list_trash(proj.path()).unwrap().entries.is_empty());
    assert_eq!(inspect_hvxgrp_file(&grp_path).unwrap().layers.len(), 2);

    // 2. Fingerprint mismatch on trash_container_file -> error, no trash left behind, source intact.
    let err = trash_container_file(
        proj.path(),
        &grp_path,
        TrashItemKind::CadGroupFile,
        "guarded",
        Some(&stale_fp),
    )
    .unwrap_err();
    assert!(matches!(err, IoError::ExternalModificationConflict { .. }));
    assert!(list_trash(proj.path()).unwrap().entries.is_empty());
    assert!(grp_path.is_file());

    // 3. Simulate delete failure AFTER trash write+verify by locking the file against deletion
    //    (allow reads via FILE_SHARE_READ=1 so extract/read succeeds, but block rename/remove).
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x0000_0001;

        let lock_handle = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&grp_path)
            .unwrap();

        let current_fp = compute_file_fingerprint(&grp_path).unwrap();
        let err = trash_container_file(
            proj.path(),
            &grp_path,
            TrashItemKind::CadGroupFile,
            "guarded",
            Some(&current_fp),
        )
        .unwrap_err();
        assert!(
            matches!(err, IoError::Io(_)),
            "expected Io error, got {err:?}"
        );

        // Trash folder created before remove_file MUST have been cleaned up.
        let listed = list_trash(proj.path()).unwrap();
        assert!(listed.entries.is_empty());
        assert!(listed.corrupt.is_empty());
        assert!(grp_path.is_file());

        // Same for trash_layer: extract + trash write succeed, delete_layer rename fails -> cleanup.
        let layer_opts = SafeWriteOptions {
            expected_fingerprint: Some(current_fp),
            ..Default::default()
        };
        let err = trash_layer(
            proj.path(),
            &grp_path,
            "KEEP_ME",
            TrashItemKind::CadLayer,
            "guarded",
            &layer_opts,
        )
        .unwrap_err();
        assert!(
            matches!(err, IoError::Io(_)),
            "expected Io error, got {err:?}"
        );

        let listed = list_trash(proj.path()).unwrap();
        assert!(listed.entries.is_empty());
        assert!(listed.corrupt.is_empty());
        assert_eq!(inspect_hvxgrp_file(&grp_path).unwrap().layers.len(), 2);

        drop(lock_handle);
    }
}
