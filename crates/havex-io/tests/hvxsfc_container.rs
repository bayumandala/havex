#![allow(clippy::unwrap_used)]

use havex_domain::{
    AssetOrigin, LayerAuditRecipe, ProjectMode, SanitizeConfig, TinBuildConfig, TinBuildRecipe,
};
use havex_geom::{Aabb3, TinMesh, Vec3};
use havex_io::{
    adopt_external_asset, delete_surface_from_hvxsfc, inspect_hvxsfc_file,
    list_project_workspace_entries, read_hvxsfc_surface_by_name, rename_surface_in_hvxsfc,
    upsert_surfaces_into_hvxsfc, write_hvxsfc_file, AdoptTargetFolder, HvxSfcSurfaceInput, IoError,
    SafeWriteOptions, SurfaceConflictPolicy, HVXSFC_HEADER_SIZE, HVXSFC_MAGIC,
    HVXSFC_SCHEMA_VERSION, PROJECT_SURFACE_DIR,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let id = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_hvxsfc_{label}_{pid}_{id}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn default_safe_opts() -> SafeWriteOptions {
    SafeWriteOptions {
        backup_dir: None,
        max_backups: 5,
        expected_fingerprint: None,
    }
}

fn sample_utm_tin(dx: f64, dy: f64, dz: f64) -> TinMesh {
    let vertices = vec![
        [
            500_000.123_456 + dx,
            9_800_000.654_321 + dy,
            123.456_789 + dz,
        ],
        [
            500_050.123_456 + dx,
            9_800_000.654_321 + dy,
            124.250_000 + dz,
        ],
        [
            500_050.123_456 + dx,
            9_800_040.654_321 + dy,
            126.875_000 + dz,
        ],
        [
            500_000.123_456 + dx,
            9_800_040.654_321 + dy,
            125.125_000 + dz,
        ],
    ];
    let triangles = vec![[0, 1, 2], [0, 2, 3]];
    let breakline_edges = vec![[0, 2], [1, 2]];
    let mut tin = TinMesh {
        vertices,
        triangles,
        aabb: Aabb3::new(Vec3::ZERO, Vec3::ZERO),
        breakline_edges,
    };
    tin.recompute_aabb();
    tin
}

fn sample_audit_recipe() -> LayerAuditRecipe {
    LayerAuditRecipe {
        source_path: Some("imports/pit8_topo.dxf".to_string()),
        source_sha256: Some("deadbeef01234567".to_string()),
        imported_at_unix: Some(1_765_000_000),
        tin_build: Some(TinBuildRecipe {
            source_path: "imports/pit8_topo.dxf".to_string(),
            source_sha256: Some("deadbeef01234567".to_string()),
            built_at_unix: 1_765_000_000,
            sanitize: Some(SanitizeConfig::default()),
            config: TinBuildConfig {
                max_edge_length: Some(50.0),
                ..Default::default()
            },
        }),
        ..Default::default()
    }
}

#[test]
fn hvxsfc_utm_f64_bit_exact_round_trip() {
    let dir = unique_temp_dir("roundtrip");
    let path = dir.join("pit8_surfaces.hvxsfc");

    let expected_tin = sample_utm_tin(0.0, 0.0, 0.0);
    let expected_area = expected_tin.area_2d();
    let expected_aabb = expected_tin.aabb;
    let expected_color = [0.25, 0.65, 0.35, 1.0];
    let expected_recipe = sample_audit_recipe();

    let input = HvxSfcSurfaceInput {
        name: "TOPO_NOV_2026".to_string(),
        tin: expected_tin.clone(),
        solid_color: expected_color,
        audit_recipe: Some(expected_recipe.clone()),
        source_file: Some("pit8_topo.dxf".to_string()),
        source_sha256: Some("deadbeef01234567".to_string()),
    };

    let (written_index, _fp) =
        write_hvxsfc_file(&path, None, &[input], &default_safe_opts()).unwrap();

    assert_eq!(written_index.schema_version, HVXSFC_SCHEMA_VERSION);
    assert_eq!(written_index.origin, [500_000.0, 9_800_000.0, 123.0]);
    assert_eq!(written_index.surfaces.len(), 1);

    let raw_bytes = fs::read(&path).unwrap();
    assert_eq!(&raw_bytes[0..8], &HVXSFC_MAGIC);

    let inspected = inspect_hvxsfc_file(&path).unwrap();
    assert_eq!(inspected, written_index);

    let entry = &inspected.surfaces[0];
    assert_eq!(entry.name, "TOPO_NOV_2026");
    assert_eq!(entry.vertex_count, 4);
    assert_eq!(entry.triangle_count, 2);
    assert_eq!(entry.breakline_count, 2);
    assert!((entry.area_2d_m2 - expected_area).abs() < 1e-12);
    assert_eq!(entry.aabb, Some(expected_aabb));
    assert_eq!(entry.solid_color, expected_color);
    assert_eq!(entry.source_file.as_deref(), Some("pit8_topo.dxf"));
    assert_eq!(entry.source_sha256.as_deref(), Some("deadbeef01234567"));
    assert!(entry.imported_at_unix.is_some());

    let loaded = read_hvxsfc_surface_by_name(&path, &inspected, "TOPO_NOV_2026").unwrap();
    assert_eq!(loaded.name, "TOPO_NOV_2026");
    assert_eq!(loaded.solid_color, expected_color);
    assert_eq!(loaded.audit_recipe, Some(expected_recipe));
    assert_eq!(loaded.source_file.as_deref(), Some("pit8_topo.dxf"));
    assert_eq!(loaded.source_sha256.as_deref(), Some("deadbeef01234567"));
    assert_eq!(loaded.tin.triangles, expected_tin.triangles);
    assert_eq!(loaded.tin.breakline_edges, expected_tin.breakline_edges);
    assert_eq!(loaded.tin.aabb, expected_aabb);
    assert!((loaded.tin.area_2d() - expected_area).abs() < 1e-12);

    // Bit-exact f64 UTM coordinate verification
    assert_eq!(loaded.tin.vertices.len(), expected_tin.vertices.len());
    for (got, exp) in loaded.tin.vertices.iter().zip(expected_tin.vertices.iter()) {
        assert_eq!(got[0].to_bits(), exp[0].to_bits());
        assert_eq!(got[1].to_bits(), exp[1].to_bits());
        assert_eq!(got[2].to_bits(), exp[2].to_bits());
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hvxsfc_lazy_load_single_surface_by_name() {
    let dir = unique_temp_dir("lazy_load");
    let path = dir.join("multi.hvxsfc");

    let s1 = HvxSfcSurfaceInput {
        name: "ORIG_TOPO".to_string(),
        tin: sample_utm_tin(0.0, 0.0, 0.0),
        solid_color: [0.3, 0.7, 0.4, 1.0],
        audit_recipe: None,
        source_file: Some("orig.dxf".to_string()),
        source_sha256: None,
    };
    let s2 = HvxSfcSurfaceInput {
        name: "PIT_DESIGN".to_string(),
        tin: sample_utm_tin(10.0, 20.0, -5.0),
        solid_color: [0.8, 0.4, 0.2, 1.0],
        audit_recipe: Some(sample_audit_recipe()),
        source_file: Some("design.dxf".to_string()),
        source_sha256: Some("cafebabe".to_string()),
    };

    write_hvxsfc_file(&path, None, &[s1, s2.clone()], &default_safe_opts()).unwrap();

    let index = inspect_hvxsfc_file(&path).unwrap();
    assert_eq!(index.surfaces.len(), 2);

    let loaded = read_hvxsfc_surface_by_name(&path, &index, "PIT_DESIGN").unwrap();
    assert_eq!(loaded.name, "PIT_DESIGN");
    assert_eq!(loaded.tin, s2.tin);
    assert_eq!(loaded.solid_color, s2.solid_color);
    assert_eq!(loaded.audit_recipe, s2.audit_recipe);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hvxsfc_upsert_auto_rename_overwrite_and_raw_passthrough() {
    let dir = unique_temp_dir("upsert");
    let path = dir.join("surfaces.hvxsfc");

    let s1 = HvxSfcSurfaceInput {
        name: "SEAM_A_ROOF".to_string(),
        tin: sample_utm_tin(0.0, 0.0, 0.0),
        solid_color: [0.2, 0.5, 0.8, 1.0],
        audit_recipe: None,
        source_file: None,
        source_sha256: None,
    };
    let s2 = HvxSfcSurfaceInput {
        name: "SEAM_A_FLOOR".to_string(),
        tin: sample_utm_tin(0.0, 0.0, -4.0),
        solid_color: [0.5, 0.3, 0.2, 1.0],
        audit_recipe: None,
        source_file: None,
        source_sha256: None,
    };

    let (idx1, names1, _) = upsert_surfaces_into_hvxsfc(
        &path,
        &[s1.clone(), s2.clone()],
        SurfaceConflictPolicy::AutoRename,
        &default_safe_opts(),
    )
    .unwrap();
    assert_eq!(names1, vec!["SEAM_A_ROOF", "SEAM_A_FLOOR"]);
    let untouched_floor_sha = idx1.surfaces[1].sha256.clone();

    // Upsert with AutoRename on colliding name
    let s1_v2 = HvxSfcSurfaceInput {
        name: "SEAM_A_ROOF".to_string(),
        tin: sample_utm_tin(1.0, 1.0, 1.0),
        solid_color: [0.9, 0.1, 0.1, 1.0],
        audit_recipe: None,
        source_file: None,
        source_sha256: None,
    };
    let (idx2, names2, _) = upsert_surfaces_into_hvxsfc(
        &path,
        std::slice::from_ref(&s1_v2),
        SurfaceConflictPolicy::AutoRename,
        &default_safe_opts(),
    )
    .unwrap();
    assert_eq!(names2, vec!["SEAM_A_ROOF (2)"]);
    assert_eq!(idx2.surfaces.len(), 3);
    assert_eq!(
        idx2.surfaces[1].sha256, untouched_floor_sha,
        "untouched surface chunk SHA-256 must stay identical (raw passthrough)"
    );

    // Upsert with Overwrite on existing name (case-insensitive)
    let s1_overwrite = HvxSfcSurfaceInput {
        name: "seam_a_roof".to_string(),
        tin: sample_utm_tin(2.0, 2.0, 2.0),
        solid_color: [0.1, 0.9, 0.9, 1.0],
        audit_recipe: None,
        source_file: Some("updated.dxf".to_string()),
        source_sha256: None,
    };
    let (idx3, names3, _) = upsert_surfaces_into_hvxsfc(
        &path,
        std::slice::from_ref(&s1_overwrite),
        SurfaceConflictPolicy::Overwrite,
        &default_safe_opts(),
    )
    .unwrap();
    assert_eq!(names3, vec!["SEAM_A_ROOF"]);
    assert_eq!(idx3.surfaces.len(), 3);
    assert_eq!(idx3.surfaces[1].sha256, untouched_floor_sha);
    assert_ne!(idx3.surfaces[0].sha256, idx1.surfaces[0].sha256);

    let reloaded = read_hvxsfc_surface_by_name(&path, &idx3, "SEAM_A_ROOF").unwrap();
    assert_eq!(reloaded.tin, s1_overwrite.tin);
    assert_eq!(reloaded.solid_color, s1_overwrite.solid_color);
    assert_eq!(reloaded.source_file.as_deref(), Some("updated.dxf"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hvxsfc_rename_and_delete_preserve_raw_chunks() {
    let dir = unique_temp_dir("rename_delete");
    let path = dir.join("ops.hvxsfc");

    let s1 = HvxSfcSurfaceInput {
        name: "ALPHA".to_string(),
        tin: sample_utm_tin(0.0, 0.0, 0.0),
        solid_color: [1.0, 0.0, 0.0, 1.0],
        audit_recipe: None,
        source_file: None,
        source_sha256: None,
    };
    let s2 = HvxSfcSurfaceInput {
        name: "BETA".to_string(),
        tin: sample_utm_tin(5.0, 5.0, 1.0),
        solid_color: [0.0, 1.0, 0.0, 1.0],
        audit_recipe: None,
        source_file: None,
        source_sha256: None,
    };

    let (idx0, _) =
        write_hvxsfc_file(&path, None, &[s1, s2.clone()], &default_safe_opts()).unwrap();
    let alpha_sha = idx0.surfaces[0].sha256.clone();
    let beta_sha = idx0.surfaces[1].sha256.clone();

    let (idx_renamed, _) =
        rename_surface_in_hvxsfc(&path, "ALPHA", "ALPHA_NEW", &default_safe_opts()).unwrap();
    assert_eq!(idx_renamed.surfaces[0].name, "ALPHA_NEW");
    assert_eq!(idx_renamed.surfaces[0].sha256, alpha_sha);
    assert_eq!(idx_renamed.surfaces[1].sha256, beta_sha);

    let loaded_renamed = read_hvxsfc_surface_by_name(&path, &idx_renamed, "ALPHA_NEW").unwrap();
    assert_eq!(loaded_renamed.name, "ALPHA_NEW");

    let (idx_deleted, _) =
        delete_surface_from_hvxsfc(&path, "ALPHA_NEW", &default_safe_opts()).unwrap();
    assert_eq!(idx_deleted.surfaces.len(), 1);
    assert_eq!(idx_deleted.surfaces[0].name, "BETA");
    assert_eq!(idx_deleted.surfaces[0].sha256, beta_sha);

    let loaded_beta = read_hvxsfc_surface_by_name(&path, &idx_deleted, "BETA").unwrap();
    assert_eq!(loaded_beta.tin, s2.tin);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hvxsfc_error_handling_for_corrupt_and_missing_inputs() {
    let dir = unique_temp_dir("errors");

    // 1. Invalid magic
    let bad_magic = dir.join("bad_magic.hvxsfc");
    fs::write(&bad_magic, vec![0u8; HVXSFC_HEADER_SIZE + 16]).unwrap();
    assert!(matches!(
        inspect_hvxsfc_file(&bad_magic),
        Err(IoError::InvalidHvxSfc(_))
    ));

    // 2. Truncated header
    let truncated = dir.join("truncated.hvxsfc");
    fs::write(&truncated, &HVXSFC_MAGIC[..]).unwrap();
    assert!(matches!(
        inspect_hvxsfc_file(&truncated),
        Err(IoError::InvalidHvxSfc(_))
    ));

    // Build a valid file to test missing surface name, corrupt TOC, and corrupt chunk
    let valid_path = dir.join("valid.hvxsfc");
    let s1 = HvxSfcSurfaceInput {
        name: "S1".to_string(),
        tin: sample_utm_tin(0.0, 0.0, 0.0),
        solid_color: [0.5, 0.5, 0.5, 1.0],
        audit_recipe: None,
        source_file: None,
        source_sha256: None,
    };
    let (index, _) = write_hvxsfc_file(&valid_path, None, &[s1], &default_safe_opts()).unwrap();

    // 3. Missing surface name
    assert!(matches!(
        read_hvxsfc_surface_by_name(&valid_path, &index, "DOES_NOT_EXIST"),
        Err(IoError::InvalidHvxSfc(_))
    ));
    assert!(matches!(
        delete_surface_from_hvxsfc(&valid_path, "DOES_NOT_EXIST", &default_safe_opts()),
        Err(IoError::InvalidHvxSfc(_))
    ));
    assert!(matches!(
        rename_surface_in_hvxsfc(&valid_path, "DOES_NOT_EXIST", "NEW", &default_safe_opts()),
        Err(IoError::InvalidHvxSfc(_))
    ));

    // 4. Corrupt compressed chunk
    let corrupt_chunk_path = dir.join("corrupt_chunk.hvxsfc");
    let mut bytes = fs::read(&valid_path).unwrap();
    let chunk_start = index.surfaces[0].byte_offset as usize;
    let chunk_len = index.surfaces[0].compressed_len as usize;
    for b in &mut bytes[chunk_start..chunk_start + chunk_len] {
        *b ^= 0xFF;
    }
    fs::write(&corrupt_chunk_path, &bytes).unwrap();
    let idx_corrupt_chunk = inspect_hvxsfc_file(&corrupt_chunk_path).unwrap();
    assert!(matches!(
        read_hvxsfc_surface_by_name(&corrupt_chunk_path, &idx_corrupt_chunk, "S1"),
        Err(IoError::InvalidHvxSfc(_))
    ));

    // 5. Corrupt compressed TOC
    let corrupt_toc_path = dir.join("corrupt_toc.hvxsfc");
    let mut toc_bytes = fs::read(&valid_path).unwrap();
    let toc_offset = u64::from_le_bytes(toc_bytes[40..48].try_into().unwrap()) as usize;
    for b in &mut toc_bytes[toc_offset..] {
        *b ^= 0xAA;
    }
    fs::write(&corrupt_toc_path, &toc_bytes).unwrap();
    assert!(matches!(
        inspect_hvxsfc_file(&corrupt_toc_path),
        Err(IoError::InvalidHvxSfc(_))
    ));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn project_surface_folder_adopt_and_workspace_listing() {
    let dir = unique_temp_dir("project_surface");
    let project_root = dir.join("Pit8Project");
    fs::create_dir_all(&project_root).unwrap();

    let ext_sfc = dir.join("pit8_topo.hvxsfc");
    let s1 = HvxSfcSurfaceInput {
        name: "TOPO".to_string(),
        tin: sample_utm_tin(0.0, 0.0, 0.0),
        solid_color: [0.4, 0.6, 0.4, 1.0],
        audit_recipe: None,
        source_file: None,
        source_sha256: None,
    };
    write_hvxsfc_file(&ext_sfc, None, &[s1], &default_safe_opts()).unwrap();

    let origin = adopt_external_asset(
        &project_root,
        &ext_sfc,
        AdoptTargetFolder::Surface,
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        origin,
        AssetOrigin::Internal {
            rel_path: format!("{PROJECT_SURFACE_DIR}/pit8_topo.hvxsfc")
        }
    );
    assert!(project_root
        .join(PROJECT_SURFACE_DIR)
        .join("pit8_topo.hvxsfc")
        .is_file());

    let entries = list_project_workspace_entries(&project_root, ProjectMode::Native).unwrap();
    assert!(entries
        .iter()
        .any(|e| e.is_dir && e.name == PROJECT_SURFACE_DIR));

    let _ = fs::remove_dir_all(&dir);
}
