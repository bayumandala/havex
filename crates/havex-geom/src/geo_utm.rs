use crate::error::GeomError;
use serde::{Deserialize, Serialize};

const WGS84_A: f64 = 6_378_137.0;
const WGS84_F: f64 = 1.0 / 298.257_223_563;
const WGS84_E2: f64 = WGS84_F * (2.0 - WGS84_F);
const WGS84_EP2: f64 = WGS84_E2 / (1.0 - WGS84_E2);
const UTM_K0: f64 = 0.9996;

/// Benchmark control point pairing local map coordinates `(e_map, n_map)` with WGS84 GPS `(lat, lon)`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkPoint {
    pub e_map: f64,
    pub n_map: f64,
    pub lat: f64,
    pub lon: f64,
}

/// Fitted translation parameters `(dx_m, dy_m)` mapping WGS84 UTM coordinates to local mine map coordinates:
/// `E_map = E_utm(lat, lon) + dx_m`, `N_map = N_utm(lat, lon) + dy_m`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkFitResult {
    pub utm_zone: u8,
    pub hemisphere: char,
    pub dx_m: f64,
    pub dy_m: f64,
    pub max_residual_m: f64,
    pub control_points_count: usize,
}

/// Normalize UTM hemisphere character to uppercase `'N'` or `'S'`.
pub fn normalize_utm_hemisphere(hemisphere: char) -> Result<char, GeomError> {
    match hemisphere.to_ascii_uppercase() {
        'N' => Ok('N'),
        'S' => Ok('S'),
        other => Err(GeomError::InvalidParameter(format!(
            "UTM hemisphere must be 'N' or 'S', got '{other}'"
        ))),
    }
}

/// Return the WGS84 UTM EPSG code (`32601..=32660` for `'N'`, `32701..=32760` for `'S'`).
pub fn utm_epsg(zone: u8, hemisphere: char) -> Result<u32, GeomError> {
    if !(1..=60).contains(&zone) {
        return Err(GeomError::InvalidParameter(format!(
            "UTM zone must be in 1..=60, got {zone}"
        )));
    }
    let hemi = normalize_utm_hemisphere(hemisphere)?;
    let base = if hemi == 'S' { 32_700 } else { 32_600 };
    Ok(base + u32::from(zone))
}

/// Convert WGS84 `(lat, lon)` in decimal degrees to UTM `(easting, northing)` in meters (`f64`).
///
/// Implements the exact WGS84 Transverse Mercator series expansion matching
/// `havvr-desktop-havlabs/src/rainbow_contour/geo_calibration.py`.
pub fn latlon_to_utm(
    lat: f64,
    lon: f64,
    zone: u8,
    hemisphere: char,
) -> Result<(f64, f64), GeomError> {
    if !lat.is_finite() || !lon.is_finite() {
        return Err(GeomError::NonFiniteCoordinate(lon, lat, 0.0));
    }
    if !(-80.0..=84.0).contains(&lat) {
        return Err(GeomError::InvalidParameter(format!(
            "UTM latitude must be in [-80, 84], got {lat}"
        )));
    }
    if !(-180.0..=180.0).contains(&lon) {
        return Err(GeomError::InvalidParameter(format!(
            "UTM longitude must be in [-180, 180], got {lon}"
        )));
    }
    utm_epsg(zone, hemisphere)?;
    let hemi = normalize_utm_hemisphere(hemisphere)?;

    let phi = lat.to_radians();
    let lon0_deg = (f64::from(zone) - 1.0) * 6.0 - 180.0 + 3.0;
    let d_lon_deg = (lon - lon0_deg + 180.0).rem_euclid(360.0) - 180.0;
    let d_lon = d_lon_deg.to_radians();

    let sin_phi = phi.sin();
    let cos_phi = phi.cos();
    let tan_phi = phi.tan();

    let n_rad = WGS84_A / (1.0 - WGS84_E2 * sin_phi * sin_phi).sqrt();
    let t_val = tan_phi * tan_phi;
    let c_val = WGS84_EP2 * cos_phi * cos_phi;
    let a_val = cos_phi * d_lon;

    let e2 = WGS84_E2;
    let e4 = e2 * e2;
    let e6 = e4 * e2;
    let m_arc = WGS84_A
        * ((1.0 - e2 / 4.0 - 3.0 * e4 / 64.0 - 5.0 * e6 / 256.0) * phi
            - (3.0 * e2 / 8.0 + 3.0 * e4 / 32.0 + 45.0 * e6 / 1024.0) * (2.0 * phi).sin()
            + (15.0 * e4 / 256.0 + 45.0 * e6 / 1024.0) * (4.0 * phi).sin()
            - (35.0 * e6 / 3072.0) * (6.0 * phi).sin());

    let a2 = a_val * a_val;
    let a3 = a2 * a_val;
    let a4 = a2 * a2;
    let a5 = a4 * a_val;
    let a6 = a4 * a2;

    let easting = 500_000.0
        + UTM_K0
            * n_rad
            * (a_val
                + (1.0 - t_val + c_val) * a3 / 6.0
                + (5.0 - 18.0 * t_val + t_val * t_val + 72.0 * c_val - 58.0 * WGS84_EP2) * a5
                    / 120.0);

    let mut northing = UTM_K0
        * (m_arc
            + n_rad
                * tan_phi
                * (a2 / 2.0
                    + (5.0 - t_val + 9.0 * c_val + 4.0 * c_val * c_val) * a4 / 24.0
                    + (61.0 - 58.0 * t_val + t_val * t_val + 600.0 * c_val - 330.0 * WGS84_EP2)
                        * a6
                        / 720.0));

    if hemi == 'S' {
        northing += 10_000_000.0;
    }

    Ok((easting, northing))
}

/// Fit mean translation `(dx_m, dy_m)` and maximum horizontal residual from benchmark control points.
pub fn fit_translation_from_benchmarks(
    points: &[BenchmarkPoint],
    zone: u8,
    hemisphere: char,
) -> Result<BenchmarkFitResult, GeomError> {
    if points.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    let hemi = normalize_utm_hemisphere(hemisphere)?;
    utm_epsg(zone, hemi)?;

    let mut dxs = Vec::with_capacity(points.len());
    let mut dys = Vec::with_capacity(points.len());
    let mut sum_dx = 0.0;
    let mut sum_dy = 0.0;

    for pt in points {
        if !pt.e_map.is_finite() || !pt.n_map.is_finite() {
            return Err(GeomError::NonFiniteCoordinate(pt.e_map, pt.n_map, 0.0));
        }
        let (e_utm, n_utm) = latlon_to_utm(pt.lat, pt.lon, zone, hemi)?;
        let dx = pt.e_map - e_utm;
        let dy = pt.n_map - n_utm;
        dxs.push(dx);
        dys.push(dy);
        sum_dx += dx;
        sum_dy += dy;
    }

    let count = points.len() as f64;
    let dx_m = sum_dx / count;
    let dy_m = sum_dy / count;

    let mut max_residual_m = 0.0_f64;
    for (&dx_i, &dy_i) in dxs.iter().zip(dys.iter()) {
        let res = (dx_i - dx_m).hypot(dy_i - dy_m);
        if res > max_residual_m {
            max_residual_m = res;
        }
    }

    Ok(BenchmarkFitResult {
        utm_zone: zone,
        hemisphere: hemi,
        dx_m,
        dy_m,
        max_residual_m,
        control_points_count: points.len(),
    })
}
