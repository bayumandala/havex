//! Core `f64` spatial geometry primitives, robust predicates, 2.5D CDT, BVH, TIN clipping, and exact volume.

pub mod aabb;
pub mod bvh;
pub mod cdt;
pub mod clip;
pub mod contour;
pub mod convex_clip;
pub mod edit;
pub mod error;
pub mod geo_utm;
pub mod grid_check;
pub mod math;
pub mod measure;
pub mod multi_seam;
pub mod overdig;
pub mod plan_review;
pub mod predicates;
pub mod primitives;
pub mod raycast;
pub mod section;
pub mod snap;
pub mod tin;
pub mod volume;

pub use aabb::{Aabb2, Aabb3};
pub use bvh::{segment_intersects_aabb_2d_local, BvhNode, FlatBvh};
pub use cdt::{
    build_cdt, filter_max_edge_length, filter_max_edge_length_scoped,
    filter_max_edge_length_with_options, EdgeLengthMode, EdgeTrimScope,
};
pub use clip::{clip_tin_to_boundaries, clip_tin_to_boundary};
pub use contour::{extract_contours, ContourOptions, ContourPolyline, ContourResult};
pub use convex_clip::{
    clean_convex_poly_local, clip_convex_by_convex_local, integrate_linear_prism_volume,
    polygon_area_2d_local, split_convex_by_linear_threshold, PlaneZ, StackPoly2D, SLIVER_AREA_EPS,
    STACK_POLY_CAP,
};
pub use edit::{
    break_polyline_at, break_polyline_between, circular_array, connect_polylines,
    continue_polyline, drape_polyline, extend_polyline_to, linear_array, offset_polyline,
    project_to_rl, project_to_surface, rotate_xy_point, rotate_xy_points, scale_point,
    scale_points, subdivide_polyline, translate_point, translate_points, ConnectEndpoints,
    OffsetOptions, OffsetSide, PolylineEnd, SubdivideMode, SurfaceElevationResult,
    DEFAULT_MITER_LIMIT, EDIT_COINCIDENT_EPS,
};
pub use error::GeomError;
pub use geo_utm::{
    fit_translation_from_benchmarks, latlon_to_utm, normalize_utm_hemisphere, utm_epsg,
    BenchmarkFitResult, BenchmarkPoint,
};
pub use grid_check::{evaluate_grid_diff, GridDiffResult};
pub use math::{triangle_area_2d_local, triangle_area_3d_local, LocalFrame, Vec2, Vec3};
pub use measure::{
    compute_element_statistics, grid_north_bearing_deg, measure_point_to_point, measure_polyline,
    measure_surface_area_in_polygon, measure_surface_profile, BearingDms, DuplicateVertexEntry,
    ElementStatistics, PointToPointMetrics, PolylineMetrics, ProfileGradeExceedance,
    ProfileGradeExtremum, SegmentMetrics, SlopeDirection, StatRange, SurfaceAreaInPolygonMetrics,
    SurfaceProfileMetrics, VertexAngleMetrics,
};
pub use multi_seam::{
    compute_multi_seam_sr, compute_multi_seam_sr_by_elevation, ElevationMultiSeamResult,
    MultiSeamGeomResult, SeamGeomResult, SeamInput, SeamWarning, SeamWarningSeverity,
    SEAM_ANOMALY_EPS, SR_MIN_COAL_TON,
};
pub use overdig::{compute_overdig_underdig, OverdigGeomResult};
pub use plan_review::{
    build_dz_bins, compute_auto_grid_extent, compute_plan_review, initial_auto_spacing,
    sample_plan_review_grid, sample_tin_on_grid, CutInDesignGeomMetrics, CutOutOfDesignGeomMetrics,
    DzBinCategory, DzBinSpec, DzClassGeomResult, FillInDesignGeomMetrics,
    FillOutOfDesignGeomMetrics, HotspotGeomResult, HotspotKind, PlanReviewBlockGeomResult,
    PlanReviewGeomResult, PlanReviewGrid, PlanReviewMode, PlanReviewOptions,
    PlanReviewZoneGeomMetrics, AUTO_GRID_SPACINGS, VIEWER_MAX_CELLS,
};
pub use predicates::{
    barycentric_z, incircle_local, is_ccw_2d, orient2d_local, point_in_triangle_2d,
    segment_intersects_strict_2d,
};
pub use primitives::{
    boundary_polygons_overlap_2d, BoundaryFeature, BoundaryPolygon, PointCloud, Polyline3D,
    RawTriangleMesh, StringSet, TextAnnotation, TextKind,
};
pub use raycast::{
    pick_boundary_2d, pick_boundary_nearest_2d, pick_vertical, ray_intersects_aabb_3d_local,
    raycast_all, raycast_nearest, raycast_nearest_multi, Ray3D, RaycastHit,
};
pub use section::{
    evaluate_seam_sections, generate_batch_section_lines, slice_batch_multi_seam,
    slice_batch_surfaces, slice_multi_seam_section, slice_surface_with_bvh, slice_surfaces,
    BatchSectionConfig, BatchSectionItem, BatchSectionLine, MultiSeamSectionResult,
    SeamSectionInterval, SeamSectionProfile, SeamSectionSample, SeamSectionSpec, SectionPolyline,
    SectionProfileSegment, SectionSample, SurfaceSectionInput, SurfaceSectionProfile,
};
pub use snap::{
    intersect_ray_horizontal_plane, intersect_ray_plane_z0, SnapHit, SnapIndex, SnapKind,
};
pub use tin::{canonical_edge, TinMesh};
pub use volume::{
    compute_tin_volume, compute_tin_volume_by_elevation, compute_tin_volume_overlap_pair,
    compute_tin_volume_overlaps, validate_elevation_slices, ElevationSlice, ElevationVolumeResult,
    TinVolumeOverlapPair, TinVolumeOverlapSummary, TinVolumeOverlapTotal, TinVolumeResult,
    COPLANAR_DZ_EPS,
};
