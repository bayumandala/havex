//! Form specification (`.hvxspec`) data models and pure elevation-bench generator.

use havex_geom::ElevationSlice;
use serde::ser::SerializeStruct;
use serde::{Deserialize, Serialize, Serializer};
use std::fmt;

/// Current `.hvxspec` JSON schema version.
pub const FORM_SPEC_SCHEMA_VERSION: u32 = 1;

/// Ribbon subcategory identifier for calculation forms (`specs/calculate/`).
pub const SPEC_SUBCATEGORY_CALCULATE: &str = "calculate";
/// Form identifier for Cut/Fill volume calculation (`specs/calculate/volume_cut_fill/`).
pub const SPEC_FORM_VOLUME_CUT_FILL: &str = "volume_cut_fill";
/// Form identifier for Multi-Seam Stripping Ratio calculation (`specs/calculate/multi_seam_sr/`).
pub const SPEC_FORM_MULTI_SEAM_SR: &str = "multi_seam_sr";
/// Form identifier for Overdig/Underdig calculation (`specs/calculate/overdig/`).
pub const SPEC_FORM_OVERDIG: &str = "overdig";

/// Ribbon subcategory identifier for CAD selection forms (`specs/selection/`).
pub const SPEC_SUBCATEGORY_SELECTION: &str = "selection";
/// Form identifier for saved CAD selection filter criteria (`specs/selection/selection_filter/`).
pub const SPEC_FORM_SELECTION_FILTER: &str = "selection_filter";
/// Form identifier for saved CAD selection sets (`specs/selection/selection_set/`).
pub const SPEC_FORM_SELECTION_SET: &str = "selection_set";

/// Ribbon subcategory identifier for graphics forms (`specs/graphics/`).
pub const SPEC_SUBCATEGORY_GRAPHICS: &str = "graphics";
/// Form identifier for Home › Graphics › Contour (`specs/graphics/contour/`).
pub const SPEC_FORM_CONTOUR: &str = "contour";

/// Upper bound on generated bench slices to guard against pathological inputs.
const MAX_POPULATE_BENCHES: usize = 10_000;
/// Tolerance for floating-point elevation comparisons and zero detection.
const ELEVATION_EPS: f64 = 1e-9;

/// Structured errors for form specification validation and bench generation.
#[derive(Debug, Clone, PartialEq)]
pub enum FormSpecError {
    NonFiniteElevation { field: &'static str, value: f64 },
    InvalidBenchHeight(f64),
    EmptyElevationRange { start: f64, end: f64 },
    TooManyBenches { count: usize, max: usize },
}

impl fmt::Display for FormSpecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteElevation { field, value } => {
                write!(f, "non-finite elevation value for '{field}': {value}")
            }
            Self::InvalidBenchHeight(h) => {
                write!(f, "bench_height must be finite and > 0.0, got {h}")
            }
            Self::EmptyElevationRange { start, end } => {
                write!(
                    f,
                    "start_elevation ({start}) and end_elevation ({end}) must differ"
                )
            }
            Self::TooManyBenches { count, max } => {
                write!(
                    f,
                    "populate preset would generate {count} benches (maximum allowed: {max})"
                )
            }
        }
    }
}

impl std::error::Error for FormSpecError {}

/// Boundary selection mode serialized in `.hvxspec` files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecBoundaryMode {
    #[default]
    None,
    AllInLayer,
    SelectedFeatures,
}

/// Row ordering direction for generated elevation benches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchDirection {
    /// Highest bench first (`max_z` descending).
    #[default]
    Down,
    /// Lowest bench first (`min_z` ascending).
    Up,
}

/// Elevation bound used to format each bench label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchNameReference {
    /// Label derived from `max_z` (top of bench).
    #[default]
    Top,
    /// Label derived from `min_z` (bottom of bench).
    Bottom,
}

/// MineScape-style bench generator parameters stored in `.hvxspec`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PopulateBenchPreset {
    pub start_elevation: f64,
    pub end_elevation: f64,
    pub bench_height: f64,
    pub direction: BenchDirection,
    pub name_reference: BenchNameReference,
    pub positive_prefix: String,
    pub negative_prefix: String,
    pub zero_padding: u8,
}

impl Default for PopulateBenchPreset {
    fn default() -> Self {
        Self {
            start_elevation: 120.0,
            end_elevation: -10.0,
            bench_height: 5.0,
            direction: BenchDirection::Down,
            name_reference: BenchNameReference::Top,
            positive_prefix: "P".to_string(),
            negative_prefix: "M".to_string(),
            zero_padding: 3,
        }
    }
}

/// Form specification payload for Cut/Fill volume calculation.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CutFillSpec {
    pub top_surface_name: Option<String>,
    pub bottom_surface_name: Option<String>,
    #[serde(default)]
    pub boundary_mode: SpecBoundaryMode,
    pub boundary_layer_name: Option<String>,
    #[serde(default)]
    pub boundary_labels: Vec<String>,
    #[serde(default)]
    pub elevation_breakdown_enabled: bool,
    #[serde(default)]
    pub elevation_slices: Vec<ElevationSlice>,
    #[serde(default)]
    pub populate_preset: Option<PopulateBenchPreset>,
}

/// Single seam entry inside [`MultiSeamSrSpec`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeamSpecEntry {
    pub name: String,
    pub roof_surface_name: Option<String>,
    pub floor_surface_name: Option<String>,
    pub sg: f64,
    pub recovery: f64,
    pub cot_m: f64,
}

/// Form specification payload for Multi-Seam Stripping Ratio calculation.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MultiSeamSrSpec {
    pub topo_surface_name: Option<String>,
    pub pit_base_surface_name: Option<String>,
    #[serde(default)]
    pub seams: Vec<SeamSpecEntry>,
    #[serde(default)]
    pub boundary_mode: SpecBoundaryMode,
    pub boundary_layer_name: Option<String>,
    #[serde(default)]
    pub boundary_labels: Vec<String>,
    #[serde(default)]
    pub elevation_breakdown_enabled: bool,
    #[serde(default)]
    pub elevation_slices: Vec<ElevationSlice>,
    #[serde(default)]
    pub populate_preset: Option<PopulateBenchPreset>,
}

/// Form specification payload for Overdig/Underdig calculation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverdigSpec {
    pub actual_surface_name: Option<String>,
    pub design_surface_name: Option<String>,
    pub tolerance_m: f64,
    #[serde(default)]
    pub boundary_mode: SpecBoundaryMode,
    pub boundary_layer_name: Option<String>,
    #[serde(default)]
    pub boundary_labels: Vec<String>,
}

impl Default for OverdigSpec {
    fn default() -> Self {
        Self {
            actual_surface_name: None,
            design_surface_name: None,
            tolerance_m: 0.1,
            boundary_mode: SpecBoundaryMode::None,
            boundary_layer_name: None,
            boundary_labels: Vec::new(),
        }
    }
}

/// Criterion match polarity (`+` Add = match, `-` Remove = invert/exclude) in [`SelectionFilterSpec`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterCriterionOp {
    #[default]
    Add,
    Remove,
}

/// Form specification payload for saved CAD selection filter criteria
/// (`specs/selection/selection_filter/`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SelectionFilterSpec {
    #[serde(default)]
    pub object_enabled: bool,
    #[serde(default)]
    pub object_op: FilterCriterionOp,
    #[serde(default)]
    pub object_kinds: Vec<String>,

    #[serde(default)]
    pub color_enabled: bool,
    #[serde(default)]
    pub color_op: FilterCriterionOp,
    #[serde(default)]
    pub color_rgba: Option<[f32; 4]>,

    #[serde(default)]
    pub linetype_enabled: bool,
    #[serde(default)]
    pub linetype_op: FilterCriterionOp,
    #[serde(default)]
    pub linetype_name: Option<String>,

    #[serde(default)]
    pub lineweight_enabled: bool,
    #[serde(default)]
    pub lineweight_op: FilterCriterionOp,
    #[serde(default)]
    pub lineweight_mm: Option<f32>,

    #[serde(default)]
    pub marker_enabled: bool,
    #[serde(default)]
    pub marker_op: FilterCriterionOp,
    #[serde(default)]
    pub marker_style: Option<String>,

    #[serde(default)]
    pub layer_enabled: bool,
    #[serde(default)]
    pub layer_op: FilterCriterionOp,
    #[serde(default)]
    pub layer_wildcard: String,

    #[serde(default)]
    pub name_enabled: bool,
    #[serde(default)]
    pub name_op: FilterCriterionOp,
    #[serde(default)]
    pub name_pattern: String,

    #[serde(default)]
    pub group_enabled: bool,
    #[serde(default)]
    pub group_op: FilterCriterionOp,
    #[serde(default)]
    pub group_pattern: String,

    #[serde(default)]
    pub metadata_enabled: bool,
    #[serde(default)]
    pub metadata_op: FilterCriterionOp,
    #[serde(default)]
    pub metadata_key: String,
    #[serde(default)]
    pub metadata_pattern: String,
}

/// Single element reference stored inside [`SelectionSetSpec`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionSetEntry {
    pub layer_name: String,
    pub kind: String,
    pub entity_id: u64,
}

/// Form specification payload for a saved CAD selection set (`specs/selection/selection_set/`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SelectionSetSpec {
    #[serde(default)]
    pub entries: Vec<SelectionSetEntry>,
}

/// Data source kind for the `Home › Graphics › Contour` form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContourDataSourceKind {
    #[default]
    Surface,
    Layer,
}

/// Single polygon domain row in [`ContourSpec`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ContourDomainEntrySpec {
    #[serde(default)]
    pub layer_name: String,
    #[serde(default)]
    pub polygon_label: String,
    #[serde(default = "default_spec_true")]
    pub inclusive: bool,
}

/// Line styling preset for Major, Minor, or Value contour lines in [`ContourSpec`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContourLineStyleSpec {
    #[serde(default = "default_contour_line_color")]
    pub color: [f32; 4],
    #[serde(default = "default_contour_lineweight")]
    pub lineweight_mm: f32,
    #[serde(default = "default_contour_linetype")]
    pub linetype_name: String,
}

fn default_spec_true() -> bool {
    true
}

fn default_contour_line_color() -> [f32; 4] {
    [0.95, 0.78, 0.28, 1.0]
}

fn default_contour_lineweight() -> f32 {
    0.25
}

fn default_contour_linetype() -> String {
    "CONTINUOUS".to_string()
}

fn default_annotation_frequency() -> usize {
    5
}

fn default_contour_ann_spacing() -> f64 {
    100.0
}

fn default_contour_ann_font() -> f32 {
    11.0
}

impl Default for ContourLineStyleSpec {
    fn default() -> Self {
        Self {
            color: default_contour_line_color(),
            lineweight_mm: default_contour_lineweight(),
            linetype_name: default_contour_linetype(),
        }
    }
}

/// Serializable form specification for `Home › Graphics › Contour` (`.hvxspec`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContourSpec {
    #[serde(default)]
    pub source_kind: ContourDataSourceKind,
    #[serde(default)]
    pub surface_name: Option<String>,
    #[serde(default)]
    pub source_layer_names: Vec<String>,
    #[serde(default)]
    pub trim_max_edge_enabled: bool,
    #[serde(default)]
    pub trim_max_edge_length: f64,
    #[serde(default)]
    pub trim_edge_3d: bool,
    #[serde(default = "default_spec_true")]
    pub trim_preserve_breaklines: bool,
    #[serde(default)]
    pub output_group_name: Option<String>,
    #[serde(default)]
    pub output_layer_name: String,
    #[serde(default)]
    pub append: bool,
    #[serde(default = "default_spec_true")]
    pub use_intervals: bool,
    #[serde(default)]
    pub interval: Option<f64>,
    #[serde(default = "default_annotation_frequency")]
    pub annotation_frequency: usize,
    #[serde(default)]
    pub custom_levels: Vec<havex_geom::ContourLevelSpec>,
    #[serde(default)]
    pub use_colour_palette: bool,
    #[serde(default)]
    pub major_style: ContourLineStyleSpec,
    #[serde(default)]
    pub minor_style: ContourLineStyleSpec,
    #[serde(default)]
    pub value_style: ContourLineStyleSpec,
    #[serde(default)]
    pub smoothing: havex_geom::ContourSmoothing,
    #[serde(default = "default_spec_true")]
    pub annotate_contours: bool,
    #[serde(default)]
    pub annotation_placement: crate::AnnotationPlacement,
    #[serde(default)]
    pub annotation_offset: f32,
    #[serde(default = "default_contour_ann_spacing")]
    pub annotation_spacing_m: f64,
    #[serde(default = "default_contour_ann_font")]
    pub annotation_font_size: f32,
    #[serde(default = "default_spec_true")]
    pub annotation_orient_along_line: bool,
    #[serde(default)]
    pub domain_entries: Vec<ContourDomainEntrySpec>,
    #[serde(default)]
    pub z_min: Option<f64>,
    #[serde(default)]
    pub z_max: Option<f64>,
}

impl Default for ContourSpec {
    fn default() -> Self {
        Self {
            source_kind: ContourDataSourceKind::Surface,
            surface_name: None,
            source_layer_names: Vec::new(),
            trim_max_edge_enabled: false,
            trim_max_edge_length: 100.0,
            trim_edge_3d: false,
            trim_preserve_breaklines: true,
            output_group_name: None,
            output_layer_name: "CONTOUR".to_string(),
            append: false,
            use_intervals: true,
            interval: Some(5.0),
            annotation_frequency: 5,
            custom_levels: Vec::new(),
            use_colour_palette: false,
            major_style: ContourLineStyleSpec {
                color: [1.0, 0.72, 0.22, 1.0],
                lineweight_mm: 0.40,
                linetype_name: "CONTINUOUS".to_string(),
            },
            minor_style: ContourLineStyleSpec {
                color: [0.68, 0.68, 0.72, 1.0],
                lineweight_mm: 0.18,
                linetype_name: "CONTINUOUS".to_string(),
            },
            value_style: ContourLineStyleSpec {
                color: [0.28, 0.85, 0.95, 1.0],
                lineweight_mm: 0.35,
                linetype_name: "CONTINUOUS".to_string(),
            },
            smoothing: havex_geom::ContourSmoothing::None,
            annotate_contours: true,
            annotation_placement: crate::AnnotationPlacement::OnLine,
            annotation_offset: 0.0,
            annotation_spacing_m: 100.0,
            annotation_font_size: 11.0,
            annotation_orient_along_line: true,
            domain_entries: Vec::new(),
            z_min: None,
            z_max: None,
        }
    }
}

/// Typed payload carried by a [`FormSpecEnvelope`].
#[derive(Debug, Clone, PartialEq)]
pub enum FormSpecPayload {
    CutFill(CutFillSpec),
    MultiSeamSr(MultiSeamSrSpec),
    Overdig(OverdigSpec),
    SelectionFilter(SelectionFilterSpec),
    SelectionSet(SelectionSetSpec),
    Contour(ContourSpec),
}

impl FormSpecPayload {
    /// Stable ribbon subcategory identifier for this payload.
    pub fn subcategory(&self) -> &'static str {
        match self {
            Self::CutFill(_) | Self::MultiSeamSr(_) | Self::Overdig(_) => {
                SPEC_SUBCATEGORY_CALCULATE
            }
            Self::SelectionFilter(_) | Self::SelectionSet(_) => SPEC_SUBCATEGORY_SELECTION,
            Self::Contour(_) => SPEC_SUBCATEGORY_GRAPHICS,
        }
    }

    /// Stable form identifier for this payload.
    pub fn form_id(&self) -> &'static str {
        match self {
            Self::CutFill(_) => SPEC_FORM_VOLUME_CUT_FILL,
            Self::MultiSeamSr(_) => SPEC_FORM_MULTI_SEAM_SR,
            Self::Overdig(_) => SPEC_FORM_OVERDIG,
            Self::SelectionFilter(_) => SPEC_FORM_SELECTION_FILTER,
            Self::SelectionSet(_) => SPEC_FORM_SELECTION_SET,
            Self::Contour(_) => SPEC_FORM_CONTOUR,
        }
    }

    /// Return the elevation slices if this form supports elevation breakdown.
    pub fn elevation_slices(&self) -> Option<&[ElevationSlice]> {
        match self {
            Self::CutFill(s) => Some(&s.elevation_slices),
            Self::MultiSeamSr(s) => Some(&s.elevation_slices),
            Self::Overdig(_)
            | Self::SelectionFilter(_)
            | Self::SelectionSet(_)
            | Self::Contour(_) => None,
        }
    }
}

/// Versioned `.hvxspec` file envelope persisted as pretty-printed JSON.
#[derive(Debug, Clone, PartialEq)]
pub struct FormSpecEnvelope {
    pub schema_version: u32,
    pub subcategory: String,
    pub form: String,
    pub name: String,
    pub saved_at_utc: String,
    pub payload: FormSpecPayload,
}

impl FormSpecEnvelope {
    /// Construct a new v1 [`FormSpecEnvelope`] with `subcategory` and `form` derived from `payload`.
    pub fn new(
        name: impl Into<String>,
        saved_at_utc: impl Into<String>,
        payload: FormSpecPayload,
    ) -> Self {
        let subcategory = payload.subcategory().to_string();
        let form = payload.form_id().to_string();
        Self {
            schema_version: FORM_SPEC_SCHEMA_VERSION,
            subcategory,
            form,
            name: name.into(),
            saved_at_utc: saved_at_utc.into(),
            payload,
        }
    }
}

impl Serialize for FormSpecEnvelope {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("FormSpecEnvelope", 6)?;
        state.serialize_field("schema_version", &self.schema_version)?;
        state.serialize_field("subcategory", &self.subcategory)?;
        state.serialize_field("form", &self.form)?;
        state.serialize_field("name", &self.name)?;
        state.serialize_field("saved_at_utc", &self.saved_at_utc)?;
        match &self.payload {
            FormSpecPayload::CutFill(p) => state.serialize_field("payload", p)?,
            FormSpecPayload::MultiSeamSr(p) => state.serialize_field("payload", p)?,
            FormSpecPayload::Overdig(p) => state.serialize_field("payload", p)?,
            FormSpecPayload::SelectionFilter(p) => state.serialize_field("payload", p)?,
            FormSpecPayload::SelectionSet(p) => state.serialize_field("payload", p)?,
            FormSpecPayload::Contour(p) => state.serialize_field("payload", p)?,
        }
        state.end()
    }
}

/// Format a bench label from reference elevation `z`, prefixes, and integer zero-padding.
///
/// Locked rule for `0`: when `|z| < 1e-9`, `positive_prefix` is always used with value `0`.
pub fn format_bench_label(
    z: f64,
    positive_prefix: &str,
    negative_prefix: &str,
    zero_padding: u8,
) -> String {
    let (prefix, mag) = if z.abs() < ELEVATION_EPS {
        (positive_prefix, 0.0)
    } else if z > 0.0 {
        (positive_prefix, z)
    } else {
        (negative_prefix, z.abs())
    };

    let formatted = format!("{mag:.6}");
    let (int_part, frac_part) = match formatted.split_once('.') {
        Some((i, f)) => (i, f.trim_end_matches('0')),
        None => (formatted.as_str(), ""),
    };

    let pad = zero_padding as usize;
    let padded_int = if pad > int_part.len() {
        format!("{int_part:0>pad$}")
    } else {
        int_part.to_string()
    };

    if frac_part.is_empty() {
        format!("{prefix}{padded_int}")
    } else {
        format!("{prefix}{padded_int}.{frac_part}")
    }
}

/// Generate contiguous [`ElevationSlice`] intervals from a [`PopulateBenchPreset`].
pub fn populate_elevation_slices(
    preset: &PopulateBenchPreset,
) -> Result<Vec<ElevationSlice>, FormSpecError> {
    if !preset.start_elevation.is_finite() {
        return Err(FormSpecError::NonFiniteElevation {
            field: "start_elevation",
            value: preset.start_elevation,
        });
    }
    if !preset.end_elevation.is_finite() {
        return Err(FormSpecError::NonFiniteElevation {
            field: "end_elevation",
            value: preset.end_elevation,
        });
    }
    if !preset.bench_height.is_finite() || preset.bench_height <= 0.0 {
        return Err(FormSpecError::InvalidBenchHeight(preset.bench_height));
    }
    if (preset.start_elevation - preset.end_elevation).abs() <= ELEVATION_EPS {
        return Err(FormSpecError::EmptyElevationRange {
            start: preset.start_elevation,
            end: preset.end_elevation,
        });
    }

    let low = preset.start_elevation.min(preset.end_elevation);
    let high = preset.start_elevation.max(preset.end_elevation);
    let estimated = ((high - low) / preset.bench_height).ceil();
    if !estimated.is_finite() || estimated > MAX_POPULATE_BENCHES as f64 {
        let count = if estimated.is_finite() && estimated > 0.0 {
            estimated as usize
        } else {
            usize::MAX
        };
        return Err(FormSpecError::TooManyBenches {
            count,
            max: MAX_POPULATE_BENCHES,
        });
    }

    let mut slices = Vec::with_capacity(estimated as usize);
    let mut k: usize = 0;
    loop {
        let raw_min = low + (k as f64) * preset.bench_height;
        if raw_min >= high - ELEVATION_EPS {
            break;
        }
        let raw_next = low + ((k + 1) as f64) * preset.bench_height;
        let raw_max = if raw_next >= high - ELEVATION_EPS {
            high
        } else {
            raw_next
        };

        let min_z = normalize_zero(raw_min);
        let max_z = normalize_zero(raw_max);
        let ref_z = match preset.name_reference {
            BenchNameReference::Top => max_z,
            BenchNameReference::Bottom => min_z,
        };
        let label = format_bench_label(
            ref_z,
            &preset.positive_prefix,
            &preset.negative_prefix,
            preset.zero_padding,
        );
        slices.push(ElevationSlice {
            label,
            min_z,
            max_z,
        });
        k += 1;
    }

    if preset.direction == BenchDirection::Down {
        slices.reverse();
    }

    Ok(slices)
}

#[inline]
fn normalize_zero(v: f64) -> f64 {
    if v.abs() < 1e-12 {
        0.0
    } else {
        v
    }
}

/// Non-blocking continuity warning for an elevation slice table.
#[derive(Debug, Clone, PartialEq)]
pub enum ElevationSliceWarning {
    Overlap {
        first_label: String,
        second_label: String,
        overlap_m: f64,
    },
    Gap {
        lower_label: String,
        upper_label: String,
        gap_m: f64,
    },
}

impl fmt::Display for ElevationSliceWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Overlap {
                first_label,
                second_label,
                overlap_m,
            } => write!(
                f,
                "Elevation overlap ({overlap_m:.3} m) between '{first_label}' and '{second_label}'"
            ),
            Self::Gap {
                lower_label,
                upper_label,
                gap_m,
            } => write!(
                f,
                "Elevation gap ({gap_m:.3} m) between '{lower_label}' and '{upper_label}'"
            ),
        }
    }
}

/// Detect non-blocking overlaps and gaps among valid elevation slices.
///
/// Invalid slices (`!is_finite()` or `min_z >= max_z`) are ignored here so callers can report
/// hard validation errors separately via `havex_geom::validate_elevation_slices`.
pub fn check_elevation_slices_warnings(slices: &[ElevationSlice]) -> Vec<ElevationSliceWarning> {
    let mut valid: Vec<&ElevationSlice> = slices
        .iter()
        .filter(|s| s.min_z.is_finite() && s.max_z.is_finite() && s.min_z < s.max_z)
        .collect();
    if valid.len() < 2 {
        return Vec::new();
    }

    valid.sort_by(|a, b| {
        a.min_z
            .total_cmp(&b.min_z)
            .then_with(|| a.max_z.total_cmp(&b.max_z))
    });

    let mut warnings = Vec::new();
    let mut prev_label = valid[0].label.as_str();
    let mut prev_max_z = valid[0].max_z;

    for curr in &valid[1..] {
        if curr.min_z < prev_max_z - ELEVATION_EPS {
            let overlap_m = (prev_max_z - curr.min_z).min(curr.max_z - curr.min_z);
            warnings.push(ElevationSliceWarning::Overlap {
                first_label: prev_label.to_string(),
                second_label: curr.label.clone(),
                overlap_m,
            });
        } else if curr.min_z > prev_max_z + ELEVATION_EPS {
            warnings.push(ElevationSliceWarning::Gap {
                lower_label: prev_label.to_string(),
                upper_label: curr.label.clone(),
                gap_m: curr.min_z - prev_max_z,
            });
        }
        if curr.max_z >= prev_max_z {
            prev_max_z = curr.max_z;
            prev_label = curr.label.as_str();
        }
    }

    warnings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn populate_down_top_handles_zero_and_negatives() -> Result<(), FormSpecError> {
        let preset = PopulateBenchPreset {
            start_elevation: 10.0,
            end_elevation: -10.0,
            bench_height: 5.0,
            direction: BenchDirection::Down,
            name_reference: BenchNameReference::Top,
            positive_prefix: "P".to_string(),
            negative_prefix: "M".to_string(),
            zero_padding: 3,
        };
        let slices = populate_elevation_slices(&preset)?;
        let labels: Vec<&str> = slices.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, vec!["P010", "P005", "P000", "M005"]);
        assert_eq!(slices[0].min_z, 5.0);
        assert_eq!(slices[0].max_z, 10.0);
        assert_eq!(slices[2].min_z, -5.0);
        assert_eq!(slices[2].max_z, 0.0);
        assert_eq!(slices[3].min_z, -10.0);
        assert_eq!(slices[3].max_z, -5.0);
        assert!(check_elevation_slices_warnings(&slices).is_empty());
        Ok(())
    }

    #[test]
    fn populate_up_bottom_and_zero_without_prefix_or_padding() -> Result<(), FormSpecError> {
        let preset = PopulateBenchPreset {
            start_elevation: -5.0,
            end_elevation: 10.0,
            bench_height: 5.0,
            direction: BenchDirection::Up,
            name_reference: BenchNameReference::Bottom,
            positive_prefix: String::new(),
            negative_prefix: "-".to_string(),
            zero_padding: 0,
        };
        let slices = populate_elevation_slices(&preset)?;
        let labels: Vec<&str> = slices.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, vec!["-5", "0", "5"]);
        assert_eq!(slices[0].min_z, -5.0);
        assert_eq!(slices[1].min_z, 0.0);
        assert_eq!(slices[2].min_z, 5.0);
        Ok(())
    }

    #[test]
    fn populate_decimal_bench_height_trims_trailing_zeros() -> Result<(), FormSpecError> {
        let preset = PopulateBenchPreset {
            start_elevation: 0.0,
            end_elevation: 7.5,
            bench_height: 2.5,
            direction: BenchDirection::Up,
            name_reference: BenchNameReference::Top,
            positive_prefix: "P".to_string(),
            negative_prefix: "M".to_string(),
            zero_padding: 3,
        };
        let slices = populate_elevation_slices(&preset)?;
        let labels: Vec<&str> = slices.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, vec!["P002.5", "P005", "P007.5"]);
        Ok(())
    }

    #[test]
    fn populate_rejects_invalid_inputs() {
        let bad_height = PopulateBenchPreset {
            bench_height: 0.0,
            ..PopulateBenchPreset::default()
        };
        assert!(matches!(
            populate_elevation_slices(&bad_height),
            Err(FormSpecError::InvalidBenchHeight(_))
        ));

        let neg_height = PopulateBenchPreset {
            bench_height: -5.0,
            ..PopulateBenchPreset::default()
        };
        assert!(matches!(
            populate_elevation_slices(&neg_height),
            Err(FormSpecError::InvalidBenchHeight(_))
        ));

        let empty_range = PopulateBenchPreset {
            start_elevation: 50.0,
            end_elevation: 50.0,
            ..PopulateBenchPreset::default()
        };
        assert!(matches!(
            populate_elevation_slices(&empty_range),
            Err(FormSpecError::EmptyElevationRange { .. })
        ));

        let nan_start = PopulateBenchPreset {
            start_elevation: f64::NAN,
            ..PopulateBenchPreset::default()
        };
        assert!(matches!(
            populate_elevation_slices(&nan_start),
            Err(FormSpecError::NonFiniteElevation {
                field: "start_elevation",
                ..
            })
        ));
    }

    #[test]
    fn warnings_detect_overlap_and_gap() {
        let slices = vec![
            ElevationSlice {
                label: "B1".to_string(),
                min_z: 0.0,
                max_z: 10.0,
            },
            ElevationSlice {
                label: "B2".to_string(),
                min_z: 8.0,
                max_z: 15.0,
            },
            ElevationSlice {
                label: "B3".to_string(),
                min_z: 20.0,
                max_z: 25.0,
            },
        ];
        let warnings = check_elevation_slices_warnings(&slices);
        assert_eq!(warnings.len(), 2);
        assert!(matches!(
            warnings[0],
            ElevationSliceWarning::Overlap { overlap_m, .. } if (overlap_m - 2.0).abs() < 1e-9
        ));
        assert!(matches!(
            warnings[1],
            ElevationSliceWarning::Gap { gap_m, .. } if (gap_m - 5.0).abs() < 1e-9
        ));
    }
}
