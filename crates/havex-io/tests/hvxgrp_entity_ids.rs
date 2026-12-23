#![allow(clippy::unwrap_used)]

use havex_geom::{Polyline3D, TextAnnotation, TextKind, Vec3};
use havex_io::{
    compute_bytes_sha256, extract_raw_layer, inspect_hvxgrp_file, read_hvxgrp_layer_by_name,
    rename_layer_in_hvxgrp, restore_from_trash, trash_layer, upsert_layers_into_hvxgrp,
    HvxGrpLayerInput, LayerConflictPolicy, RawImportData, SafeWriteOptions, TrashItemKind,
    DEFAULT_ZSTD_LEVEL, HVXGRP_FLAG_ZSTD, HVXGRP_HEADER_SIZE, HVXGRP_MAGIC, HVXGRP_SCHEMA_VERSION,
};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("havex_hvxgrp_eid_{label}_{pid}_{id}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("group")).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Craft an authentic legacy v1 `.hvxgrp` file on disk (no trailing entity ID table,
/// `schema_version = 1` in header & TOC, no `next_entity_id` field in TOC entry).
fn write_legacy_v1_hvxgrp(path: &Path, origin: [f64; 3], layer_name: &str, data: &RawImportData) {
    let [ox, oy, oz] = origin;

    let mut rel_texts = Vec::with_capacity(data.texts.len());
    for t in &data.texts {
        let mut c = t.clone();
        c.position = Vec3::new(t.position.x - ox, t.position.y - oy, t.position.z - oz);
        rel_texts.push(c);
    }

    let polylines_meta: Vec<serde_json::Value> = data
        .strings
        .polylines
        .iter()
        .enumerate()
        .map(|(i, p)| {
            serde_json::json!({
                "closed": p.closed,
                "layer": p.layer,
                "string_id": p.string_id,
                "vertex_count": p.vertices.len() as u64,
                "style": data.polyline_styles.get(i).cloned().flatten(),
            })
        })
        .collect();

    let meta_json = serde_json::to_vec(&serde_json::json!({
        "layer_styles": data.layer_styles,
        "point_layers": data.points.layers,
        "point_colors": data.point_colors,
        "polylines": polylines_meta,
        "mesh_layers": data.mesh.layers,
        "mesh_triangle_colors": data.mesh_triangle_colors,
        "texts": rel_texts,
    }))
    .unwrap();

    let mut raw = Vec::new();
    raw.extend_from_slice(&(meta_json.len() as u32).to_le_bytes());
    raw.extend_from_slice(&meta_json);

    raw.extend_from_slice(&(data.points.points.len() as u64).to_le_bytes());
    for p in &data.points.points {
        raw.extend_from_slice(&(p.x - ox).to_le_bytes());
        raw.extend_from_slice(&(p.y - oy).to_le_bytes());
        raw.extend_from_slice(&(p.z - oz).to_le_bytes());
    }

    let total_poly_verts: u64 = data
        .strings
        .polylines
        .iter()
        .map(|p| p.vertices.len() as u64)
        .sum();
    raw.extend_from_slice(&total_poly_verts.to_le_bytes());
    for p in &data.strings.polylines {
        for v in &p.vertices {
            raw.extend_from_slice(&(v.x - ox).to_le_bytes());
            raw.extend_from_slice(&(v.y - oy).to_le_bytes());
            raw.extend_from_slice(&(v.z - oz).to_le_bytes());
        }
    }

    raw.extend_from_slice(&(data.mesh.vertices.len() as u64).to_le_bytes());
    for v in &data.mesh.vertices {
        raw.extend_from_slice(&(v.x - ox).to_le_bytes());
        raw.extend_from_slice(&(v.y - oy).to_le_bytes());
        raw.extend_from_slice(&(v.z - oz).to_le_bytes());
    }

    raw.extend_from_slice(&(data.mesh.triangles.len() as u64).to_le_bytes());
    for tri in &data.mesh.triangles {
        raw.extend_from_slice(&tri[0].to_le_bytes());
        raw.extend_from_slice(&tri[1].to_le_bytes());
        raw.extend_from_slice(&tri[2].to_le_bytes());
    }

    let uncompressed_len = raw.len() as u64;
    let compressed = zstd::stream::encode_all(Cursor::new(&raw), DEFAULT_ZSTD_LEVEL).unwrap();
    let sha256 = compute_bytes_sha256(&compressed);

    let toc_offset = HVXGRP_HEADER_SIZE as u64 + compressed.len() as u64;
    let toc_json = serde_json::to_vec(&serde_json::json!({
        "schema_version": 1u32,
        "origin": origin,
        "layers": [{
            "name": layer_name,
            "byte_offset": HVXGRP_HEADER_SIZE as u64,
            "compressed_len": compressed.len() as u64,
            "uncompressed_len": uncompressed_len,
            "sha256": sha256,
            "point_count": data.points.points.len(),
            "line_count": data.strings.polylines.len(),
            "triangle_count": data.mesh.triangles.len(),
            "text_count": data.texts.len(),
        }]
    }))
    .unwrap();
    let toc_compressed =
        zstd::stream::encode_all(Cursor::new(&toc_json), DEFAULT_ZSTD_LEVEL).unwrap();

    let mut file_bytes = Vec::new();
    file_bytes.extend_from_slice(&HVXGRP_MAGIC);
    file_bytes.extend_from_slice(&1u32.to_le_bytes()); // v1
    file_bytes.extend_from_slice(&HVXGRP_FLAG_ZSTD.to_le_bytes());
    file_bytes.extend_from_slice(&origin[0].to_le_bytes());
    file_bytes.extend_from_slice(&origin[1].to_le_bytes());
    file_bytes.extend_from_slice(&origin[2].to_le_bytes());
    file_bytes.extend_from_slice(&toc_offset.to_le_bytes());
    file_bytes.extend_from_slice(&(toc_compressed.len() as u64).to_le_bytes());
    file_bytes.extend_from_slice(&1u32.to_le_bytes());
    file_bytes.extend_from_slice(&compressed);
    file_bytes.extend_from_slice(&toc_compressed);

    fs::write(path, file_bytes).unwrap();
}

fn sample_utm_mixed_layer() -> RawImportData {
    let mut raw = RawImportData::default();
    raw.points.push(
        Vec3::new(500_123.456_789, 9_812_345.678_901, 120.125),
        "PTS",
    );
    raw.points
        .push(Vec3::new(500_133.25, 9_812_355.75, 121.625), "PTS");
    raw.point_colors = vec![None, None];

    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(500_100.125, 9_812_300.25, 110.5),
            Vec3::new(500_150.375, 9_812_340.75, 112.25),
        ],
        closed: false,
        layer: "CREST".to_string(),
        string_id: Some("S1".to_string()),
    });
    raw.polyline_styles = vec![None];

    raw.mesh.push_triangle(
        Vec3::new(500_110.0, 9_812_310.0, 100.0),
        Vec3::new(500_120.0, 9_812_310.0, 101.0),
        Vec3::new(500_115.0, 9_812_320.0, 102.5),
        "TIN",
    );
    raw.mesh_triangle_colors = vec![None];

    raw.texts.push(TextAnnotation {
        position: Vec3::new(500_140.5, 9_812_330.25, 118.75),
        text: "RL 118.75".to_string(),
        height: 2.0,
        rotation_deg: 0.0,
        layer: "TXT".to_string(),
        kind: TextKind::Annotation,
    });
    raw
}

#[test]
fn v1_load_assigns_sequential_ids_and_upgrades_cleanly_to_v2_bit_exact() {
    let dir = TempDir::new("v1_to_v2");
    let path = dir.path().join("group").join("legacy.hvxgrp");
    let origin = [500_100.0, 9_812_300.0, 100.0];
    let orig = sample_utm_mixed_layer();

    write_legacy_v1_hvxgrp(&path, origin, "LEGACY", &orig);

    // 1. Load legacy v1 file.
    let v1_idx = inspect_hvxgrp_file(&path).unwrap();
    assert_eq!(v1_idx.schema_version, 1);
    assert_eq!(v1_idx.layers[0].next_entity_id, 0);

    let loaded_v1 = read_hvxgrp_layer_by_name(&path, &v1_idx, "LEGACY").unwrap();
    // 2 points (1, 2), 1 polyline (3), 1 triangle (4), 1 text (5) -> next = 6.
    assert_eq!(loaded_v1.entity_ids.point_ids, vec![1, 2]);
    assert_eq!(loaded_v1.entity_ids.polyline_ids, vec![3]);
    assert_eq!(loaded_v1.entity_ids.mesh_triangle_ids, vec![4]);
    assert_eq!(loaded_v1.entity_ids.text_ids, vec![5]);
    assert_eq!(loaded_v1.entity_ids.next_entity_id, 6);

    // 2. Rewriting the v1 container (e.g. rename) upgrades untouched chunks to v2.
    let (v2_idx, _fp) =
        rename_layer_in_hvxgrp(&path, "LEGACY", "UPGRADED", &SafeWriteOptions::default()).unwrap();
    assert_eq!(v2_idx.schema_version, HVXGRP_SCHEMA_VERSION);
    assert_eq!(v2_idx.layers[0].next_entity_id, 6);

    // 3. Reload v2 and verify IDs and UTM f64 bits are exact.
    let reloaded = read_hvxgrp_layer_by_name(&path, &v2_idx, "UPGRADED").unwrap();
    assert_eq!(reloaded.entity_ids, loaded_v1.entity_ids);
    for (a, b) in reloaded.points.points.iter().zip(&loaded_v1.points.points) {
        assert_eq!(a.x.to_bits(), b.x.to_bits());
        assert_eq!(a.y.to_bits(), b.y.to_bits());
        assert_eq!(a.z.to_bits(), b.z.to_bits());
    }
    for (pa, pb) in reloaded
        .strings
        .polylines
        .iter()
        .zip(&loaded_v1.strings.polylines)
    {
        for (a, b) in pa.vertices.iter().zip(&pb.vertices) {
            assert_eq!(a.x.to_bits(), b.x.to_bits());
            assert_eq!(a.y.to_bits(), b.y.to_bits());
            assert_eq!(a.z.to_bits(), b.z.to_bits());
        }
    }
}

#[test]
fn delete_middle_entity_preserves_remaining_ids_and_never_reuses_ids() {
    let dir = TempDir::new("delete_mid");
    let path = dir.path().join("group").join("pit.hvxgrp");
    let opts = SafeWriteOptions::default();

    let mut raw = RawImportData::default();
    for i in 0..3 {
        raw.points.push(
            Vec3::new(500_000.0 + f64::from(i) * 10.0, 9_800_000.0, 100.0),
            "PTS",
        );
        raw.point_colors.push(None);
    }
    for i in 0..3 {
        raw.strings.polylines.push(Polyline3D {
            vertices: vec![
                Vec3::new(500_000.0, 9_800_000.0 + f64::from(i) * 5.0, 100.0),
                Vec3::new(500_050.0, 9_800_000.0 + f64::from(i) * 5.0, 100.0),
            ],
            closed: false,
            layer: "STR".to_string(),
            string_id: Some(format!("L{i}")),
        });
        raw.polyline_styles.push(None);
    }

    let (idx, _, _) = upsert_layers_into_hvxgrp(
        &path,
        &[HvxGrpLayerInput {
            name: "DESIGN".to_string(),
            data: raw,
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &opts,
    )
    .unwrap();
    assert_eq!(idx.schema_version, HVXGRP_SCHEMA_VERSION);
    assert_eq!(idx.layers[0].next_entity_id, 7);

    let mut loaded = read_hvxgrp_layer_by_name(&path, &idx, "DESIGN").unwrap();
    assert_eq!(loaded.entity_ids.point_ids, vec![1, 2, 3]);
    assert_eq!(loaded.entity_ids.polyline_ids, vec![4, 5, 6]);
    assert_eq!(loaded.entity_ids.next_entity_id, 7);

    // Delete middle point (id=2) and middle polyline (id=5).
    assert!(loaded.delete_point_by_id(2));
    assert!(loaded.delete_polyline_by_id(5));
    assert!(!loaded.delete_polyline_by_id(5));

    let (idx2, _, _) = upsert_layers_into_hvxgrp(
        &path,
        &[HvxGrpLayerInput {
            name: "DESIGN".to_string(),
            data: loaded,
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &opts,
    )
    .unwrap();
    assert_eq!(idx2.layers[0].next_entity_id, 7);

    let mut reloaded = read_hvxgrp_layer_by_name(&path, &idx2, "DESIGN").unwrap();
    assert_eq!(reloaded.entity_ids.point_ids, vec![1, 3]);
    assert_eq!(reloaded.entity_ids.polyline_ids, vec![4, 6]);
    assert_eq!(reloaded.entity_ids.next_entity_id, 7);

    // Add a new point and a new polyline -> must receive 7 and 8 (no reuse of 2 or 5).
    reloaded
        .points
        .push(Vec3::new(500_099.0, 9_800_000.0, 100.0), "PTS");
    reloaded.point_colors.push(None);
    reloaded.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(500_000.0, 9_800_050.0, 100.0),
            Vec3::new(500_050.0, 9_800_050.0, 100.0),
        ],
        closed: false,
        layer: "STR".to_string(),
        string_id: Some("NEW".to_string()),
    });
    reloaded.polyline_styles.push(None);

    let (idx3, _, _) = upsert_layers_into_hvxgrp(
        &path,
        &[HvxGrpLayerInput {
            name: "DESIGN".to_string(),
            data: reloaded,
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &opts,
    )
    .unwrap();
    assert_eq!(idx3.layers[0].next_entity_id, 9);

    let final_data = read_hvxgrp_layer_by_name(&path, &idx3, "DESIGN").unwrap();
    assert_eq!(final_data.entity_ids.point_ids, vec![1, 3, 7]);
    assert_eq!(final_data.entity_ids.polyline_ids, vec![4, 6, 8]);
    assert_eq!(final_data.entity_ids.next_entity_id, 9);
}

#[test]
fn v2_trash_roundtrip_and_v1_trash_restore_preserve_entity_ids() {
    let dir = TempDir::new("trash_v2");
    let v2_path = dir.path().join("group").join("v2_grp.hvxgrp");
    let opts = SafeWriteOptions::default();

    let mut raw = sample_utm_mixed_layer();
    raw.ensure_entity_ids();
    // Delete point 1 so IDs have a non-trivial gap: point [2], poly [3], tri [4], text [5], next=6.
    assert!(raw.delete_point_by_id(1));

    upsert_layers_into_hvxgrp(
        &v2_path,
        &[HvxGrpLayerInput {
            name: "PIT_V2".to_string(),
            data: raw.clone(),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &opts,
    )
    .unwrap();
    let (_, orig_entry, orig_chunk) = extract_raw_layer(&v2_path, "PIT_V2").unwrap();
    assert_eq!(orig_entry.next_entity_id, 6);

    let trashed = trash_layer(
        dir.path(),
        &v2_path,
        "PIT_V2",
        TrashItemKind::CadLayer,
        "v2_grp",
        &opts,
    )
    .unwrap();
    restore_from_trash(dir.path(), &trashed.manifest.trash_id, &opts).unwrap();

    let (_, restored_entry, restored_chunk) = extract_raw_layer(&v2_path, "PIT_V2").unwrap();
    assert_eq!(restored_chunk, orig_chunk);
    assert_eq!(restored_entry.next_entity_id, 6);

    let idx = inspect_hvxgrp_file(&v2_path).unwrap();
    let restored = read_hvxgrp_layer_by_name(&v2_path, &idx, "PIT_V2").unwrap();
    assert_eq!(restored.entity_ids.point_ids, vec![2]);
    assert_eq!(restored.entity_ids.polyline_ids, vec![3]);
    assert_eq!(restored.entity_ids.mesh_triangle_ids, vec![4]);
    assert_eq!(restored.entity_ids.text_ids, vec![5]);
    assert_eq!(restored.entity_ids.next_entity_id, 6);

    // Legacy v1 layer trashed and restored into v2 container upgrades cleanly to v2.
    let v1_path = dir.path().join("group").join("v1_grp.hvxgrp");
    write_legacy_v1_hvxgrp(
        &v1_path,
        [500_100.0, 9_812_300.0, 100.0],
        "OLD_V1",
        &sample_utm_mixed_layer(),
    );
    let v1_trashed = trash_layer(
        dir.path(),
        &v1_path,
        "OLD_V1",
        TrashItemKind::CadLayer,
        "v1_grp",
        &opts,
    )
    .unwrap();
    restore_from_trash(dir.path(), &v1_trashed.manifest.trash_id, &opts).unwrap();

    let upgraded_idx = inspect_hvxgrp_file(&v1_path).unwrap();
    assert_eq!(upgraded_idx.schema_version, HVXGRP_SCHEMA_VERSION);
    assert_eq!(upgraded_idx.layers[0].next_entity_id, 6);
    let upgraded = read_hvxgrp_layer_by_name(&v1_path, &upgraded_idx, "OLD_V1").unwrap();
    assert_eq!(upgraded.entity_ids.point_ids, vec![1, 2]);
    assert_eq!(upgraded.entity_ids.polyline_ids, vec![3]);
    assert_eq!(upgraded.entity_ids.mesh_triangle_ids, vec![4]);
    assert_eq!(upgraded.entity_ids.text_ids, vec![5]);
    assert_eq!(upgraded.entity_ids.next_entity_id, 6);
}
