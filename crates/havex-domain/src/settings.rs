use serde::{Deserialize, Serialize};

/// Exact international foot in meters.
pub const METERS_PER_FOOT: f64 = 0.3048;
/// Exact square meters per square foot (`0.3048^2`).
pub const SQ_METERS_PER_SQ_FOOT: f64 = METERS_PER_FOOT * METERS_PER_FOOT;
/// Exact square meters per international acre (`43560 ft^2`).
pub const SQ_METERS_PER_ACRE: f64 = 43_560.0 * SQ_METERS_PER_SQ_FOOT;
/// Exact square meters per hectare.
pub const SQ_METERS_PER_HECTARE: f64 = 10_000.0;
/// Exact cubic meters per cubic yard (`(3 * 0.3048)^3`).
pub const CUBIC_METERS_PER_CUBIC_YARD: f64 = 0.9144 * 0.9144 * 0.9144;
/// Exact metric tons per US short ton (`2000 lb * 0.45359237 kg/lb / 1000`).
pub const METRIC_TONS_PER_SHORT_TON: f64 = 0.907_184_74;

/// Display & calculation length unit (canonical engine storage is always `f64` meters).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LengthUnit {
    #[default]
    Meter,
    Millimeter,
    Foot,
}

impl LengthUnit {
    pub const ALL: [Self; 3] = [Self::Meter, Self::Millimeter, Self::Foot];

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Meter => "m",
            Self::Millimeter => "mm",
            Self::Foot => "ft",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Meter => "Meter (m)",
            Self::Millimeter => "Millimeter (mm)",
            Self::Foot => "Foot (ft)",
        }
    }

    pub fn from_meters(self, meters: f64) -> f64 {
        match self {
            Self::Meter => meters,
            Self::Millimeter => meters * 1000.0,
            Self::Foot => meters / METERS_PER_FOOT,
        }
    }

    pub fn to_meters(self, value: f64) -> f64 {
        match self {
            Self::Meter => value,
            Self::Millimeter => value * 0.001,
            Self::Foot => value * METERS_PER_FOOT,
        }
    }
}

/// Display & report area unit (canonical engine storage is always `f64` square meters).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AreaUnit {
    #[default]
    SquareMeter,
    Hectare,
    SquareFoot,
    Acre,
}

impl AreaUnit {
    pub const ALL: [Self; 4] = [
        Self::SquareMeter,
        Self::Hectare,
        Self::SquareFoot,
        Self::Acre,
    ];

    pub fn symbol(self) -> &'static str {
        match self {
            Self::SquareMeter => "m²",
            Self::Hectare => "ha",
            Self::SquareFoot => "ft²",
            Self::Acre => "ac",
        }
    }

    pub fn csv_suffix(self) -> &'static str {
        match self {
            Self::SquareMeter => "m2",
            Self::Hectare => "ha",
            Self::SquareFoot => "ft2",
            Self::Acre => "ac",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SquareMeter => "Square Meter (m²)",
            Self::Hectare => "Hectare (ha)",
            Self::SquareFoot => "Square Foot (ft²)",
            Self::Acre => "Acre (ac)",
        }
    }

    pub fn from_m2(self, m2: f64) -> f64 {
        match self {
            Self::SquareMeter => m2,
            Self::Hectare => m2 / SQ_METERS_PER_HECTARE,
            Self::SquareFoot => m2 / SQ_METERS_PER_SQ_FOOT,
            Self::Acre => m2 / SQ_METERS_PER_ACRE,
        }
    }
}

/// Display & report volume unit (canonical engine storage is always `f64` BCM / m³).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum VolumeUnit {
    #[default]
    Bcm,
    CubicMeter,
    Bcy,
}

impl VolumeUnit {
    pub const ALL: [Self; 3] = [Self::Bcm, Self::CubicMeter, Self::Bcy];

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Bcm => "BCM",
            Self::CubicMeter => "m³",
            Self::Bcy => "BCY",
        }
    }

    pub fn csv_suffix(self) -> &'static str {
        match self {
            Self::Bcm => "bcm",
            Self::CubicMeter => "m3",
            Self::Bcy => "bcy",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Bcm => "Bank Cubic Meter (BCM)",
            Self::CubicMeter => "Cubic Meter (m³)",
            Self::Bcy => "Bank Cubic Yard (BCY)",
        }
    }

    pub fn from_bcm(self, bcm: f64) -> f64 {
        match self {
            Self::Bcm | Self::CubicMeter => bcm,
            Self::Bcy => bcm / CUBIC_METERS_PER_CUBIC_YARD,
        }
    }
}

/// Display & report coal mass unit (canonical engine storage is always `f64` metric tons).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MassUnit {
    #[default]
    MetricTon,
    Kiloton,
    ShortTon,
}

impl MassUnit {
    pub const ALL: [Self; 3] = [Self::MetricTon, Self::Kiloton, Self::ShortTon];

    pub fn symbol(self) -> &'static str {
        match self {
            Self::MetricTon => "ton",
            Self::Kiloton => "kt",
            Self::ShortTon => "ST",
        }
    }

    pub fn csv_suffix(self) -> &'static str {
        match self {
            Self::MetricTon => "mt",
            Self::Kiloton => "kt",
            Self::ShortTon => "st",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MetricTon => "Metric Ton (ton)",
            Self::Kiloton => "Kiloton (kt)",
            Self::ShortTon => "US Short Ton (ST)",
        }
    }

    pub fn from_metric_tons(self, mt: f64) -> f64 {
        match self {
            Self::MetricTon => mt,
            Self::Kiloton => mt * 0.001,
            Self::ShortTon => mt / METRIC_TONS_PER_SHORT_TON,
        }
    }
}

/// Display format for slope / grade in Status Bar and Measure 3D.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SlopeFormat {
    #[default]
    Degrees,
    Percent,
    Ratio,
}

impl SlopeFormat {
    pub const ALL: [Self; 3] = [Self::Degrees, Self::Percent, Self::Ratio];

    pub fn label(self) -> &'static str {
        match self {
            Self::Degrees => "Degrees (°)",
            Self::Percent => "Percent (%)",
            Self::Ratio => "Ratio (1:N)",
        }
    }
}

/// Coordinate axis label convention in UI status bar and readouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AxisLabelConvention {
    #[default]
    EastNorthRl,
    EastNorthZ,
    Xyz,
}

impl AxisLabelConvention {
    pub const ALL: [Self; 3] = [Self::EastNorthRl, Self::EastNorthZ, Self::Xyz];

    pub fn labels(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::EastNorthRl => ("E", "N", "RL"),
            Self::EastNorthZ => ("E", "N", "Z"),
            Self::Xyz => ("X", "Y", "Z"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::EastNorthRl => "E / N / RL",
            Self::EastNorthZ => "E / N / Z",
            Self::Xyz => "X / Y / Z",
        }
    }
}

/// CSV column delimiter for exported reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CsvDelimiter {
    #[default]
    Comma,
    Semicolon,
}

impl CsvDelimiter {
    pub const ALL: [Self; 2] = [Self::Comma, Self::Semicolon];

    pub fn as_char(self) -> char {
        match self {
            Self::Comma => ',',
            Self::Semicolon => ';',
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Comma => "Comma (,)",
            Self::Semicolon => "Semicolon (;)",
        }
    }
}

/// Default DXF entity representation when exporting elevation contours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DefaultContourDxfMode {
    #[default]
    LwPolyline,
    Polyline3D,
}

impl DefaultContourDxfMode {
    pub const ALL: [Self; 2] = [Self::LwPolyline, Self::Polyline3D];

    pub fn label(self) -> &'static str {
        match self {
            Self::LwPolyline => "LWPOLYLINE (2D + Elev 38)",
            Self::Polyline3D => "3D POLYLINE (R12)",
        }
    }
}

/// Default DXF coordinate mode when exporting cross-sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DefaultSectionDxfMode {
    #[default]
    Sheet2D,
    Utm3D,
}

impl DefaultSectionDxfMode {
    pub const ALL: [Self; 2] = [Self::Sheet2D, Self::Utm3D];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sheet2D => "2D Sheet (Chainage / RL)",
            Self::Utm3D => "3D UTM Coordinates",
        }
    }
}

/// Project identification & spatial origin policy stored in `project.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ProjectInfoSettings {
    #[serde(default)]
    pub site_name: String,
    #[serde(default)]
    pub description: String,
    /// When `true`, preserve the user-specified `Project::project_origin` instead of auto-computing.
    #[serde(default)]
    pub lock_project_origin: bool,
}

/// Unit system and numeric display formatting preferences persisted per project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitSettings {
    #[serde(default)]
    pub length: LengthUnit,
    #[serde(default)]
    pub area: AreaUnit,
    #[serde(default)]
    pub volume: VolumeUnit,
    #[serde(default)]
    pub mass: MassUnit,
    #[serde(default)]
    pub slope: SlopeFormat,
    #[serde(default)]
    pub axis_labels: AxisLabelConvention,
    /// Decimal places for coordinates, elevations, and distances (`0..=6`).
    #[serde(default = "default_coord_decimals")]
    pub coord_decimals: u8,
    /// Decimal places for area, volume, and mass (`0..=4`).
    #[serde(default = "default_metric_decimals")]
    pub metric_decimals: u8,
    /// Decimal places for Stripping Ratio (`0..=4`).
    #[serde(default = "default_sr_decimals")]
    pub sr_decimals: u8,
}

fn default_coord_decimals() -> u8 {
    3
}

fn default_metric_decimals() -> u8 {
    2
}

fn default_sr_decimals() -> u8 {
    2
}

impl Default for UnitSettings {
    fn default() -> Self {
        Self::metric_si()
    }
}

impl UnitSettings {
    /// Standard open-pit metric preset (`m`, `m²`, `BCM`, `ton`, `°`, `E/N/RL`).
    pub fn metric_si() -> Self {
        Self {
            length: LengthUnit::Meter,
            area: AreaUnit::SquareMeter,
            volume: VolumeUnit::Bcm,
            mass: MassUnit::MetricTon,
            slope: SlopeFormat::Degrees,
            axis_labels: AxisLabelConvention::EastNorthRl,
            coord_decimals: 3,
            metric_decimals: 2,
            sr_decimals: 2,
        }
    }

    /// US imperial mining preset (`ft`, `ac`, `BCY`, `ST`, `°`, `E/N/Z`).
    pub fn imperial_us() -> Self {
        Self {
            length: LengthUnit::Foot,
            area: AreaUnit::Acre,
            volume: VolumeUnit::Bcy,
            mass: MassUnit::ShortTon,
            slope: SlopeFormat::Degrees,
            axis_labels: AxisLabelConvention::EastNorthZ,
            coord_decimals: 3,
            metric_decimals: 2,
            sr_decimals: 2,
        }
    }

    pub fn sanitized(&self) -> Self {
        let mut out = self.clone();
        out.coord_decimals = out.coord_decimals.min(6);
        out.metric_decimals = out.metric_decimals.min(4);
        out.sr_decimals = out.sr_decimals.min(4);
        out
    }

    pub fn coord_prec(&self) -> usize {
        self.coord_decimals.min(6) as usize
    }

    pub fn metric_prec(&self) -> usize {
        self.metric_decimals.min(4) as usize
    }

    pub fn sr_prec(&self) -> usize {
        self.sr_decimals.min(4) as usize
    }

    pub fn length_from_m(&self, meters: f64) -> f64 {
        self.length.from_meters(meters)
    }

    pub fn length_to_m(&self, value: f64) -> f64 {
        self.length.to_meters(value)
    }

    pub fn area_from_m2(&self, m2: f64) -> f64 {
        self.area.from_m2(m2)
    }

    pub fn volume_from_bcm(&self, bcm: f64) -> f64 {
        self.volume.from_bcm(bcm)
    }

    pub fn mass_from_mt(&self, mt: f64) -> f64 {
        self.mass.from_metric_tons(mt)
    }

    /// Convert Stripping Ratio from canonical `BCM / metric ton` into `volume_unit / mass_unit`.
    pub fn sr_from_bcm_per_mt(&self, sr_bcm_per_mt: f64) -> f64 {
        let vol_factor = self.volume.from_bcm(1.0);
        let mass_factor = self.mass.from_metric_tons(1.0);
        if mass_factor > 0.0 {
            sr_bcm_per_mt * (vol_factor / mass_factor)
        } else {
            sr_bcm_per_mt
        }
    }

    pub fn sr_unit_label(&self) -> String {
        format!("{}/{}", self.volume.symbol(), self.mass.symbol())
    }

    pub fn format_length_value(&self, meters: f64) -> String {
        let v = self.length_from_m(meters);
        let p = self.coord_prec();
        format!("{v:.p$}")
    }

    pub fn format_length(&self, meters: f64) -> String {
        let v = self.length_from_m(meters);
        let p = self.coord_prec();
        format!("{v:.p$} {}", self.length.symbol())
    }

    pub fn format_length_signed(&self, meters: f64) -> String {
        let v = self.length_from_m(meters);
        let p = self.coord_prec();
        format!("{v:+.p$} {}", self.length.symbol())
    }

    pub fn format_area(&self, m2: f64) -> String {
        let v = self.area_from_m2(m2);
        let p = self.metric_prec();
        format!("{v:.p$} {}", self.area.symbol())
    }

    pub fn format_volume(&self, bcm: f64) -> String {
        let v = self.volume_from_bcm(bcm);
        let p = self.metric_prec();
        format!("{v:.p$} {}", self.volume.symbol())
    }

    pub fn format_volume_signed(&self, bcm: f64) -> String {
        let v = self.volume_from_bcm(bcm);
        let p = self.metric_prec();
        format!("{v:+.p$} {}", self.volume.symbol())
    }

    pub fn format_mass(&self, mt: f64) -> String {
        let v = self.mass_from_mt(mt);
        let p = self.metric_prec();
        format!("{v:.p$} {}", self.mass.symbol())
    }

    /// Format Stripping Ratio value without unit suffix (`"N/A"` when `None` or non-finite).
    pub fn format_sr_value(&self, sr_bcm_per_mt: Option<f64>) -> String {
        match sr_bcm_per_mt {
            Some(v) if v.is_finite() => {
                let converted = self.sr_from_bcm_per_mt(v);
                let p = self.sr_prec();
                format!("{converted:.p$}")
            }
            _ => "N/A".to_string(),
        }
    }

    /// Format Stripping Ratio with unit suffix (`"N/A"` without suffix when `None`).
    pub fn format_sr(&self, sr_bcm_per_mt: Option<f64>) -> String {
        match sr_bcm_per_mt {
            Some(v) if v.is_finite() => {
                let converted = self.sr_from_bcm_per_mt(v);
                let p = self.sr_prec();
                format!("{converted:.p$} {}", self.sr_unit_label())
            }
            _ => "N/A".to_string(),
        }
    }

    /// Format slope angle (canonical input in degrees) according to [`SlopeFormat`].
    pub fn format_slope_deg(&self, slope_deg: f64) -> String {
        if !slope_deg.is_finite() {
            return "N/A".to_string();
        }
        match self.slope {
            SlopeFormat::Degrees => format!("{slope_deg:.1}°"),
            SlopeFormat::Percent => {
                if slope_deg.abs() >= 89.95 {
                    "Vertical".to_string()
                } else {
                    let pct = slope_deg.to_radians().tan() * 100.0;
                    format!("{pct:.1}%")
                }
            }
            SlopeFormat::Ratio => {
                let abs_deg = slope_deg.abs();
                if abs_deg < 0.05 {
                    "Flat".to_string()
                } else if abs_deg >= 89.95 {
                    "Vertical".to_string()
                } else {
                    let run = 1.0 / abs_deg.to_radians().tan();
                    if slope_deg < 0.0 {
                        format!("-1:{run:.2}")
                    } else {
                        format!("1:{run:.2}")
                    }
                }
            }
        }
    }
}

/// Default engineering parameters applied to new calculations and overlays within the project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MiningDefaults {
    /// Default coal specific gravity (`t/m³`).
    #[serde(default = "default_coal_sg")]
    pub coal_sg: f64,
    /// Default coal recovery factor (`0.0 < r <= 1.0`).
    #[serde(default = "default_coal_recovery")]
    pub coal_recovery: f64,
    /// Default coal cut-off thickness in canonical meters.
    #[serde(default = "default_coal_cot_m")]
    pub coal_cot_m: f64,
    /// Default overdig / underdig vertical tolerance `±τ` in canonical meters.
    #[serde(default = "default_overdig_tolerance_m")]
    pub overdig_tolerance_m: f64,
    /// Default minor contour interval in canonical meters.
    #[serde(default = "default_contour_minor_m")]
    pub contour_minor_interval_m: f64,
    /// Default major contour interval in canonical meters.
    #[serde(default = "default_contour_major_m")]
    pub contour_major_interval_m: f64,
    /// Default 2D cross-section vertical exaggeration.
    #[serde(default = "default_section_ve")]
    pub section_ve: f64,
}

fn default_coal_sg() -> f64 {
    1.30
}

fn default_coal_recovery() -> f64 {
    1.0
}

fn default_coal_cot_m() -> f64 {
    0.30
}

fn default_overdig_tolerance_m() -> f64 {
    0.15
}

fn default_contour_minor_m() -> f64 {
    1.0
}

fn default_contour_major_m() -> f64 {
    5.0
}

fn default_section_ve() -> f64 {
    1.0
}

impl Default for MiningDefaults {
    fn default() -> Self {
        Self {
            coal_sg: default_coal_sg(),
            coal_recovery: default_coal_recovery(),
            coal_cot_m: default_coal_cot_m(),
            overdig_tolerance_m: default_overdig_tolerance_m(),
            contour_minor_interval_m: default_contour_minor_m(),
            contour_major_interval_m: default_contour_major_m(),
            section_ve: default_section_ve(),
        }
    }
}

impl MiningDefaults {
    pub fn sanitized(&self) -> Self {
        let coal_sg = if self.coal_sg.is_finite() && self.coal_sg > 0.0 {
            self.coal_sg.clamp(0.1, 10.0)
        } else {
            default_coal_sg()
        };
        let coal_recovery = if self.coal_recovery.is_finite() && self.coal_recovery > 0.0 {
            self.coal_recovery.clamp(0.01, 1.0)
        } else {
            default_coal_recovery()
        };
        let coal_cot_m = if self.coal_cot_m.is_finite() && self.coal_cot_m >= 0.0 {
            self.coal_cot_m.min(100.0)
        } else {
            default_coal_cot_m()
        };
        let overdig_tolerance_m =
            if self.overdig_tolerance_m.is_finite() && self.overdig_tolerance_m >= 0.0 {
                self.overdig_tolerance_m.min(100.0)
            } else {
                default_overdig_tolerance_m()
            };
        let contour_minor_interval_m =
            if self.contour_minor_interval_m.is_finite() && self.contour_minor_interval_m > 0.0 {
                self.contour_minor_interval_m.clamp(0.01, 1000.0)
            } else {
                default_contour_minor_m()
            };
        let contour_major_interval_m = if self.contour_major_interval_m.is_finite()
            && self.contour_major_interval_m >= contour_minor_interval_m
        {
            self.contour_major_interval_m.min(10_000.0)
        } else {
            (contour_minor_interval_m * 5.0).min(10_000.0)
        };
        let section_ve = if self.section_ve.is_finite() && self.section_ve > 0.0 {
            self.section_ve.clamp(0.1, 50.0)
        } else {
            default_section_ve()
        };

        Self {
            coal_sg,
            coal_recovery,
            coal_cot_m,
            overdig_tolerance_m,
            contour_minor_interval_m,
            contour_major_interval_m,
            section_ve,
        }
    }
}

/// Export formatting conventions persisted per project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportConventions {
    #[serde(default)]
    pub csv_delimiter: CsvDelimiter,
    /// Decimal places for numeric values in CSV exports (`0..=6`, default `3`).
    #[serde(default = "default_csv_decimals")]
    pub csv_decimals: u8,
    #[serde(default)]
    pub dxf_contour_mode: DefaultContourDxfMode,
    #[serde(default)]
    pub dxf_section_mode: DefaultSectionDxfMode,
    /// Decimal places for DXF coordinate output (`6..=9`, enforced `>= 6` per PRD 6.3 / `DEC-005`).
    #[serde(default = "default_dxf_decimals")]
    pub dxf_decimals: u8,
}

fn default_csv_decimals() -> u8 {
    3
}

fn default_dxf_decimals() -> u8 {
    6
}

impl Default for ExportConventions {
    fn default() -> Self {
        Self {
            csv_delimiter: CsvDelimiter::Comma,
            csv_decimals: default_csv_decimals(),
            dxf_contour_mode: DefaultContourDxfMode::LwPolyline,
            dxf_section_mode: DefaultSectionDxfMode::Sheet2D,
            dxf_decimals: default_dxf_decimals(),
        }
    }
}

impl ExportConventions {
    pub fn sanitized(&self) -> Self {
        Self {
            csv_delimiter: self.csv_delimiter,
            csv_decimals: self.csv_decimals.min(6),
            dxf_contour_mode: self.dxf_contour_mode,
            dxf_section_mode: self.dxf_section_mode,
            dxf_decimals: self.dxf_decimals.clamp(6, 9),
        }
    }
}

/// Default RAM budget (MB) for keeping recently hidden Cold-backed surface layers Warm
/// before evicting the oldest hidden surfaces back to Cold.
pub const DEFAULT_SURFACE_WARM_CACHE_BUDGET_MB: u32 = 256;

fn default_surface_warm_cache_budget_mb() -> u32 {
    DEFAULT_SURFACE_WARM_CACHE_BUDGET_MB
}

/// 3D viewport camera projection mode persisted per project in `project.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ViewportProjection {
    /// Standard 3D perspective projection (default).
    #[default]
    Perspective,
    /// Parallel orthographic projection (no perspective distortion; CAD/Minescape style).
    Orthographic,
}

impl ViewportProjection {
    pub fn label(self) -> &'static str {
        match self {
            Self::Perspective => "Perspective (3D)",
            Self::Orthographic => "Orthographic (Parallel)",
        }
    }
}

/// 3D viewport background color preset persisted per project in `project.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ViewportBackground {
    /// Current default dark slate background.
    #[default]
    Default,
    /// Pure black background (`#000000`).
    Black,
    /// Pure white background (`#FFFFFF`).
    White,
    /// Deep CAD/MineScape blue background (`#004178`, `rgb(0, 65, 120)`).
    Blue,
}

impl ViewportBackground {
    pub const ALL: [Self; 4] = [Self::Default, Self::Black, Self::White, Self::Blue];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Black => "Black",
            Self::White => "White",
            Self::Blue => "Blue",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Default => Self::Black,
            Self::Black => Self::White,
            Self::White => Self::Blue,
            Self::Blue => Self::Default,
        }
    }

    /// Linear RGBA clear color for `wgpu::TextureFormat::Rgba8UnormSrgb` targets.
    pub fn clear_color_linear(self) -> [f64; 4] {
        match self {
            Self::Default => [0.08, 0.10, 0.13, 1.0],
            Self::Black => [0.0, 0.0, 0.0, 1.0],
            Self::White => [1.0, 1.0, 1.0, 1.0],
            // Exact IEC 61966-2-1 sRGB -> linear for #004178 (R=0, G=65, B=120).
            Self::Blue => [0.0, 0.052860647, 0.18782077, 1.0],
        }
    }

    /// Display sRGB `[r, g, b]` for UI fallback and swatches.
    pub fn srgb_u8(self) -> [u8; 3] {
        match self {
            Self::Default => [80, 89, 101],
            Self::Black => [0, 0, 0],
            Self::White => [255, 255, 255],
            Self::Blue => [0, 65, 120],
        }
    }
}

/// Schema version for exported `.hvxview` camera bookmark files.
pub const HVXVIEW_SCHEMA_VERSION: u32 = 1;

/// Saved 3D viewport camera viewpoint stored in full `f64` UTM world coordinates.
///
/// Storing `target_world` (instead of RTC-relative coordinates) ensures bookmarks remain exact
/// even if the project's local RTC origin shifts across sessions or when shared via `.hvxview`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraBookmark {
    pub name: String,
    /// Orbit target / look-at pivot in full `f64` UTM meters `[E, N, Z]`.
    pub target_world: [f64; 3],
    /// Orbit radius from target to camera eye in meters (`> 0`).
    pub distance: f64,
    /// Camera azimuth around +Z in radians.
    pub yaw_rad: f64,
    /// Camera elevation angle in radians.
    pub pitch_rad: f64,
    /// Active projection mode (`Perspective` or `Orthographic`).
    #[serde(default)]
    pub projection: ViewportProjection,
}

impl CameraBookmark {
    /// Validate and normalize a bookmark, returning `None` if any numeric field is non-finite,
    /// `distance <= 0.0`, or `name` is blank.
    pub fn sanitized(&self) -> Option<Self> {
        let trimmed = self.name.trim();
        if trimmed.is_empty()
            || !self.target_world.iter().all(|v| v.is_finite())
            || !self.distance.is_finite()
            || self.distance <= 0.0
            || !self.yaw_rad.is_finite()
            || !self.pitch_rad.is_finite()
        {
            return None;
        }
        Some(Self {
            name: trimmed.to_string(),
            target_world: self.target_world,
            distance: self.distance.clamp(0.1, 1_000_000.0),
            yaw_rad: self.yaw_rad.rem_euclid(std::f64::consts::TAU),
            pitch_rad: self.pitch_rad.clamp(-1.569, 1.569),
            projection: self.projection,
        })
    }
}

/// Portable `.hvxview` JSON container for exporting and importing saved camera bookmarks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewBookmarkFile {
    #[serde(default = "default_hvxview_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub bookmarks: Vec<CameraBookmark>,
}

fn default_hvxview_schema_version() -> u32 {
    HVXVIEW_SCHEMA_VERSION
}

impl ViewBookmarkFile {
    pub fn new(bookmarks: Vec<CameraBookmark>) -> Self {
        Self {
            schema_version: HVXVIEW_SCHEMA_VERSION,
            bookmarks: bookmarks
                .iter()
                .filter_map(CameraBookmark::sanitized)
                .collect(),
        }
    }

    pub fn sanitized(&self) -> Self {
        Self::new(self.bookmarks.clone())
    }
}

/// Maximum number of custom CAD palette colors persisted per project (MineScape convention).
pub const MAX_CUSTOM_COLORS: usize = 50;

/// Polygon fill / hatch pattern for CAD elements (`Home › Edit › Fill Pattern`).
/// Placement of an element-attached annotation relative to its host polyline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationPlacement {
    /// Positioned above the line (`offset > 0`).
    Above,
    /// Centered directly on the line with a subtle background mask (`offset == 0`).
    #[default]
    OnLine,
    /// Positioned below the line (`offset < 0`).
    Below,
}

impl AnnotationPlacement {
    pub const ALL: [Self; 3] = [Self::Above, Self::OnLine, Self::Below];

    pub fn display_label(self) -> &'static str {
        match self {
            Self::Above => "Above",
            Self::OnLine => "On Line",
            Self::Below => "Below",
        }
    }

    /// Default relative font-height offset matching MineScape's convention.
    pub fn default_offset(self) -> f32 {
        match self {
            Self::Above => 1.0,
            Self::OnLine => 0.0,
            Self::Below => -1.0,
        }
    }
}

/// Element-attached annotation attribute stored directly inside `CadEntityStyle`.
///
/// Rendered when `Home › Graphics › Annotations` (and layer `show_annotations`) is ON,
/// and travels with the element across Move, Delete, Hide, and Undo/Redo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElementAnnotation {
    /// Annotation text (e.g. `"120"`, `"120.5"`, or a custom contour level label).
    pub text: String,
    /// Preset placement relative to the polyline (`Above`, `OnLine`, `Below`).
    #[serde(default)]
    pub placement: AnnotationPlacement,
    /// Relative offset in font-height units (`> 0` above, `0` centered, `< 0` below).
    #[serde(default)]
    pub offset: f32,
    /// Repeat spacing along the polyline in meters (`0.0` = single label at midpoint).
    #[serde(default = "default_annotation_spacing_m")]
    pub spacing_m: f64,
    /// Screen/plotter font size in points.
    #[serde(default = "default_annotation_font_size")]
    pub font_size: f32,
    /// Align text angle to the host segment slope (auto-flipped upright so it never renders upside-down).
    #[serde(default = "default_true_bool")]
    pub orient_along_line: bool,
}

fn default_annotation_spacing_m() -> f64 {
    100.0
}

fn default_annotation_font_size() -> f32 {
    11.0
}

fn default_true_bool() -> bool {
    true
}

impl Default for ElementAnnotation {
    fn default() -> Self {
        Self {
            text: String::new(),
            placement: AnnotationPlacement::OnLine,
            offset: 0.0,
            spacing_m: default_annotation_spacing_m(),
            font_size: default_annotation_font_size(),
            orient_along_line: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CadFillPattern {
    #[default]
    None,
    Solid,
    Hatch45,
    Hatch135,
    CrossHatch,
    Horizontal,
    Vertical,
}

impl CadFillPattern {
    pub const ALL: [Self; 7] = [
        Self::None,
        Self::Solid,
        Self::Hatch45,
        Self::Hatch135,
        Self::CrossHatch,
        Self::Horizontal,
        Self::Vertical,
    ];

    pub fn display_label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Solid => "Solid",
            Self::Hatch45 => "Hatch 45°",
            Self::Hatch135 => "Hatch 135°",
            Self::CrossHatch => "Cross-Hatch",
            Self::Horizontal => "Horizontal",
            Self::Vertical => "Vertical",
        }
    }
}

/// Point marker symbol style for CAD point elements (`Home › Edit › Marker`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CadMarkerStyle {
    #[default]
    Dot,
    Plus,
    Cross,
    Square,
    Diamond,
    Triangle,
    Circle,
}

impl CadMarkerStyle {
    pub const ALL: [Self; 7] = [
        Self::Dot,
        Self::Plus,
        Self::Cross,
        Self::Square,
        Self::Diamond,
        Self::Triangle,
        Self::Circle,
    ];

    pub fn display_label(self) -> &'static str {
        match self {
            Self::Dot => "Dot",
            Self::Plus => "Plus (+)",
            Self::Cross => "Cross (×)",
            Self::Square => "Square",
            Self::Diamond => "Diamond",
            Self::Triangle => "Triangle",
            Self::Circle => "Circle",
        }
    }
}

/// Default CAD design attributes for `Home › Edit` & `Home › Draw` persisted per project.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CadDesignAttributes {
    /// Active/default RGBA color (`None` = ByLayer).
    #[serde(default)]
    pub color: Option<[f32; 4]>,
    /// Active/default polygon fill pattern (`None` = ByLayer / No fill).
    #[serde(default)]
    pub fill_pattern: Option<CadFillPattern>,
    /// Active/default linetype name (`None` = ByLayer; e.g. `"Solid"`, `"Dashed"`).
    #[serde(default)]
    pub linetype_name: Option<String>,
    /// Active/default line weight in mm (`None` = ByLayer).
    #[serde(default)]
    pub lineweight_mm: Option<f32>,
    /// Active/default point marker style (`None` = default Dot).
    #[serde(default)]
    pub marker: Option<CadMarkerStyle>,
}

impl CadDesignAttributes {
    pub fn sanitized(&self) -> Self {
        let color = self.color.and_then(|c| {
            if c.iter().all(|v| v.is_finite()) {
                Some([
                    c[0].clamp(0.0, 1.0),
                    c[1].clamp(0.0, 1.0),
                    c[2].clamp(0.0, 1.0),
                    c[3].clamp(0.0, 1.0),
                ])
            } else {
                None
            }
        });
        let lineweight_mm = self
            .lineweight_mm
            .filter(|w| w.is_finite() && *w > 0.0)
            .map(|w| w.clamp(0.05, 5.0));
        let linetype_name = self
            .linetype_name
            .as_ref()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        Self {
            color,
            fill_pattern: self.fill_pattern,
            linetype_name,
            lineweight_mm,
            marker: self.marker,
        }
    }
}

/// Persisted project-level settings stored inside `project.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectSettings {
    #[serde(default)]
    pub info: ProjectInfoSettings,
    #[serde(default)]
    pub units: UnitSettings,
    #[serde(default)]
    pub mining_defaults: MiningDefaults,
    #[serde(default)]
    pub export: ExportConventions,
    /// RAM budget in MiB for hidden Warm surface layers before LRU eviction to Cold (`32..=4096`).
    #[serde(default = "default_surface_warm_cache_budget_mb")]
    pub surface_warm_cache_budget_mb: u32,
    /// 3D viewport camera projection mode (`Perspective` or `Orthographic`).
    #[serde(default)]
    pub viewport_projection: ViewportProjection,
    /// 3D viewport background color preset (`Default`, `Black`, `White`, or `Blue`).
    #[serde(default)]
    pub viewport_background: ViewportBackground,
    /// Saved 3D viewport camera bookmarks persisted per project.
    #[serde(default)]
    pub camera_bookmarks: Vec<CameraBookmark>,
    /// Default CAD design attributes used by `Home › Edit` and `Home › Draw`.
    #[serde(default)]
    pub default_design_attributes: CadDesignAttributes,
    /// User-defined custom CAD colors persisted per project (up to `MAX_CUSTOM_COLORS = 50`).
    #[serde(default)]
    pub custom_colors: Vec<[f32; 4]>,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            info: ProjectInfoSettings::default(),
            units: UnitSettings::default(),
            mining_defaults: MiningDefaults::default(),
            export: ExportConventions::default(),
            surface_warm_cache_budget_mb: default_surface_warm_cache_budget_mb(),
            viewport_projection: ViewportProjection::default(),
            viewport_background: ViewportBackground::default(),
            camera_bookmarks: Vec::new(),
            default_design_attributes: CadDesignAttributes::default(),
            custom_colors: Vec::new(),
        }
    }
}

impl ProjectSettings {
    pub fn sanitized(&self) -> Self {
        let custom_colors = self
            .custom_colors
            .iter()
            .filter(|c| c.iter().all(|v| v.is_finite()))
            .take(MAX_CUSTOM_COLORS)
            .map(|c| {
                [
                    c[0].clamp(0.0, 1.0),
                    c[1].clamp(0.0, 1.0),
                    c[2].clamp(0.0, 1.0),
                    c[3].clamp(0.0, 1.0),
                ]
            })
            .collect();
        Self {
            info: self.info.clone(),
            units: self.units.sanitized(),
            mining_defaults: self.mining_defaults.sanitized(),
            export: self.export.sanitized(),
            surface_warm_cache_budget_mb: self.surface_warm_cache_budget_mb.clamp(32, 4096),
            viewport_projection: self.viewport_projection,
            viewport_background: self.viewport_background,
            camera_bookmarks: self
                .camera_bookmarks
                .iter()
                .filter_map(CameraBookmark::sanitized)
                .collect(),
            default_design_attributes: self.default_design_attributes.sanitized(),
            custom_colors,
        }
    }
}

/// Common WGS84 UTM presets for quick selection in Project Settings.
pub const COMMON_UTM_PRESETS: &[(u32, &str)] = &[
    (32747, "WGS 84 / UTM zone 47S"),
    (32748, "WGS 84 / UTM zone 48S"),
    (32749, "WGS 84 / UTM zone 49S"),
    (32750, "WGS 84 / UTM zone 50S"),
    (32751, "WGS 84 / UTM zone 51S"),
    (32752, "WGS 84 / UTM zone 52S"),
    (32753, "WGS 84 / UTM zone 53S"),
    (32754, "WGS 84 / UTM zone 54S"),
    (32647, "WGS 84 / UTM zone 47N"),
    (32648, "WGS 84 / UTM zone 48N"),
    (32649, "WGS 84 / UTM zone 49N"),
    (32650, "WGS 84 / UTM zone 50N"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_conversions_metric_and_imperial_are_exact() {
        let imp = UnitSettings::imperial_us();
        assert!((imp.length_from_m(0.3048) - 1.0).abs() < 1e-12);
        assert!((imp.length_to_m(1.0) - 0.3048).abs() < 1e-12);
        assert!((imp.area_from_m2(SQ_METERS_PER_ACRE) - 1.0).abs() < 1e-12);
        assert!((imp.volume_from_bcm(CUBIC_METERS_PER_CUBIC_YARD) - 1.0).abs() < 1e-12);
        assert!((imp.mass_from_mt(METRIC_TONS_PER_SHORT_TON) - 1.0).abs() < 1e-12);

        // 1 BCM/MT in BCY/ST = (1 / 0.764554857984) / (1 / 0.90718474)
        let expected_sr = METRIC_TONS_PER_SHORT_TON / CUBIC_METERS_PER_CUBIC_YARD;
        assert!((imp.sr_from_bcm_per_mt(1.0) - expected_sr).abs() < 1e-12);
        assert_eq!(imp.sr_unit_label(), "BCY/ST");
        assert_eq!(imp.format_sr(None), "N/A");
    }

    #[test]
    fn slope_formatting_handles_all_modes_and_extremes() {
        let mut units = UnitSettings::metric_si();
        units.slope = SlopeFormat::Degrees;
        assert_eq!(units.format_slope_deg(45.0), "45.0°");

        units.slope = SlopeFormat::Percent;
        assert_eq!(units.format_slope_deg(45.0), "100.0%");
        assert_eq!(units.format_slope_deg(90.0), "Vertical");

        units.slope = SlopeFormat::Ratio;
        assert_eq!(units.format_slope_deg(45.0), "1:1.00");
        assert_eq!(units.format_slope_deg(0.0), "Flat");
        assert_eq!(units.format_slope_deg(90.0), "Vertical");
    }

    #[test]
    fn settings_sanitize_enforces_prd_dxf_min_decimals() {
        let mut s = ProjectSettings::default();
        s.export.dxf_decimals = 2;
        s.mining_defaults.coal_sg = -5.0;
        s.mining_defaults.coal_recovery = 2.5;
        let clean = s.sanitized();
        assert_eq!(clean.export.dxf_decimals, 6);
        assert!((clean.mining_defaults.coal_sg - 1.30).abs() < 1e-12);
        assert!((clean.mining_defaults.coal_recovery - 1.0).abs() < 1e-12);
    }

    #[test]
    fn viewport_projection_defaults_to_perspective_and_preserves_sanitized() {
        let def = ProjectSettings::default();
        assert_eq!(def.viewport_projection, ViewportProjection::Perspective);
        assert_eq!(def.viewport_projection.label(), "Perspective (3D)");

        let mut ortho = def;
        ortho.viewport_projection = ViewportProjection::Orthographic;
        assert_eq!(
            ortho.sanitized().viewport_projection,
            ViewportProjection::Orthographic
        );
        assert_eq!(ortho.viewport_projection.label(), "Orthographic (Parallel)");
    }

    #[test]
    fn viewport_background_cycles_all_four_presets_and_preserves_sanitized() {
        let def = ProjectSettings::default();
        assert_eq!(def.viewport_background, ViewportBackground::Default);
        assert_eq!(
            ViewportBackground::Default.next(),
            ViewportBackground::Black
        );
        assert_eq!(ViewportBackground::Black.next(), ViewportBackground::White);
        assert_eq!(ViewportBackground::White.next(), ViewportBackground::Blue);
        assert_eq!(ViewportBackground::Blue.next(), ViewportBackground::Default);
        assert_eq!(ViewportBackground::Blue.srgb_u8(), [0, 65, 120]);

        let mut custom = def;
        custom.viewport_background = ViewportBackground::Blue;
        assert_eq!(
            custom.sanitized().viewport_background,
            ViewportBackground::Blue
        );
    }

    #[test]
    fn camera_bookmarks_sanitize_and_roundtrip_hvxview() {
        let valid = CameraBookmark {
            name: "  Pit North Wall  ".to_string(),
            target_world: [542_123.456, 9_876_543.210, 85.5],
            distance: 320.0,
            yaw_rad: 1.25,
            pitch_rad: 0.6,
            projection: ViewportProjection::Orthographic,
        };
        let invalid_nan = CameraBookmark {
            name: "Broken".to_string(),
            target_world: [f64::NAN, 0.0, 0.0],
            distance: 100.0,
            yaw_rad: 0.0,
            pitch_rad: 0.5,
            projection: ViewportProjection::Perspective,
        };
        let invalid_blank = CameraBookmark {
            name: "   ".to_string(),
            target_world: [0.0, 0.0, 0.0],
            distance: 100.0,
            yaw_rad: 0.0,
            pitch_rad: 0.5,
            projection: ViewportProjection::Perspective,
        };

        let file = ViewBookmarkFile::new(vec![valid, invalid_nan, invalid_blank]);
        assert_eq!(file.schema_version, HVXVIEW_SCHEMA_VERSION);
        assert_eq!(file.bookmarks.len(), 1);
        assert_eq!(file.bookmarks[0].name, "Pit North Wall");
        assert_eq!(file.sanitized(), file);
    }
}
