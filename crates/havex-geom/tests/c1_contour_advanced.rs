#![allow(clippy::unwrap_used)]

use havex_geom::{
    build_cdt, compute_auto_contour_interval, extract_contours_advanced, AdvancedContourOptions,
    BoundaryPolygon, ContourDomain, ContourLevelSpec, ContourMode, ContourSmoothing, TinMesh, Vec2,
    Vec3, MAX_AUTO_CONTOUR_LEVELS,
};

fn build_sloped_plane_tin(ox: f64, oy: f64) -> TinMesh {
    // Plane z = (x - ox) over [0, 100] x [0, 100], so Z spans [0, 100] with vertical contour lines x = ox + z.
    let mut pts = Vec::new();
    for iy in 0..=10 {
        for ix in 0..=10 {
            let x = (ix as f64) * 10.0;
            let y = (iy as f64) * 10.0;
            pts.push(Vec3::new(ox + x, oy + y, x));
        }
    }
    build_cdt(&pts, &[], 1e-6).unwrap()
}

fn build_pyramid_tin(ox: f64, oy: f64) -> TinMesh {
    // 4-sided pyramid centered at (ox+50, oy+50) with peak z=50 and base z=0 on [0,100]^2.
    let pts = vec![
        Vec3::new(ox, oy, 0.0),
        Vec3::new(ox + 100.0, oy, 0.0),
        Vec3::new(ox + 100.0, oy + 100.0, 0.0),
        Vec3::new(ox, oy + 100.0, 0.0),
        Vec3::new(ox + 50.0, oy + 50.0, 50.0),
    ];
    build_cdt(&pts, &[], 1e-6).unwrap()
}

fn rect_poly(x0: f64, y0: f64, x1: f64, y1: f64) -> BoundaryPolygon {
    BoundaryPolygon {
        exterior: vec![
            Vec2::new(x0, y0),
            Vec2::new(x1, y0),
            Vec2::new(x1, y1),
            Vec2::new(x0, y1),
        ],
        holes: Vec::new(),
    }
}

#[test]
fn auto_interval_respects_max_levels_and_nice_step() {
    let iv = compute_auto_contour_interval(0.0, 100.0).unwrap();
    assert!((iv - 5.0).abs() < 1e-12, "expected 5.0 m, got {iv}");
    let count = ((100.0 - 0.0) / iv).floor() as usize + 1;
    assert!(count <= MAX_AUTO_CONTOUR_LEVELS);

    assert!(compute_auto_contour_interval(42.0, 42.0).is_none());
}

#[test]
fn intervals_and_annotation_frequency_mark_major_correctly() {
    let tin = build_sloped_plane_tin(0.0, 0.0);
    let res = extract_contours_advanced(
        &tin,
        &AdvancedContourOptions {
            mode: ContourMode::Intervals {
                interval: Some(10.0),
                annotation_frequency: 5,
            },
            z_min: Some(10.0),
            z_max: Some(90.0),
            ..Default::default()
        },
    )
    .unwrap();

    assert_eq!(res.effective_interval, Some(10.0));
    assert_eq!(res.levels.len(), 9); // 10, 20, ..., 90
    let majors: Vec<f64> = res
        .polylines
        .iter()
        .filter(|p| p.polyline.is_major)
        .map(|p| p.polyline.elevation)
        .collect();
    // k = 1..=9 -> only k = 5 (z = 50) is divisible by 5.
    assert_eq!(majors, vec![50.0]);
}

#[test]
fn custom_levels_preserve_labels_and_respect_limits() {
    let tin = build_sloped_plane_tin(0.0, 0.0);
    let res = extract_contours_advanced(
        &tin,
        &AdvancedContourOptions {
            mode: ContourMode::Levels(vec![
                ContourLevelSpec {
                    elevation: 25.0,
                    label: Some("RL25-Pit".to_string()),
                },
                ContourLevelSpec {
                    elevation: 60.0,
                    label: None,
                },
                ContourLevelSpec {
                    elevation: 95.0,
                    label: Some("OutOfLimit".to_string()),
                },
            ]),
            z_min: Some(20.0),
            z_max: Some(80.0),
            ..Default::default()
        },
    )
    .unwrap();

    assert_eq!(res.levels, vec![25.0, 60.0]);
    assert_eq!(res.polylines.len(), 2);
    assert!(res.polylines.iter().all(|p| p.polyline.is_major));
    assert_eq!(res.polylines[0].label.as_deref(), Some("RL25-Pit"));
    assert_eq!(res.polylines[1].label, None);
}

#[test]
fn domain_inclusive_exclusive_and_overlap_dedup() {
    let tin = build_sloped_plane_tin(0.0, 0.0);

    // Contour at z=50 is the vertical line x=50 from y=0 to y=100 (length 100 m).
    // Inclusive: [20, 80] x [10, 90] (length 80 m) union [20, 80] x [50, 95] (overlap [50,90] must NOT double-count -> union y in [10, 95], length 85 m).
    // Exclusive: [30, 70] x [40, 60] (punches a 20 m hole -> remaining length = 85 - 20 = 65 m).
    let domain = ContourDomain {
        inclusive: vec![
            rect_poly(20.0, 10.0, 80.0, 90.0),
            rect_poly(20.0, 50.0, 80.0, 95.0),
        ],
        exclusive: vec![rect_poly(30.0, 40.0, 70.0, 60.0)],
    };

    let res = extract_contours_advanced(
        &tin,
        &AdvancedContourOptions {
            mode: ContourMode::Levels(vec![ContourLevelSpec {
                elevation: 50.0,
                label: None,
            }]),
            domain,
            ..Default::default()
        },
    )
    .unwrap();

    let total_len: f64 = res.polylines.iter().map(|p| p.polyline.length_2d()).sum();
    assert!(
        (total_len - 65.0).abs() < 1e-6,
        "expected clipped length 65.0 m, got {total_len}"
    );
}

#[test]
fn domain_exclusive_only_and_closed_contour_clip_opens_cleanly() {
    let tin = build_pyramid_tin(0.0, 0.0);
    // At z=25, the pyramid contour is a closed square [25, 75] x [25, 75], perimeter = 200 m.
    // Exclude x in [50, 100], y in [0, 100] -> keeps left half: perimeter = 50 (left) + 25 (bottom) + 25 (top) = 100 m, open!
    let domain = ContourDomain {
        inclusive: Vec::new(),
        exclusive: vec![rect_poly(50.0, 0.0, 100.0, 100.0)],
    };

    let res = extract_contours_advanced(
        &tin,
        &AdvancedContourOptions {
            mode: ContourMode::Levels(vec![ContourLevelSpec {
                elevation: 25.0,
                label: None,
            }]),
            domain,
            ..Default::default()
        },
    )
    .unwrap();

    assert_eq!(res.polylines.len(), 1);
    assert!(!res.polylines[0].polyline.is_closed);
    let len = res.polylines[0].polyline.length_2d();
    assert!(
        (len - 100.0).abs() < 1e-6,
        "expected open clipped contour length 100.0 m, got {len}"
    );
}

#[test]
fn smoothing_and_utm_translation_invariance() {
    let ox = 524_300.0;
    let oy = 9_812_450.0;
    let tin_local = build_pyramid_tin(0.0, 0.0);
    let tin_utm = build_pyramid_tin(ox, oy);

    let opts_local = AdvancedContourOptions {
        mode: ContourMode::Levels(vec![ContourLevelSpec {
            elevation: 25.0,
            label: None,
        }]),
        domain: ContourDomain {
            inclusive: vec![rect_poly(0.0, 0.0, 60.0, 100.0)],
            exclusive: Vec::new(),
        },
        smoothing: ContourSmoothing::Default,
        ..Default::default()
    };
    let opts_utm = AdvancedContourOptions {
        mode: ContourMode::Levels(vec![ContourLevelSpec {
            elevation: 25.0,
            label: None,
        }]),
        domain: ContourDomain {
            inclusive: vec![rect_poly(ox, oy, ox + 60.0, oy + 100.0)],
            exclusive: Vec::new(),
        },
        smoothing: ContourSmoothing::Default,
        ..Default::default()
    };

    let res_local = extract_contours_advanced(&tin_local, &opts_local).unwrap();
    let res_utm = extract_contours_advanced(&tin_utm, &opts_utm).unwrap();

    assert_eq!(res_local.polylines.len(), res_utm.polylines.len());
    for p in &res_utm.polylines {
        for v in &p.polyline.points {
            assert!((v.z - 25.0).abs() < 1e-12);
        }
    }
    let len_local: f64 = res_local
        .polylines
        .iter()
        .map(|p| p.polyline.length_2d())
        .sum();
    let len_utm: f64 = res_utm
        .polylines
        .iter()
        .map(|p| p.polyline.length_2d())
        .sum();
    assert!(
        (len_local - len_utm).abs() < 1e-6,
        "UTM invariance mismatch: local={len_local}, utm={len_utm}"
    );
}
