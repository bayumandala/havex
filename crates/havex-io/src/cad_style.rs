pub use havex_domain::{AnnotationPlacement, CadFillPattern, CadMarkerStyle, ElementAnnotation};
use serde::{Deserialize, Serialize};

/// Line dash pattern preserved from CAD (`DXF` `TABLES -> LTYPE` or standard CAD linetype names).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineTypePattern {
    #[default]
    Solid,
    Dashed,
    Dotted,
    DashDot,
    DashDotDot,
    Center,
    /// Custom pattern parsed from DXF `LTYPE` group code `49` (`> 0` dash, `< 0` gap, `0` dot).
    Custom {
        name: String,
        elements_mm: Vec<f64>,
    },
}

impl LineTypePattern {
    /// Human-readable label for UI dropdowns and tooltips.
    pub fn display_label(&self) -> &str {
        match self {
            Self::Solid => "Solid",
            Self::Dashed => "Dashed",
            Self::Dotted => "Dotted",
            Self::DashDot => "Dash-Dot",
            Self::DashDotDot => "Dash-Dot-Dot",
            Self::Center => "Center",
            Self::Custom { name, .. } => name.as_str(),
        }
    }

    /// Classify a DXF linetype name and optional `LTYPE` code-`49` element sequence.
    pub fn from_dxf_ltype(name: &str, elements_mm: Option<&[f64]>) -> Self {
        let trimmed = name.trim();
        let upper = trimmed.to_ascii_uppercase();
        if upper.is_empty() || upper == "CONTINUOUS" || upper == "SOLID" || upper == "BYLAYER" {
            return Self::Solid;
        }

        if let Some(elems) = elements_mm {
            let clean: Vec<f64> = elems.iter().copied().filter(|v| v.is_finite()).collect();
            if clean.len() >= 2 && clean.iter().any(|&v| v < 0.0) {
                return Self::Custom {
                    name: trimmed.to_string(),
                    elements_mm: clean,
                };
            }
        }

        if upper.contains("DASHDOTDOT") || upper.contains("DIVIDE") || upper.contains("PHANTOM") {
            Self::DashDotDot
        } else if upper.contains("DASHDOT") {
            Self::DashDot
        } else if upper.contains("CENTER") {
            Self::Center
        } else if upper.contains("DOT") {
            Self::Dotted
        } else if upper.contains("DASH") || upper.contains("HIDDEN") {
            Self::Dashed
        } else {
            Self::Solid
        }
    }

    /// Encode this pattern into GPU shader dash parameters `[dash1_px, gap1_px, dash2_px, gap2_px]`.
    ///
    /// A `dash1_px <= 0.0` signals a solid line in `line.wgsl`.
    pub fn to_gpu_dash_params(&self, scale: f32) -> [f32; 4] {
        let s = if scale.is_finite() && scale > 0.0 {
            scale.clamp(0.25, 8.0)
        } else {
            1.0
        };
        match self {
            Self::Solid => [0.0, 0.0, 0.0, 0.0],
            Self::Dashed => [10.0 * s, 6.0 * s, 0.0, 0.0],
            Self::Dotted => [2.5 * s, 5.5 * s, 0.0, 0.0],
            Self::DashDot => [12.0 * s, 5.0 * s, 2.5 * s, 5.0 * s],
            Self::DashDotDot => [12.0 * s, 4.0 * s, 2.5 * s, 4.0 * s],
            Self::Center => [18.0 * s, 5.0 * s, 5.0 * s, 5.0 * s],
            Self::Custom { elements_mm, .. } => custom_elements_to_gpu_dash(elements_mm, s),
        }
    }
}

/// Convert DXF `LTYPE` code-49 dash/gap lengths into a normalized 2- or 4-segment screen-pixel cycle.
fn custom_elements_to_gpu_dash(elements_mm: &[f64], scale: f32) -> [f32; 4] {
    // Collect alternating (dash, gap) pairs in positive magnitudes; 0.0 represents a dot.
    let mut dashes: Vec<f32> = Vec::new();
    let mut gaps: Vec<f32> = Vec::new();
    for &e in elements_mm {
        if !e.is_finite() {
            continue;
        }
        if e < 0.0 {
            gaps.push((-e) as f32);
        } else {
            dashes.push(e as f32);
        }
    }
    if dashes.is_empty() || gaps.is_empty() {
        return [0.0, 0.0, 0.0, 0.0];
    }

    let max_val = dashes
        .iter()
        .chain(gaps.iter())
        .copied()
        .fold(0.0_f32, f32::max);
    if max_val <= 1e-6 {
        return [2.5 * scale, 5.5 * scale, 0.0, 0.0];
    }

    // Normalize longest stroke/gap to ~14 px so any DXF drawing unit (mm/m/inch) renders crisply.
    let px_per_unit = (14.0 / max_val) * scale;
    let to_px = |v: f32, is_dash: bool| -> f32 {
        let raw = v * px_per_unit;
        if is_dash {
            raw.clamp(2.0, 32.0)
        } else {
            raw.clamp(3.0, 24.0)
        }
    };

    let d1 = to_px(dashes[0], true);
    let g1 = to_px(gaps[0], false);
    if dashes.len() >= 2 && gaps.len() >= 2 {
        let d2 = to_px(dashes[1], true);
        let g2 = to_px(gaps[1], false);
        [d1, g1, d2, g2]
    } else {
        [d1, g1, 0.0, 0.0]
    }
}

/// Default CAD layer visual style parsed from DXF `TABLES -> LAYER`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CadLayerStyle {
    /// Resolved RGBA color (`0.0..=1.0`) from TrueColor (`420`) or ACI (`62`).
    pub color: Option<[f32; 4]>,
    /// Lineweight in millimeters from DXF group code `370` (`value / 100.0`).
    pub lineweight_mm: Option<f32>,
    /// Raw linetype name from DXF group code `6` (e.g. `"DASHED"`, `"CENTER"`).
    pub linetype_name: Option<String>,
    /// Resolved dash pattern for GPU rendering.
    pub linetype: LineTypePattern,
    /// `true` when the DXF layer had a negative ACI color (`62 < 0`) or frozen flag (`70 & 1`).
    pub is_off: bool,
}

/// Optional per-entity visual style override parsed from DXF `ENTITIES`.
///
/// Any `None` field inherits from its layer (`ByLayer`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CadEntityStyle {
    pub color: Option<[f32; 4]>,
    pub lineweight_mm: Option<f32>,
    pub linetype_name: Option<String>,
    pub linetype: Option<LineTypePattern>,
    /// DXF group code `48` (linetype scale multiplier).
    pub linetype_scale: Option<f32>,
    /// Optional polygon fill / hatch pattern (`Home › Edit › Fill Pattern`).
    #[serde(default)]
    pub fill_pattern: Option<CadFillPattern>,
    /// Optional element-attached annotation (e.g. contour elevation label).
    #[serde(default)]
    pub annotation: Option<ElementAnnotation>,
}

impl CadEntityStyle {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.color.is_none()
            && self.lineweight_mm.is_none()
            && self.linetype_name.is_none()
            && self.linetype.is_none()
            && self.linetype_scale.is_none()
            && self.fill_pattern.is_none()
            && self.annotation.is_none()
    }
}

/// Convert a DXF 24-bit TrueColor integer (group code `420`, `0x00RRGGBB`) to RGBA `[0..1]`.
pub fn truecolor_to_rgba(tc: i32) -> Option<[f32; 4]> {
    if tc < 0 {
        return None;
    }
    let u = tc as u32;
    let r = ((u >> 16) & 0xFF) as f32 / 255.0;
    let g = ((u >> 8) & 0xFF) as f32 / 255.0;
    let b = (u & 0xFF) as f32 / 255.0;
    Some([r, g, b, 1.0])
}

/// Convert a DXF lineweight enum value (group code `370`, in 1/100 mm) to millimeters.
///
/// Negative values (`-1` ByLayer, `-2` ByBlock, `-3` Default) return `None`.
pub fn dxf_lineweight_to_mm(code_370: i32) -> Option<f32> {
    if code_370 < 0 {
        None
    } else {
        Some((code_370 as f32) / 100.0)
    }
}

/// Map a CAD lineweight in millimeters (`0.00..=2.11 mm`) to crisp viewport pixel width (`1.25..=7.5 px`).
pub fn lineweight_mm_to_px(mm: f32) -> f32 {
    if !mm.is_finite() || mm <= 0.0 {
        return 1.25;
    }
    // 0.09 -> ~1.4, 0.25 -> ~1.9, 0.50 -> ~2.7, 1.00 -> ~4.2, 2.11 -> ~7.5
    (1.15 + mm * 3.0).clamp(1.25, 8.0)
}

/// Convert an AutoCAD Color Index (`1..=255`) to RGBA `[0..1]`.
///
/// Returns `None` for `0` (ByBlock), `256` (ByLayer), or out-of-range indices.
/// Callers parsing `LAYER` records should pass `aci.abs()` when `aci < 0`.
pub fn aci_to_rgba(aci: i32) -> Option<[f32; 4]> {
    if !(1..=255).contains(&aci) {
        return None;
    }
    let (r, g, b): (u8, u8, u8) = match aci {
        1 => (255, 0, 0),     // Red
        2 => (255, 255, 0),   // Yellow
        3 => (0, 255, 0),     // Green
        4 => (0, 255, 255),   // Cyan
        5 => (0, 0, 255),     // Blue
        6 => (255, 0, 255),   // Magenta
        7 => (235, 235, 235), // White/Light (visible on dark 3D viewport)
        8 => (128, 128, 128), // Dark gray
        9 => (192, 192, 192), // Light gray
        250 => (51, 51, 51),
        251 => (91, 91, 91),
        252 => (132, 132, 132),
        253 => (173, 173, 173),
        254 => (214, 214, 214),
        255 => (255, 255, 255),
        10..=249 => aci_chromatic_rgb(aci as u32),
        _ => return None,
    };
    Some([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0])
}

/// Compute standard AutoCAD chromatic RGB for ACI indices `10..=249`.
///
/// AutoCAD encodes 24 hues (10..249 in steps of 10), each with 5 brightness levels
/// (pairs 0/1, 2/3, 4/5, 6/7, 8/9) and 2 saturation variants (even = full, odd = pastel).
fn aci_chromatic_rgb(aci: u32) -> (u8, u8, u8) {
    let offset = aci - 10;
    let hue_idx = offset / 10; // 0..23
    let sub = offset % 10; // 0..9
    let value_idx = (sub / 2) as usize; // 0..4
    let is_pastel = (sub % 2) == 1;

    // Standard AutoCAD hue wheel starts at Red (0 deg) in 15-degree steps.
    let hue_deg = (hue_idx as f32) * 15.0;
    let v = [1.0_f32, 0.80, 0.60, 0.50, 0.30][value_idx];
    let s = if is_pastel { 0.50_f32 } else { 1.0_f32 };

    let c = v * s;
    let h_prime = hue_deg / 60.0;
    let x = c * (1.0 - ((h_prime % 2.0) - 1.0).abs());
    let (r1, g1, b1) = if h_prime < 1.0 {
        (c, x, 0.0)
    } else if h_prime < 2.0 {
        (x, c, 0.0)
    } else if h_prime < 3.0 {
        (0.0, c, x)
    } else if h_prime < 4.0 {
        (0.0, x, c)
    } else if h_prime < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let m = v - c;
    let to_u8 = |ch: f32| -> u8 { (ch.clamp(0.0, 1.0) * 255.0).round() as u8 };
    (to_u8(r1 + m), to_u8(g1 + m), to_u8(b1 + m))
}

/// Convert a Mincom/MineScape `.dgn` entity color index (`1..=65535`) to RGBA `[0..1]`.
///
/// Returns `None` for `0` (default / inherit layer color).
/// Indices `1..=15` follow the standard MineScape base palette (with foreground/white tuned
/// for visibility on a dark 3D viewport); `16..=255` use the AutoCAD chromatic/grayscale ramp;
/// indices `>= 256` use a deterministic golden-angle HSV color.
// shortcut: Mincom .dgn does not embed an RGB colour table (0x82 is zeroed); indices >= 16 use
// ACI/HSV fallback until an external MineScape colour table loader is added.
pub fn mincom_dgn_color_to_rgba(color_index: u16) -> Option<[f32; 4]> {
    if color_index == 0 {
        return None;
    }
    let rgb: (u8, u8, u8) = match color_index {
        1 => (235, 235, 235),  // Foreground / White on dark viewport (black on paper)
        2 => (255, 0, 0),      // Red (crest)
        3 => (0, 255, 0),      // Green (toe)
        4 => (60, 140, 255),   // Blue (lifted for dark viewport contrast)
        5 => (0, 255, 255),    // Cyan
        6 => (255, 0, 255),    // Magenta
        7 => (255, 255, 0),    // Yellow
        8 => (145, 145, 145),  // Gray
        9 => (192, 192, 192),  // Light gray
        10 => (205, 65, 65),   // Dark red
        11 => (0, 175, 0),     // Dark green
        12 => (85, 115, 235),  // Royal blue
        13 => (255, 165, 0),   // Orange
        14 => (180, 90, 255),  // Violet / Purple
        15 => (235, 235, 235), // White / Light (minor contours & survey points)
        16..=255 => return aci_to_rgba(i32::from(color_index)),
        _ => hsv_to_rgb_u8(((color_index as f32) * 137.508) % 360.0, 0.75, 0.90),
    };
    Some([
        rgb.0 as f32 / 255.0,
        rgb.1 as f32 / 255.0,
        rgb.2 as f32 / 255.0,
        1.0,
    ])
}

fn hsv_to_rgb_u8(hue_deg: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let h_prime = (hue_deg.rem_euclid(360.0)) / 60.0;
    let c = v * s;
    let x = c * (1.0 - ((h_prime % 2.0) - 1.0).abs());
    let (r1, g1, b1) = if h_prime < 1.0 {
        (c, x, 0.0)
    } else if h_prime < 2.0 {
        (x, c, 0.0)
    } else if h_prime < 3.0 {
        (0.0, c, x)
    } else if h_prime < 4.0 {
        (0.0, x, c)
    } else if h_prime < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let m = v - c;
    let to_u8 = |ch: f32| -> u8 { (ch.clamp(0.0, 1.0) * 255.0).round() as u8 };
    (to_u8(r1 + m), to_u8(g1 + m), to_u8(b1 + m))
}
