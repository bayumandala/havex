#![allow(clippy::unwrap_used)]

use havex_app::state::{
    allocate_next_entity_id, verify_raw_import_invariants, EditChangeSet, EditCommandStack,
    EditEntityKind, EditStackError, EntityChange, EntitySnapshot, DEFAULT_MAX_EDIT_BYTES,
    DEFAULT_MAX_EDIT_STEPS,
};
use havex_geom::{Polyline3D, TextAnnotation, TextKind, Vec3};
use havex_io::{CadEntityStyle, LineTypePattern, RawImportData};

fn sample_utm_raw() -> RawImportData {
    let mut raw = RawImportData::default();

    // 3 points (UTM coordinates)
    for i in 0..3 {
        raw.points.push(
            Vec3::new(
                500_000.123_456_789 + i as f64 * 10.25,
                9_800_000.987_654_32 + i as f64 * 5.5,
                120.0 + i as f64 * 1.125,
            ),
            format!("PTS_{i}"),
        );
        raw.point_colors.push(if i % 2 == 0 {
            Some([0.9, 0.2, 0.1, 1.0])
        } else {
            None
        });
    }

    // 3 polylines with styles, closed flags, and string_ids
    for i in 0..3 {
        let base_e = 500_100.0 + i as f64 * 50.0;
        let base_n = 9_800_100.0 + i as f64 * 25.0;
        raw.strings.polylines.push(Polyline3D {
            vertices: vec![
                Vec3::new(base_e, base_n, 100.5 + i as f64),
                Vec3::new(base_e + 12.345_678_901_234, base_n + 4.5, 101.25 + i as f64),
                Vec3::new(base_e + 20.0, base_n + 15.75, 102.0 + i as f64),
            ],
            closed: i == 1,
            layer: format!("STR_{i}"),
            string_id: Some(format!("CREST_{i}")),
        });
        raw.polyline_styles.push(if i == 1 {
            Some(CadEntityStyle {
                color: Some([0.1, 0.8, 0.3, 1.0]),
                lineweight_mm: Some(0.35),
                linetype_name: Some("DASHED".to_string()),
                linetype: Some(LineTypePattern::Dashed),
                linetype_scale: Some(1.5),
                fill_pattern: None,
                annotation: None,
            })
        } else {
            None
        });
    }

    // 3 text annotations
    for i in 0..3 {
        raw.texts.push(TextAnnotation {
            position: Vec3::new(
                500_200.5 + i as f64 * 7.25,
                9_800_200.75 + i as f64 * 3.125,
                150.0 + i as f64,
            ),
            text: format!("RL_{}", 150 + i),
            height: 2.5 + i as f64 * 0.25,
            rotation_deg: 45.0 * i as f64,
            layer: format!("TXT_{i}"),
            kind: if i == 1 {
                TextKind::Annotation
            } else {
                TextKind::Text
            },
        });
    }

    raw.ensure_entity_ids();
    verify_raw_import_invariants(&raw).unwrap();
    raw
}

fn assert_vec3_bit_exact(a: Vec3, b: Vec3) {
    assert_eq!(a.x.to_bits(), b.x.to_bits(), "x bits differ");
    assert_eq!(a.y.to_bits(), b.y.to_bits(), "y bits differ");
    assert_eq!(a.z.to_bits(), b.z.to_bits(), "z bits differ");
}

fn assert_raw_bit_exact(actual: &RawImportData, expected: &RawImportData) {
    assert_eq!(actual.points.points.len(), expected.points.points.len());
    for (a, b) in actual
        .points
        .points
        .iter()
        .zip(expected.points.points.iter())
    {
        assert_vec3_bit_exact(*a, *b);
    }
    assert_eq!(actual.points.layers, expected.points.layers);
    assert_eq!(actual.point_colors, expected.point_colors);
    assert_eq!(actual.entity_ids.point_ids, expected.entity_ids.point_ids);

    assert_eq!(
        actual.strings.polylines.len(),
        expected.strings.polylines.len()
    );
    for (a, b) in actual
        .strings
        .polylines
        .iter()
        .zip(expected.strings.polylines.iter())
    {
        assert_eq!(a.vertices.len(), b.vertices.len());
        for (va, vb) in a.vertices.iter().zip(b.vertices.iter()) {
            assert_vec3_bit_exact(*va, *vb);
        }
        assert_eq!(a.closed, b.closed);
        assert_eq!(a.layer, b.layer);
        assert_eq!(a.string_id, b.string_id);
    }
    assert_eq!(actual.polyline_styles, expected.polyline_styles);
    assert_eq!(
        actual.entity_ids.polyline_ids,
        expected.entity_ids.polyline_ids
    );

    assert_eq!(actual.texts.len(), expected.texts.len());
    for (a, b) in actual.texts.iter().zip(expected.texts.iter()) {
        assert_vec3_bit_exact(a.position, b.position);
        assert_eq!(a.text, b.text);
        assert_eq!(a.height.to_bits(), b.height.to_bits());
        assert_eq!(a.rotation_deg.to_bits(), b.rotation_deg.to_bits());
        assert_eq!(a.layer, b.layer);
        assert_eq!(a.kind, b.kind);
    }
    assert_eq!(actual.entity_ids.text_ids, expected.entity_ids.text_ids);
}

#[test]
fn apply_undo_bit_exact_round_trip_for_point_polyline_and_text() {
    let mut raw = sample_utm_raw();
    let baseline = raw.clone();
    let mut stack = EditCommandStack::new();
    assert_eq!(DEFAULT_MAX_EDIT_STEPS, 200);
    assert_eq!(DEFAULT_MAX_EDIT_BYTES, 256 * 1024 * 1024);

    // 1. Add one Point, one Polyline, one Text in a single changeset
    let new_pt_id = allocate_next_entity_id(&mut raw);
    let new_pl_id = allocate_next_entity_id(&mut raw);
    let new_tx_id = allocate_next_entity_id(&mut raw);

    let add_cs = EditChangeSet {
        label: "Add mixed entities".to_string(),
        changes: vec![
            EntityChange {
                kind: EditEntityKind::Point,
                entity_id: new_pt_id,
                index: raw.points.points.len(),
                before: None,
                after: Some(EntitySnapshot::Point {
                    position: Vec3::new(500_555.111_111_111, 9_800_666.222_222_22, 142.333_333_333),
                    layer: "PTS_NEW".to_string(),
                    color: Some([0.2, 0.4, 0.8, 1.0]),
                    marker: None,
                    metadata: None,
                }),
            },
            EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id: new_pl_id,
                index: raw.strings.polylines.len(),
                before: None,
                after: Some(EntitySnapshot::Polyline {
                    polyline: Polyline3D {
                        vertices: vec![
                            Vec3::new(500_700.125, 9_800_700.25, 99.5),
                            Vec3::new(500_710.375, 9_800_705.75, 100.125),
                            Vec3::new(500_705.5, 9_800_715.5, 100.875),
                        ],
                        closed: true,
                        layer: "STR_NEW".to_string(),
                        string_id: Some("TOE_NEW".to_string()),
                    },
                    style: Some(CadEntityStyle {
                        color: Some([0.9, 0.9, 0.1, 1.0]),
                        lineweight_mm: Some(0.5),
                        linetype_name: Some("CENTER".to_string()),
                        linetype: Some(LineTypePattern::Center),
                        linetype_scale: Some(2.0),
                        fill_pattern: None,
                        annotation: None,
                    }),
                    metadata: None,
                }),
            },
            EntityChange {
                kind: EditEntityKind::Text,
                entity_id: new_tx_id,
                index: raw.texts.len(),
                before: None,
                after: Some(EntitySnapshot::Text {
                    annotation: TextAnnotation {
                        position: Vec3::new(500_800.75, 9_800_800.25, 160.5),
                        text: "BENCH_160".to_string(),
                        height: 3.25,
                        rotation_deg: 27.5,
                        layer: "TXT_NEW".to_string(),
                        kind: TextKind::Annotation,
                    },
                    metadata: None,
                }),
            },
        ],
    };
    stack.apply(&mut raw, add_cs).unwrap();
    assert_eq!(raw.points.points.len(), 4);
    assert_eq!(raw.strings.polylines.len(), 4);
    assert_eq!(raw.texts.len(), 4);

    stack.undo(&mut raw).unwrap();
    assert_raw_bit_exact(&raw, &baseline);

    // 2. Modify existing Point, Polyline (including closed/string_id/style), and Text
    let pt_id = raw.entity_ids.point_ids[0];
    let (pt_idx, pt_before) =
        EntitySnapshot::capture_from_raw(&raw, EditEntityKind::Point, pt_id).unwrap();
    let pl_id = raw.entity_ids.polyline_ids[1];
    let (pl_idx, pl_before) =
        EntitySnapshot::capture_from_raw(&raw, EditEntityKind::Polyline, pl_id).unwrap();
    let tx_id = raw.entity_ids.text_ids[2];
    let (tx_idx, tx_before) =
        EntitySnapshot::capture_from_raw(&raw, EditEntityKind::Text, tx_id).unwrap();

    let mod_cs = EditChangeSet {
        label: "Modify mixed entities".to_string(),
        changes: vec![
            EntityChange {
                kind: EditEntityKind::Point,
                entity_id: pt_id,
                index: pt_idx,
                before: Some(pt_before),
                after: Some(EntitySnapshot::Point {
                    position: Vec3::new(500_099.999999, 9_800_099.111111, 130.5),
                    layer: "PTS_MOD".to_string(),
                    color: None,
                    marker: None,
                    metadata: None,
                }),
            },
            EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id: pl_id,
                index: pl_idx,
                before: Some(pl_before),
                after: Some(EntitySnapshot::Polyline {
                    polyline: Polyline3D {
                        vertices: vec![
                            Vec3::new(500_155.0, 9_800_130.0, 105.0),
                            Vec3::new(500_165.0, 9_800_140.0, 106.0),
                        ],
                        closed: false,
                        layer: "STR_MOD".to_string(),
                        string_id: Some("MODIFIED_ID".to_string()),
                    },
                    style: Some(CadEntityStyle {
                        color: Some([0.4, 0.4, 0.9, 1.0]),
                        lineweight_mm: Some(0.25),
                        linetype_name: Some("DOTTED".to_string()),
                        linetype: Some(LineTypePattern::Dotted),
                        linetype_scale: Some(0.75),
                        fill_pattern: None,
                        annotation: None,
                    }),
                    metadata: None,
                }),
            },
            EntityChange {
                kind: EditEntityKind::Text,
                entity_id: tx_id,
                index: tx_idx,
                before: Some(tx_before),
                after: Some(EntitySnapshot::Text {
                    annotation: TextAnnotation {
                        position: Vec3::new(500_250.0, 9_800_250.0, 155.0),
                        text: "UPDATED".to_string(),
                        height: 4.0,
                        rotation_deg: 180.0,
                        layer: "TXT_MOD".to_string(),
                        kind: TextKind::Annotation,
                    },
                    metadata: None,
                }),
            },
        ],
    };
    stack.apply(&mut raw, mod_cs).unwrap();
    assert!(!raw.strings.polylines[pl_idx].closed);
    assert_eq!(
        raw.strings.polylines[pl_idx].string_id.as_deref(),
        Some("MODIFIED_ID")
    );
    assert_eq!(raw.texts[tx_idx].text, "UPDATED");

    stack.undo(&mut raw).unwrap();
    assert_raw_bit_exact(&raw, &baseline);

    // 3. Delete one of each kind and undo back to bit-exact baseline
    let del_pt_id = raw.entity_ids.point_ids[2];
    let (del_pt_idx, del_pt_snap) =
        EntitySnapshot::capture_from_raw(&raw, EditEntityKind::Point, del_pt_id).unwrap();
    let del_pl_id = raw.entity_ids.polyline_ids[2];
    let (del_pl_idx, del_pl_snap) =
        EntitySnapshot::capture_from_raw(&raw, EditEntityKind::Polyline, del_pl_id).unwrap();
    let del_tx_id = raw.entity_ids.text_ids[2];
    let (del_tx_idx, del_tx_snap) =
        EntitySnapshot::capture_from_raw(&raw, EditEntityKind::Text, del_tx_id).unwrap();

    let del_cs = EditChangeSet {
        label: "Delete mixed entities".to_string(),
        changes: vec![
            EntityChange {
                kind: EditEntityKind::Point,
                entity_id: del_pt_id,
                index: del_pt_idx,
                before: Some(del_pt_snap),
                after: None,
            },
            EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id: del_pl_id,
                index: del_pl_idx,
                before: Some(del_pl_snap),
                after: None,
            },
            EntityChange {
                kind: EditEntityKind::Text,
                entity_id: del_tx_id,
                index: del_tx_idx,
                before: Some(del_tx_snap),
                after: None,
            },
        ],
    };
    stack.apply(&mut raw, del_cs).unwrap();
    assert_eq!(raw.points.points.len(), 2);
    assert_eq!(raw.strings.polylines.len(), 2);
    assert_eq!(raw.texts.len(), 2);

    stack.undo(&mut raw).unwrap();
    assert_raw_bit_exact(&raw, &baseline);
}

#[test]
fn undo_delete_restores_exact_middle_index_and_entity_id_and_redo_deletes_again() {
    let mut raw = sample_utm_raw();
    let baseline = raw.clone();
    let mut stack = EditCommandStack::new();

    // Delete middle polyline (index 1 of 3)
    let mid_id = raw.entity_ids.polyline_ids[1];
    let (mid_idx, mid_snap) =
        EntitySnapshot::capture_from_raw(&raw, EditEntityKind::Polyline, mid_id).unwrap();
    assert_eq!(mid_idx, 1);

    let del_mid = EditChangeSet {
        label: "Delete middle polyline".to_string(),
        changes: vec![EntityChange {
            kind: EditEntityKind::Polyline,
            entity_id: mid_id,
            index: mid_idx,
            before: Some(mid_snap),
            after: None,
        }],
    };

    stack.apply(&mut raw, del_mid).unwrap();
    assert_eq!(raw.strings.polylines.len(), 2);
    assert_eq!(
        raw.entity_ids.polyline_ids,
        vec![
            baseline.entity_ids.polyline_ids[0],
            baseline.entity_ids.polyline_ids[2]
        ]
    );

    // Undo restores exact middle index 1 and exact entity_id
    let undone = stack.undo(&mut raw).unwrap();
    assert_eq!(undone.label, "Delete middle polyline");
    assert_eq!(raw.strings.polylines.len(), 3);
    assert_eq!(raw.entity_ids.polyline_ids[1], mid_id);
    assert_raw_bit_exact(&raw, &baseline);

    // Redo deletes it cleanly again
    let redone = stack.redo(&mut raw).unwrap();
    assert_eq!(redone.label, "Delete middle polyline");
    assert_eq!(raw.strings.polylines.len(), 2);
    assert!(!raw.entity_ids.polyline_ids.contains(&mid_id));
    verify_raw_import_invariants(&raw).unwrap();
}

#[test]
fn next_entity_id_never_decrements_on_undo_and_allocates_monotonically() {
    let mut raw = sample_utm_raw();
    let mut stack = EditCommandStack::new();

    let id1 = allocate_next_entity_id(&mut raw);
    let next_after_id1 = raw.entity_ids.next_entity_id;
    assert_eq!(next_after_id1, id1 + 1);

    let idx1 = raw.points.points.len();
    stack
        .apply(
            &mut raw,
            EditChangeSet {
                label: "Add point 1".to_string(),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Point,
                    entity_id: id1,
                    index: idx1,
                    before: None,
                    after: Some(EntitySnapshot::Point {
                        position: Vec3::new(500_000.0, 9_800_000.0, 100.0),
                        layer: "PTS".to_string(),
                        color: None,
                        marker: None,
                        metadata: None,
                    }),
                }],
            },
        )
        .unwrap();

    // Undo the add: next_entity_id must NOT decrement
    stack.undo(&mut raw).unwrap();
    assert_eq!(raw.entity_ids.next_entity_id, next_after_id1);

    // Subsequent allocation must be strictly greater than id1
    let id2 = allocate_next_entity_id(&mut raw);
    assert_eq!(id2, id1 + 1);
    assert_eq!(raw.entity_ids.next_entity_id, id2 + 1);
}

#[test]
fn verify_raw_import_invariants_catches_all_corruptions() {
    // 1. Desynchronized parallel array lengths (points)
    let mut bad_pt_len = sample_utm_raw();
    bad_pt_len.point_colors.pop();
    assert!(matches!(
        verify_raw_import_invariants(&bad_pt_len),
        Err(EditStackError::InvariantViolation { .. })
    ));

    // 2. Desynchronized parallel array lengths (polylines)
    let mut bad_pl_len = sample_utm_raw();
    bad_pl_len.polyline_styles.pop();
    assert!(matches!(
        verify_raw_import_invariants(&bad_pl_len),
        Err(EditStackError::InvariantViolation { .. })
    ));

    // 3. Desynchronized parallel array lengths (texts)
    let mut bad_tx_len = sample_utm_raw();
    bad_tx_len.entity_ids.text_ids.pop();
    assert!(matches!(
        verify_raw_import_invariants(&bad_tx_len),
        Err(EditStackError::InvariantViolation { .. })
    ));

    // 4. Zero entity ID
    let mut zero_id = sample_utm_raw();
    zero_id.entity_ids.point_ids[0] = 0;
    assert!(matches!(
        verify_raw_import_invariants(&zero_id),
        Err(EditStackError::InvariantViolation { .. })
    ));

    // 5. Duplicate entity ID across different arrays (point_ids vs polyline_ids)
    let mut dup_id = sample_utm_raw();
    let shared_id = dup_id.entity_ids.point_ids[0];
    dup_id.entity_ids.polyline_ids[0] = shared_id;
    assert_eq!(
        verify_raw_import_invariants(&dup_id),
        Err(EditStackError::DuplicateEntityId {
            entity_id: shared_id
        })
    );

    // 6. Entity ID >= next_entity_id
    let mut bad_next = sample_utm_raw();
    let max_id = bad_next.entity_ids.text_ids[2];
    bad_next.entity_ids.next_entity_id = max_id;
    assert!(matches!(
        verify_raw_import_invariants(&bad_next),
        Err(EditStackError::InvariantViolation { .. })
    ));
}

#[test]
fn saved_index_dirty_tracking_and_discard_to_saved_preserve_redo() {
    let mut raw = sample_utm_raw();
    let mut stack = EditCommandStack::new();

    // Clean initially
    assert!(!stack.is_dirty());
    assert_eq!(stack.saved_index(), Some(0));
    assert_eq!(stack.cursor(), 0);
    assert!(stack.is_empty());

    // Apply edit 1 -> dirty
    let id1 = allocate_next_entity_id(&mut raw);
    let idx1 = raw.points.points.len();
    stack
        .apply(
            &mut raw,
            EditChangeSet {
                label: "Edit 1".to_string(),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Point,
                    entity_id: id1,
                    index: idx1,
                    before: None,
                    after: Some(EntitySnapshot::Point {
                        position: Vec3::new(500_001.0, 9_800_001.0, 101.0),
                        layer: "L".to_string(),
                        color: None,
                        marker: None,
                        metadata: None,
                    }),
                }],
            },
        )
        .unwrap();
    assert!(stack.is_dirty());
    assert_eq!(stack.cursor(), 1);

    // Mark saved -> clean
    stack.mark_saved();
    assert!(!stack.is_dirty());
    assert_eq!(stack.saved_index(), Some(1));
    let saved_state = raw.clone();

    // Undo past saved_index -> dirty again
    stack.undo(&mut raw).unwrap();
    assert!(stack.is_dirty());
    assert_eq!(stack.cursor(), 0);

    // Redo back to saved_index -> clean again
    stack.redo(&mut raw).unwrap();
    assert!(!stack.is_dirty());
    assert_eq!(stack.cursor(), 1);

    // Apply edit 2 and edit 3 -> dirty at cursor 3
    for step in 2..=3 {
        let id = allocate_next_entity_id(&mut raw);
        let idx = raw.points.points.len();
        stack
            .apply(
                &mut raw,
                EditChangeSet {
                    label: format!("Edit {step}"),
                    changes: vec![EntityChange {
                        kind: EditEntityKind::Point,
                        entity_id: id,
                        index: idx,
                        before: None,
                        after: Some(EntitySnapshot::Point {
                            position: Vec3::new(500_000.0 + step as f64, 9_800_000.0, 100.0),
                            layer: "L".to_string(),
                            color: None,
                            marker: None,
                            metadata: None,
                        }),
                    }],
                },
            )
            .unwrap();
    }
    assert!(stack.is_dirty());
    assert_eq!(stack.cursor(), 3);
    assert_eq!(stack.len(), 3);

    // Discard to saved -> returns to cursor 1, clean, with redo entries (Edit 2 & Edit 3) preserved
    let moved = stack.discard_to_saved(&mut raw).unwrap();
    assert_eq!(moved, 2);
    assert!(!stack.is_dirty());
    assert_eq!(stack.cursor(), 1);
    assert_eq!(stack.len(), 3);
    assert!(stack.can_redo());
    assert_raw_bit_exact(&raw, &saved_state);

    // Redo after discard works
    stack.redo(&mut raw).unwrap();
    assert!(stack.is_dirty());
    assert_eq!(stack.cursor(), 2);
}

#[test]
fn stack_limits_evict_oldest_by_max_steps_and_max_bytes_and_invalidate_saved_index() {
    // Part A: max_steps eviction
    let mut raw = sample_utm_raw();
    let mut stack = EditCommandStack::with_limits(2, DEFAULT_MAX_EDIT_BYTES);

    // Apply step 1, mark saved at cursor 1
    let id1 = allocate_next_entity_id(&mut raw);
    let idx1 = raw.points.points.len();
    stack
        .apply(
            &mut raw,
            EditChangeSet {
                label: "Step 1".to_string(),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Point,
                    entity_id: id1,
                    index: idx1,
                    before: None,
                    after: Some(EntitySnapshot::Point {
                        position: Vec3::new(500_010.0, 9_800_010.0, 100.0),
                        layer: "L".to_string(),
                        color: None,
                        marker: None,
                        metadata: None,
                    }),
                }],
            },
        )
        .unwrap();
    stack.mark_saved();
    assert_eq!(stack.saved_index(), Some(1));

    // Apply step 2 -> len=2, cursor=2, saved_index=Some(1)
    let id2 = allocate_next_entity_id(&mut raw);
    let idx2 = raw.points.points.len();
    stack
        .apply(
            &mut raw,
            EditChangeSet {
                label: "Step 2".to_string(),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Point,
                    entity_id: id2,
                    index: idx2,
                    before: None,
                    after: Some(EntitySnapshot::Point {
                        position: Vec3::new(500_020.0, 9_800_020.0, 100.0),
                        layer: "L".to_string(),
                        color: None,
                        marker: None,
                        metadata: None,
                    }),
                }],
            },
        )
        .unwrap();
    assert_eq!(stack.len(), 2);
    assert_eq!(stack.cursor(), 2);
    assert_eq!(stack.saved_index(), Some(1));

    // Apply step 3 -> evicts Step 1; len=2, cursor=2, saved_index shifts from Some(1) to Some(0)
    let id3 = allocate_next_entity_id(&mut raw);
    let idx3 = raw.points.points.len();
    stack
        .apply(
            &mut raw,
            EditChangeSet {
                label: "Step 3".to_string(),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Point,
                    entity_id: id3,
                    index: idx3,
                    before: None,
                    after: Some(EntitySnapshot::Point {
                        position: Vec3::new(500_030.0, 9_800_030.0, 100.0),
                        layer: "L".to_string(),
                        color: None,
                        marker: None,
                        metadata: None,
                    }),
                }],
            },
        )
        .unwrap();
    assert_eq!(stack.len(), 2);
    assert_eq!(stack.cursor(), 2);
    assert_eq!(stack.saved_index(), Some(0));

    // Apply step 4 -> evicts Step 2; saved_index was Some(0) so it becomes None (evicted)
    let id4 = allocate_next_entity_id(&mut raw);
    let idx4 = raw.points.points.len();
    stack
        .apply(
            &mut raw,
            EditChangeSet {
                label: "Step 4".to_string(),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Point,
                    entity_id: id4,
                    index: idx4,
                    before: None,
                    after: Some(EntitySnapshot::Point {
                        position: Vec3::new(500_040.0, 9_800_040.0, 100.0),
                        layer: "L".to_string(),
                        color: None,
                        marker: None,
                        metadata: None,
                    }),
                }],
            },
        )
        .unwrap();
    assert_eq!(stack.len(), 2);
    assert_eq!(stack.cursor(), 2);
    assert_eq!(stack.saved_index(), None);
    assert!(stack.is_dirty());
    assert_eq!(
        stack.discard_to_saved(&mut raw),
        Err(EditStackError::NoSavedState)
    );

    // Part B: max_bytes eviction
    let mut raw_b = sample_utm_raw();
    let big_vertices: Vec<Vec3> = (0..500)
        .map(|i| Vec3::new(500_000.0 + i as f64, 9_800_000.0, 100.0))
        .collect();
    let make_big_cs = |id: u64, idx: usize, label: &str| EditChangeSet {
        label: label.to_string(),
        changes: vec![EntityChange {
            kind: EditEntityKind::Polyline,
            entity_id: id,
            index: idx,
            before: None,
            after: Some(EntitySnapshot::Polyline {
                polyline: Polyline3D {
                    vertices: big_vertices.clone(),
                    closed: false,
                    layer: "BIG".to_string(),
                    string_id: None,
                },
                style: None,
                metadata: None,
            }),
        }],
    };

    let sample_cs = make_big_cs(100, 0, "Big 1");
    let one_entry_bytes = sample_cs.estimated_bytes();
    // Allow slightly more than 1 entry, less than 2 entries -> second apply evicts first
    let mut byte_stack = EditCommandStack::with_limits(50, one_entry_bytes + 64);

    let bid1 = allocate_next_entity_id(&mut raw_b);
    let idx1 = raw_b.strings.polylines.len();
    byte_stack
        .apply(&mut raw_b, make_big_cs(bid1, idx1, "Big 1"))
        .unwrap();
    assert_eq!(byte_stack.len(), 1);
    assert_eq!(byte_stack.total_bytes(), one_entry_bytes);
    assert_eq!(byte_stack.saved_index(), Some(0));

    let bid2 = allocate_next_entity_id(&mut raw_b);
    let idx2 = raw_b.strings.polylines.len();
    byte_stack
        .apply(&mut raw_b, make_big_cs(bid2, idx2, "Big 2"))
        .unwrap();
    assert_eq!(byte_stack.len(), 1);
    assert_eq!(byte_stack.cursor(), 1);
    assert_eq!(byte_stack.total_bytes(), one_entry_bytes);
    assert_eq!(byte_stack.saved_index(), None);

    // Undo of remaining newest entry succeeds cleanly
    let undone = byte_stack.undo(&mut raw_b).unwrap();
    assert_eq!(undone.label, "Big 2");
    assert!(!byte_stack.can_undo());
    verify_raw_import_invariants(&raw_b).unwrap();
}

#[test]
fn failed_apply_does_not_corrupt_raw_or_stack() {
    let mut raw = sample_utm_raw();
    let baseline = raw.clone();
    let mut stack = EditCommandStack::new();

    let valid_new_id = allocate_next_entity_id(&mut raw);
    let existing_id = raw.entity_ids.point_ids[0];

    // Second change fails due to duplicate entity_id -> first change must NOT be applied
    let bad_cs = EditChangeSet {
        label: "Partially invalid".to_string(),
        changes: vec![
            EntityChange {
                kind: EditEntityKind::Point,
                entity_id: valid_new_id,
                index: raw.points.points.len(),
                before: None,
                after: Some(EntitySnapshot::Point {
                    position: Vec3::new(500_500.0, 9_800_500.0, 100.0),
                    layer: "L".to_string(),
                    color: None,
                    marker: None,
                    metadata: None,
                }),
            },
            EntityChange {
                kind: EditEntityKind::Point,
                entity_id: existing_id,
                index: raw.points.points.len() + 1,
                before: None,
                after: Some(EntitySnapshot::Point {
                    position: Vec3::new(500_501.0, 9_800_501.0, 100.0),
                    layer: "L".to_string(),
                    color: None,
                    marker: None,
                    metadata: None,
                }),
            },
        ],
    };

    let err = stack.apply(&mut raw, bad_cs).unwrap_err();
    assert_eq!(
        err,
        EditStackError::DuplicateEntityId {
            entity_id: existing_id
        }
    );
    assert_raw_bit_exact(&raw, &baseline);
    assert!(stack.is_empty());
    assert!(!stack.is_dirty());
}
