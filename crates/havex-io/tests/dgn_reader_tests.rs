#![allow(clippy::unwrap_used)]

use havex_io::{inspect_dgn_bytes, read_dgn_bytes, DgnReadOptions, IoError, MINCOM_DGN_SIGNATURE};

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
