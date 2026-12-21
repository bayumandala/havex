#![allow(clippy::unwrap_used)]

use havex_io::{
    inspect_dgn_bytes, mincom_dgn_color_to_rgba, read_dgn_bytes, DgnReadOptions, IoError,
    MINCOM_DGN_SIGNATURE, MINESCAPE_EXTENDED_DGN_SIGNATURE,
};

fn build_synthetic_dgn(origin: [f64; 3]) -> Vec<u8> {
    let page_size: usize = 2048;
    let idx_block_off: usize = page_size * 2; // 0x1000
    let mut buf = vec![0u8; page_size * 3]; // 0x1800

    // Header
    buf[0x00..0x04].copy_from_slice(&0x0004_53f9_u32.to_le_bytes());
    buf[0x14..0x18].copy_from_slice(&(page_size as u32).to_le_bytes());
    buf[0x3c..0x3c + MINCOM_DGN_SIGNATURE.len()].copy_from_slice(MINCOM_DGN_SIGNATURE);

    // Page 1: index block pointer
    buf[page_size..page_size + 4].copy_from_slice(&(idx_block_off as u32).to_le_bytes());

    let mut records: Vec<(usize, usize)> = Vec::new();
    let mut push_rec = |data: &[u8], buf: &mut Vec<u8>| {
        let off = buf.len();
        buf.extend_from_slice(data);
        records.push((off, data.len()));
    };

    // 1. Origin record (0x81)
    let mut origin_rec = vec![0u8; 0x5f + 24];
    origin_rec[0] = 0x81;
    origin_rec[0x5f..0x67].copy_from_slice(&origin[0].to_le_bytes());
    origin_rec[0x67..0x6f].copy_from_slice(&origin[1].to_le_bytes());
    origin_rec[0x6f..0x77].copy_from_slice(&origin[2].to_le_bytes());
    push_rec(&origin_rec, &mut buf);

    // 2. Two layers: PIT_A (id=0), PIT_B (id=1)
    for (id, name) in [(0u16, "PIT_A"), (1u16, "PIT_B")] {
        let mut lrec = vec![b' '; 75];
        lrec[0] = 0x86;
        lrec[1..3].copy_from_slice(&id.to_le_bytes());
        lrec[3..3 + name.len()].copy_from_slice(name.as_bytes());
        push_rec(&lrec, &mut buf);
    }

    let make_geom_rec = |etype: u16, lid: u16, pts: &[(f32, f32, f32)]| -> Vec<u8> {
        let mut r = vec![0u8; 30 + 24 + pts.len() * 12];
        r[0..2].copy_from_slice(&etype.to_le_bytes());
        r[2..4].copy_from_slice(&lid.to_le_bytes());
        r[20..24].copy_from_slice(&(pts.len() as u32).to_le_bytes());
        let xyz = 30 + 24;
        for (i, &(x, y, z)) in pts.iter().enumerate() {
            r[xyz + i * 4..xyz + (i + 1) * 4].copy_from_slice(&x.to_le_bytes());
            r[xyz + (pts.len() + i) * 4..xyz + (pts.len() + i + 1) * 4]
                .copy_from_slice(&y.to_le_bytes());
            r[xyz + (pts.len() * 2 + i) * 4..xyz + (pts.len() * 2 + i + 1) * 4]
                .copy_from_slice(&z.to_le_bytes());
        }
        r
    };

    // PIT_A: 1 point, 1 line, 1 polygon, 1 text
    push_rec(&make_geom_rec(1, 0, &[(10.0, 20.0, 5.0)]), &mut buf);
    push_rec(
        &make_geom_rec(2, 0, &[(0.0, 0.0, 10.0), (50.0, 0.0, 10.0)]),
        &mut buf,
    );
    push_rec(
        &make_geom_rec(
            3,
            0,
            &[
                (0.0, 0.0, 10.0),
                (50.0, 0.0, 10.0),
                (50.0, 50.0, 10.0),
                (0.0, 50.0, 10.0),
                (0.0, 0.0, 10.0),
            ],
        ),
        &mut buf,
    );
    let mut trec = vec![0u8; 0x66 + 160];
    trec[0..2].copy_from_slice(&4u16.to_le_bytes());
    trec[2..4].copy_from_slice(&0u16.to_le_bytes());
    trec[0x18..0x1c].copy_from_slice(&25.0f32.to_le_bytes());
    trec[0x1c..0x20].copy_from_slice(&25.0f32.to_le_bytes());
    trec[0x20..0x24].copy_from_slice(&10.0f32.to_le_bytes());
    trec[0x3a..0x3e].copy_from_slice(&5.0f32.to_le_bytes());
    trec[0x66..0x6c].copy_from_slice(b"RLP 10");
    push_rec(&trec, &mut buf);

    // PIT_B: 1 polygon
    push_rec(
        &make_geom_rec(
            3,
            1,
            &[
                (100.0, 0.0, 20.0),
                (150.0, 0.0, 20.0),
                (150.0, 50.0, 20.0),
                (100.0, 50.0, 20.0),
                (100.0, 0.0, 20.0),
            ],
        ),
        &mut buf,
    );

    // Write index block entries
    buf[idx_block_off..idx_block_off + 4].copy_from_slice(&(records.len() as u32).to_le_bytes());
    for (i, &(off, len)) in records.iter().enumerate() {
        let e = idx_block_off + 8 + i * 16;
        buf[e..e + 4].copy_from_slice(&(off as u32).to_le_bytes());
        buf[e + 4..e + 8].copy_from_slice(&(len as u32).to_le_bytes());
    }

    buf
}

#[test]
fn inspect_and_read_synthetic_mincom_dgn_utm() {
    let origin = [422_857.0, 9_693_835.0, 0.0];
    let bytes = build_synthetic_dgn(origin);

    let summary = inspect_dgn_bytes(&bytes).unwrap();
    assert_eq!(summary.origin, origin);
    assert_eq!(summary.layers.len(), 2);
    assert_eq!(summary.layers[0].name, "PIT_A");
    assert_eq!(summary.layers[0].point_count, 1);
    assert_eq!(summary.layers[0].line_count, 1);
    assert_eq!(summary.layers[0].polygon_count, 1);
    assert_eq!(summary.layers[0].text_count, 1);
    assert_eq!(summary.layers[1].name, "PIT_B");
    assert_eq!(summary.layers[1].polygon_count, 1);

    let (raw_all, _rep) =
        read_dgn_bytes(&bytes, "synthetic.dgn", &DgnReadOptions::default()).unwrap();
    assert_eq!(raw_all.points.len(), 1);
    assert!((raw_all.points.points[0].x - 422_867.0).abs() < 1e-6);
    assert!((raw_all.points.points[0].y - 9_693_855.0).abs() < 1e-6);
    assert!((raw_all.points.points[0].z - 5.0).abs() < 1e-6);
    assert_eq!(raw_all.strings.polylines.len(), 3);
    assert_eq!(raw_all.texts.len(), 1);
    assert_eq!(raw_all.texts[0].text, "RLP 10");

    // Case-insensitive single-layer filter
    let (raw_b, _) = read_dgn_bytes(
        &bytes,
        "synthetic.dgn",
        &DgnReadOptions {
            layer_filter: Some(vec!["pit_b".to_string()]),
        },
    )
    .unwrap();
    assert!(raw_b.points.is_empty());
    assert_eq!(raw_b.strings.polylines.len(), 1);
    assert!(raw_b.strings.polylines[0].closed);
    assert!((raw_b.strings.polylines[0].vertices[0].x - 422_957.0).abs() < 1e-6);
}

#[test]
fn invalid_dgn_signature_returns_error() {
    let err = inspect_dgn_bytes(b"NOT A MINCOM FILE").unwrap_err();
    assert!(matches!(err, IoError::InvalidDgn(_)));
}

#[test]
fn inspect_and_read_multipage_directory_beyond_512_blocks() {
    let page_size: usize = 2048;
    let total_blocks: usize = 525; // Exceeds single-page 512-pointer limit
    let dir_sectors: usize = (total_blocks * 4).div_ceil(512);
    let first_blk_off: usize = page_size + dir_sectors * 512;
    let data_start: usize = first_blk_off + total_blocks * page_size;
    let mut buf = vec![0u8; data_start];

    // Header: signature, page_size, and directory sector count at 0x10
    buf[0x00..0x04].copy_from_slice(&0x0004_53f9_u32.to_le_bytes());
    buf[0x10..0x14].copy_from_slice(&(dir_sectors as u32).to_le_bytes());
    buf[0x14..0x18].copy_from_slice(&(page_size as u32).to_le_bytes());
    buf[0x3c..0x3c + MINCOM_DGN_SIGNATURE.len()].copy_from_slice(MINCOM_DGN_SIGNATURE);

    // Populate directory pointers for all 525 index blocks
    for i in 0..total_blocks {
        let ptr_off = page_size + i * 4;
        let blk_off = first_blk_off + i * page_size;
        buf[ptr_off..ptr_off + 4].copy_from_slice(&(blk_off as u32).to_le_bytes());
    }

    let origin: [f64; 3] = [512_000.0, 9_800_000.0, 100.0];
    let mut records: Vec<(usize, usize)> = Vec::new();
    let mut push_rec = |data: &[u8], buf: &mut Vec<u8>| {
        let off = buf.len();
        buf.extend_from_slice(data);
        records.push((off, data.len()));
    };

    // Origin record (0x81)
    let mut origin_rec = vec![0u8; 0x5f + 24];
    origin_rec[0] = 0x81;
    origin_rec[0x5f..0x67].copy_from_slice(&origin[0].to_le_bytes());
    origin_rec[0x67..0x6f].copy_from_slice(&origin[1].to_le_bytes());
    origin_rec[0x6f..0x77].copy_from_slice(&origin[2].to_le_bytes());
    push_rec(&origin_rec, &mut buf);

    // Layer record (0x86): DEEP_LAYER (id = 7)
    let mut lrec = vec![b' '; 75];
    lrec[0] = 0x86;
    lrec[1..3].copy_from_slice(&7u16.to_le_bytes());
    lrec[3..13].copy_from_slice(b"DEEP_LAYER");
    push_rec(&lrec, &mut buf);

    // Single point geometry record on layer 7
    let mut grec = vec![0u8; 30 + 24 + 12];
    grec[0..2].copy_from_slice(&1u16.to_le_bytes());
    grec[2..4].copy_from_slice(&7u16.to_le_bytes());
    grec[20..24].copy_from_slice(&1u32.to_le_bytes());
    let xyz = 30 + 24;
    grec[xyz..xyz + 4].copy_from_slice(&12.5f32.to_le_bytes());
    grec[xyz + 4..xyz + 8].copy_from_slice(&(-4.0f32).to_le_bytes());
    grec[xyz + 8..xyz + 12].copy_from_slice(&2.25f32.to_le_bytes());
    push_rec(&grec, &mut buf);

    // Place all records in index block #520 (beyond the first 512 blocks)
    let target_blk = first_blk_off + 520 * page_size;
    buf[target_blk..target_blk + 4].copy_from_slice(&(records.len() as u32).to_le_bytes());
    for (i, &(off, len)) in records.iter().enumerate() {
        let e = target_blk + 8 + i * 16;
        buf[e..e + 4].copy_from_slice(&(off as u32).to_le_bytes());
        buf[e + 4..e + 8].copy_from_slice(&(len as u32).to_le_bytes());
    }

    let summary = inspect_dgn_bytes(&buf).unwrap();
    assert_eq!(summary.origin, origin);
    assert_eq!(summary.layers.len(), 1);
    assert_eq!(summary.layers[0].name, "DEEP_LAYER");
    assert_eq!(summary.layers[0].point_count, 1);

    let (raw, _report) = read_dgn_bytes(&buf, "multipage.dgn", &DgnReadOptions::default()).unwrap();
    assert_eq!(raw.points.len(), 1);
    assert!((raw.points.points[0].x - 512_012.5).abs() < 1e-6);
    assert!((raw.points.points[0].y - 9_799_996.0).abs() < 1e-6);
    assert!((raw.points.points[0].z - 102.25).abs() < 1e-6);
}

#[test]
fn read_dgn_preserves_per_entity_colors_for_points_lines_and_polygons() {
    let page_size: usize = 2048;
    let idx_block_off: usize = page_size * 2;
    let mut buf = vec![0u8; page_size * 3];

    buf[0x00..0x04].copy_from_slice(&0x0004_53f9_u32.to_le_bytes());
    buf[0x14..0x18].copy_from_slice(&(page_size as u32).to_le_bytes());
    buf[0x3c..0x3c + MINCOM_DGN_SIGNATURE.len()].copy_from_slice(MINCOM_DGN_SIGNATURE);
    buf[page_size..page_size + 4].copy_from_slice(&(idx_block_off as u32).to_le_bytes());

    let mut records: Vec<(usize, usize)> = Vec::new();
    let mut push_rec = |data: &[u8], buf: &mut Vec<u8>| {
        let off = buf.len();
        buf.extend_from_slice(data);
        records.push((off, data.len()));
    };

    // Origin + single layer "PIT_COLORS"
    let mut origin_rec = vec![0u8; 0x5f + 24];
    origin_rec[0] = 0x81;
    origin_rec[0x5f..0x67].copy_from_slice(&500_000.0_f64.to_le_bytes());
    origin_rec[0x67..0x6f].copy_from_slice(&9_800_000.0_f64.to_le_bytes());
    origin_rec[0x6f..0x77].copy_from_slice(&0.0_f64.to_le_bytes());
    push_rec(&origin_rec, &mut buf);

    let mut lrec = vec![b' '; 75];
    lrec[0] = 0x86;
    lrec[1..3].copy_from_slice(&0u16.to_le_bytes());
    lrec[3..13].copy_from_slice(b"PIT_COLORS");
    push_rec(&lrec, &mut buf);

    let make_styled_geom =
        |etype: u16, mask: u32, attr_payload: &[u8], pts: &[(f32, f32, f32)]| -> Vec<u8> {
            let bbox_len = 24usize;
            let xyz_off = 28 + attr_payload.len() + bbox_len;
            let mut r = vec![0u8; xyz_off + pts.len() * 12];
            r[0..2].copy_from_slice(&etype.to_le_bytes());
            r[2..4].copy_from_slice(&0u16.to_le_bytes());
            r[20..24].copy_from_slice(&(pts.len() as u32).to_le_bytes());
            r[24..28].copy_from_slice(&mask.to_le_bytes());
            r[28..28 + attr_payload.len()].copy_from_slice(attr_payload);
            for (i, &(x, y, z)) in pts.iter().enumerate() {
                r[xyz_off + i * 4..xyz_off + (i + 1) * 4].copy_from_slice(&x.to_le_bytes());
                r[xyz_off + (pts.len() + i) * 4..xyz_off + (pts.len() + i + 1) * 4]
                    .copy_from_slice(&y.to_le_bytes());
                r[xyz_off + (pts.len() * 2 + i) * 4..xyz_off + (pts.len() * 2 + i + 1) * 4]
                    .copy_from_slice(&z.to_le_bytes());
            }
            r
        };

    // 1. Point with bit 0 = color 15 (white/light) and bit 1 = symbol 1
    let mut pt_attr = Vec::new();
    pt_attr.extend_from_slice(&15u16.to_le_bytes());
    pt_attr.extend_from_slice(&1u16.to_le_bytes());
    push_rec(
        &make_styled_geom(1, 0x0020_0003, &pt_attr, &[(1.0, 2.0, 3.0)]),
        &mut buf,
    );

    // 2. Point with no color attribute (mask = 0) -> None
    push_rec(&make_styled_geom(1, 0, &[], &[(4.0, 5.0, 6.0)]), &mut buf);

    // 3. Line with bit 4 = color 2 (red) and bit 6 = style 1
    let mut line_red = Vec::new();
    line_red.extend_from_slice(&2u16.to_le_bytes());
    line_red.extend_from_slice(&1u16.to_le_bytes());
    push_rec(
        &make_styled_geom(
            2,
            0x0020_0050,
            &line_red,
            &[(0.0, 0.0, 10.0), (10.0, 0.0, 10.0)],
        ),
        &mut buf,
    );

    // 4. Line with bits 0..=4 set (bit 0=3, bit 1=0, bit 2=0.0f, bit 3=1.0f, bit 4=3 green)
    let mut line_green = Vec::new();
    line_green.extend_from_slice(&3u16.to_le_bytes());
    line_green.extend_from_slice(&0u16.to_le_bytes());
    line_green.extend_from_slice(&0.0f32.to_le_bytes());
    line_green.extend_from_slice(&1.0f32.to_le_bytes());
    line_green.extend_from_slice(&3u16.to_le_bytes());
    push_rec(
        &make_styled_geom(
            2,
            0x0020_001F,
            &line_green,
            &[(0.0, 10.0, 10.0), (10.0, 10.0, 10.0)],
        ),
        &mut buf,
    );

    // 5. Polygon with only bit 9 (fill color) = 476 (extended MineScape color ID > 255)
    let poly_ext = 476u16.to_le_bytes();
    push_rec(
        &make_styled_geom(
            3,
            0x0020_0200,
            &poly_ext,
            &[(0.0, 0.0, 5.0), (5.0, 0.0, 5.0), (5.0, 5.0, 5.0)],
        ),
        &mut buf,
    );

    buf[idx_block_off..idx_block_off + 4].copy_from_slice(&(records.len() as u32).to_le_bytes());
    for (i, &(off, len)) in records.iter().enumerate() {
        let e = idx_block_off + 8 + i * 16;
        buf[e..e + 4].copy_from_slice(&(off as u32).to_le_bytes());
        buf[e + 4..e + 8].copy_from_slice(&(len as u32).to_le_bytes());
    }

    let (raw, _rep) = read_dgn_bytes(&buf, "styled.dgn", &DgnReadOptions::default()).unwrap();
    assert_eq!(raw.points.len(), 2);
    assert_eq!(raw.point_colors.len(), 2);
    assert_eq!(raw.point_colors[0], mincom_dgn_color_to_rgba(15));
    assert_eq!(raw.point_colors[1], None);

    assert_eq!(raw.strings.polylines.len(), 3);
    assert_eq!(raw.polyline_styles.len(), 3);
    assert_eq!(
        raw.polyline_styles[0].as_ref().and_then(|s| s.color),
        mincom_dgn_color_to_rgba(2)
    );
    assert_eq!(
        raw.polyline_styles[1].as_ref().and_then(|s| s.color),
        mincom_dgn_color_to_rgba(3)
    );
    let poly_color = raw.polyline_styles[2].as_ref().and_then(|s| s.color);
    assert_eq!(poly_color, mincom_dgn_color_to_rgba(476));
    assert!(poly_color.is_some());
    assert_ne!(
        raw.polyline_styles[0].as_ref().and_then(|s| s.color),
        raw.polyline_styles[1].as_ref().and_then(|s| s.color)
    );
}

#[test]
fn dgn_byte_range_index_reads_single_layer_bit_exact() {
    let origin = [422_857.0, 9_693_835.0, 0.0];
    let bytes = build_synthetic_dgn(origin);

    let mut path = std::env::temp_dir();
    path.push("havex_dgn_byte_range_index_test.dgn");
    std::fs::write(&path, &bytes).unwrap();

    let index = havex_io::index_dgn_file(&path).unwrap();
    assert_eq!(index.origin, origin);
    assert_eq!(index.layers.len(), 2);

    let pit_a = index
        .layers
        .iter()
        .find(|l| l.summary.name == "PIT_A")
        .unwrap();
    assert_eq!(pit_a.records.len(), 4);
    assert!(pit_a.total_record_bytes > 0);

    let (raw_idx, _rep_idx) = havex_io::read_dgn_layer_from_index(
        &path,
        index.origin,
        &pit_a.summary.name,
        &pit_a.records,
    )
    .unwrap();
    let (raw_full, _rep_full) = read_dgn_bytes(
        &bytes,
        "synthetic.dgn",
        &DgnReadOptions {
            layer_filter: Some(vec!["PIT_A".to_string()]),
        },
    )
    .unwrap();

    assert_eq!(raw_idx.points.points, raw_full.points.points);
    assert_eq!(
        raw_idx.strings.polylines.len(),
        raw_full.strings.polylines.len()
    );
    for (a, b) in raw_idx
        .strings
        .polylines
        .iter()
        .zip(raw_full.strings.polylines.iter())
    {
        assert_eq!(a.vertices, b.vertices);
        assert_eq!(a.closed, b.closed);
    }
    assert_eq!(raw_idx.texts.len(), raw_full.texts.len());
    assert_eq!(raw_idx.texts[0].text, raw_full.texts[0].text);

    let _ = std::fs::remove_file(&path);
}

#[test]
fn inspect_and_read_relocated_directory_beyond_64k_and_past_midpoint() {
    let block_size: usize = 2048;
    let blk_before: usize = 0x1000;
    let dir_offset: usize = 0x1_8000; // 98,304 (> 65,536 and > half of total file length)
    let dir_sectors: usize = 4; // 2,048 bytes
    let blk_after: usize = dir_offset + dir_sectors * 512;
    let mut buf = vec![0u8; blk_after + block_size];

    // Header: relocated directory offset at 0x14 and sector count at 0x10
    buf[0x00..0x04].copy_from_slice(&0x0004_53f9_u32.to_le_bytes());
    buf[0x10..0x14].copy_from_slice(&(dir_sectors as u32).to_le_bytes());
    buf[0x14..0x18].copy_from_slice(&(dir_offset as u32).to_le_bytes());
    buf[0x3c..0x3c + MINCOM_DGN_SIGNATURE.len()].copy_from_slice(MINCOM_DGN_SIGNATURE);

    // Relocated directory pointer table referencing blocks both before and after `dir_offset`
    buf[dir_offset..dir_offset + 4].copy_from_slice(&(blk_before as u32).to_le_bytes());
    buf[dir_offset + 4..dir_offset + 8].copy_from_slice(&(blk_after as u32).to_le_bytes());

    let origin = [450_000.0_f64, 9_750_000.0, 50.0];
    let push_rec = |data: &[u8], buf: &mut Vec<u8>| -> (usize, usize) {
        let off = buf.len();
        buf.extend_from_slice(data);
        (off, data.len())
    };

    // Origin + layer record in `blk_before`
    let mut origin_rec = vec![0u8; 0x5f + 24];
    origin_rec[0] = 0x81;
    origin_rec[0x5f..0x67].copy_from_slice(&origin[0].to_le_bytes());
    origin_rec[0x67..0x6f].copy_from_slice(&origin[1].to_le_bytes());
    origin_rec[0x6f..0x77].copy_from_slice(&origin[2].to_le_bytes());
    let r_origin = push_rec(&origin_rec, &mut buf);

    let mut lrec = vec![b' '; 75];
    lrec[0] = 0x86;
    lrec[1..3].copy_from_slice(&3u16.to_le_bytes());
    lrec[3..12].copy_from_slice(b"RELOCATED");
    let r_layer = push_rec(&lrec, &mut buf);

    // Point record in `blk_after`
    let mut grec = vec![0u8; 30 + 24 + 12];
    grec[0..2].copy_from_slice(&1u16.to_le_bytes());
    grec[2..4].copy_from_slice(&3u16.to_le_bytes());
    grec[20..24].copy_from_slice(&1u32.to_le_bytes());
    let xyz = 30 + 24;
    grec[xyz..xyz + 4].copy_from_slice(&5.5f32.to_le_bytes());
    grec[xyz + 4..xyz + 8].copy_from_slice(&(-2.0f32).to_le_bytes());
    grec[xyz + 8..xyz + 12].copy_from_slice(&1.25f32.to_le_bytes());
    let r_geom = push_rec(&grec, &mut buf);

    for (i, &(off, len)) in [r_origin, r_layer].iter().enumerate() {
        let e = blk_before + 8 + i * 16;
        buf[e..e + 4].copy_from_slice(&(off as u32).to_le_bytes());
        buf[e + 4..e + 8].copy_from_slice(&(len as u32).to_le_bytes());
    }
    let e_after = blk_after + 8;
    buf[e_after..e_after + 4].copy_from_slice(&(r_geom.0 as u32).to_le_bytes());
    buf[e_after + 4..e_after + 8].copy_from_slice(&(r_geom.1 as u32).to_le_bytes());

    assert!(buf.len() < dir_offset * 2);

    let summary = inspect_dgn_bytes(&buf).unwrap();
    assert_eq!(summary.origin, origin);
    assert_eq!(summary.layers.len(), 1);
    assert_eq!(summary.layers[0].name, "RELOCATED");
    assert_eq!(summary.layers[0].point_count, 1);

    let (raw, _) = read_dgn_bytes(&buf, "relocated.dgn", &DgnReadOptions::default()).unwrap();
    assert_eq!(raw.points.len(), 1);
    assert!((raw.points.points[0].x - 450_005.5).abs() < 1e-6);
    assert!((raw.points.points[0].y - 9_749_998.0).abs() < 1e-6);
    assert!((raw.points.points[0].z - 51.25).abs() < 1e-6);

    // Invalid directory offsets (too small or beyond EOF) must still error
    for bad_off in [0u32, 256u32, buf.len() as u32] {
        let mut corrupt = buf.clone();
        corrupt[0x14..0x18].copy_from_slice(&bad_off.to_le_bytes());
        assert!(matches!(
            inspect_dgn_bytes(&corrupt),
            Err(IoError::InvalidDgn(_))
        ));
    }
}

#[test]
fn inspect_and_read_minescape_extended_dgn_utm() {
    let page_size: usize = 2048;
    let idx_block_off: usize = page_size * 2;
    let mut buf = vec![0u8; page_size * 3];

    // Header with MINESCAPE EXTENDED DGN signature
    buf[0x00..0x04].copy_from_slice(&0x0004_53f9_u32.to_le_bytes());
    buf[0x10..0x14].copy_from_slice(&1u32.to_le_bytes());
    buf[0x14..0x18].copy_from_slice(&(page_size as u32).to_le_bytes());
    buf[0x3c..0x3c + MINESCAPE_EXTENDED_DGN_SIGNATURE.len()]
        .copy_from_slice(MINESCAPE_EXTENDED_DGN_SIGNATURE);
    buf[page_size..page_size + 4].copy_from_slice(&(idx_block_off as u32).to_le_bytes());

    let origin = [422_857.0_f64, 9_693_835.0, 0.0];
    let mut records: Vec<(usize, usize)> = Vec::new();
    let mut push_rec = |data: &[u8], buf: &mut Vec<u8>| {
        let off = buf.len();
        buf.extend_from_slice(data);
        records.push((off, data.len()));
    };

    // Origin record (0x81)
    let mut origin_rec = vec![0u8; 0x5f + 24];
    origin_rec[0] = 0x81;
    origin_rec[0x5f..0x67].copy_from_slice(&origin[0].to_le_bytes());
    origin_rec[0x67..0x6f].copy_from_slice(&origin[1].to_le_bytes());
    origin_rec[0x6f..0x77].copy_from_slice(&origin[2].to_le_bytes());
    push_rec(&origin_rec, &mut buf);

    // Layer 0: 1_BLOCK_P814
    let mut lrec = vec![b' '; 75];
    lrec[0] = 0x86;
    lrec[1..3].copy_from_slice(&0u16.to_le_bytes());
    lrec[3..15].copy_from_slice(b"1_BLOCK_P814");
    push_rec(&lrec, &mut buf);

    // Extended polygon record: ext_attr_len = 300, u4 = 324, mask_off = 316, mask = 0x00200890
    // (bits 4, 7, 11 = 6B + bit 21 bbox = 24B => xyz_off = 316 + 4 + 30 = 350),
    // followed by 5 * 12B SoA XYZ + 5 * 28B trailing per-vertex attributes (total len = 550).
    let pts: &[(f32, f32, f32)] = &[
        (-100.0, -200.0, 12.5),
        (0.0, -200.0, 12.5),
        (0.0, -75.0, 12.5),
        (-100.0, -75.0, 12.5),
        (-100.0, -200.0, 12.5),
    ];
    let ext_attr_len: usize = 300;
    let u4: usize = 24 + ext_attr_len; // 324
    let mask_off: usize = u4 - 8; // 316
    let xyz_off: usize = mask_off + 4 + 30; // 350
    let mut ext_poly = vec![0u8; xyz_off + pts.len() * 40];
    ext_poly[0..2].copy_from_slice(&3u16.to_le_bytes()); // ETYPE_POLYGON
    ext_poly[2..4].copy_from_slice(&0u16.to_le_bytes()); // layer 0
    ext_poly[4..6].copy_from_slice(&(u4 as u16).to_le_bytes());
    ext_poly[20..22].copy_from_slice(&(pts.len() as u16).to_le_bytes());
    ext_poly[22..24].copy_from_slice(&(ext_attr_len as u16).to_le_bytes());
    ext_poly[24..32].copy_from_slice(b"P814_B25");
    ext_poly[32..56].fill(b' ');
    ext_poly[mask_off..mask_off + 4].copy_from_slice(&0x0020_0890_u32.to_le_bytes());
    // bit 4 (line color) = color index 3
    ext_poly[mask_off + 4..mask_off + 6].copy_from_slice(&3u16.to_le_bytes());
    for (i, &(x, y, z)) in pts.iter().enumerate() {
        ext_poly[xyz_off + i * 4..xyz_off + (i + 1) * 4].copy_from_slice(&x.to_le_bytes());
        ext_poly[xyz_off + (pts.len() + i) * 4..xyz_off + (pts.len() + i + 1) * 4]
            .copy_from_slice(&y.to_le_bytes());
        ext_poly[xyz_off + (pts.len() * 2 + i) * 4..xyz_off + (pts.len() * 2 + i + 1) * 4]
            .copy_from_slice(&z.to_le_bytes());
    }
    push_rec(&ext_poly, &mut buf);

    // Non-extended line record inside the same MINESCAPE EXTENDED DGN file (u22 = 0, u4 = 32)
    let line_pts: &[(f32, f32, f32)] = &[(10.0, 20.0, 5.0), (30.0, 40.0, 6.0)];
    let mut std_line = vec![0u8; 60 + line_pts.len() * 12];
    std_line[0..2].copy_from_slice(&2u16.to_le_bytes()); // ETYPE_LINES
    std_line[2..4].copy_from_slice(&0u16.to_le_bytes());
    std_line[4..6].copy_from_slice(&32u16.to_le_bytes());
    std_line[20..24].copy_from_slice(&(line_pts.len() as u32).to_le_bytes());
    for (i, &(x, y, z)) in line_pts.iter().enumerate() {
        std_line[60 + i * 4..60 + (i + 1) * 4].copy_from_slice(&x.to_le_bytes());
        std_line[60 + (line_pts.len() + i) * 4..60 + (line_pts.len() + i + 1) * 4]
            .copy_from_slice(&y.to_le_bytes());
        std_line[60 + (line_pts.len() * 2 + i) * 4..60 + (line_pts.len() * 2 + i + 1) * 4]
            .copy_from_slice(&z.to_le_bytes());
    }
    push_rec(&std_line, &mut buf);

    // Populate index block
    buf[idx_block_off..idx_block_off + 4].copy_from_slice(&(records.len() as u32).to_le_bytes());
    for (i, &(off, len)) in records.iter().enumerate() {
        let e = idx_block_off + 8 + i * 16;
        buf[e..e + 4].copy_from_slice(&(off as u32).to_le_bytes());
        buf[e + 4..e + 8].copy_from_slice(&(len as u32).to_le_bytes());
    }

    let summary = inspect_dgn_bytes(&buf).unwrap();
    assert_eq!(summary.origin, origin);
    assert_eq!(summary.layers.len(), 1);
    assert_eq!(summary.layers[0].name, "1_BLOCK_P814");
    assert_eq!(summary.layers[0].polygon_count, 1);
    assert_eq!(summary.layers[0].line_count, 1);

    let (raw, report) = read_dgn_bytes(&buf, "blocks.dgn", &DgnReadOptions::default()).unwrap();
    assert_eq!(report.malformed_rows, 0);
    assert_eq!(raw.strings.polylines.len(), 2);

    let poly = &raw.strings.polylines[0];
    assert!(poly.closed);
    assert_eq!(poly.string_id.as_deref(), Some("P814_B25"));
    assert_eq!(poly.vertices.len(), 5);
    assert!((poly.vertices[0].x - (origin[0] - 100.0)).abs() < 1e-6);
    assert!((poly.vertices[0].y - (origin[1] - 200.0)).abs() < 1e-6);
    assert!((poly.vertices[0].z - 12.5).abs() < 1e-6);
    assert_eq!(
        raw.polyline_styles[0].as_ref().and_then(|s| s.color),
        mincom_dgn_color_to_rgba(3)
    );

    let line = &raw.strings.polylines[1];
    assert!(!line.closed);
    assert_eq!(line.string_id, None);
    assert!((line.vertices[0].x - (origin[0] + 10.0)).abs() < 1e-6);
    assert!((line.vertices[1].z - 6.0).abs() < 1e-6);
}
