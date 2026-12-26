//! Core `f64` spatial geometry primitives, robust predicates, 2.5D CDT, BVH, TIN clipping, and exact volume.

pub mod aabb;
pub mod bvh;
pub mod cdt;
pub mod clip;
pub mod contour;
pub mod convex_clip;
pub mod draw;
pub mod edit;
pub mod edit_points;
pub mod edit_polygons;
pub mod edit_segments;
pub mod edit_utilities;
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
pub mod selection;
pub mod snap;
pub mod tin;
pub mod volume;

pub use aabb::{Aabb2, Aabb3};
pub use bvh::{segment_intersects_aabb_2d_local, BvhNode, FlatBvh};
pub use cdt::{
    build_cdt, filter_max_edge_length, filter_max_edge_length_scoped,
    filter_max_edge_length_with_options, EdgeLengthMode, EdgeTrimScope,
};
pub use clip::{clip_tin_to_boundaries, clip_tin_to_boundary, clip_tin_to_inclusive_exclusive};
pub use contour::{
    clip_contour_to_domain, compute_auto_contour_interval, extract_contours,
    extract_contours_advanced, AdvancedContourOptions, AdvancedContourResult,
    AnnotatedContourPolyline, ContourDomain, ContourLevelSpec, ContourMode, ContourOptions,
    ContourPolyline, ContourResult, ContourSmoothing, MAX_AUTO_CONTOUR_LEVELS,
};
pub use convex_clip::{
    clean_convex_poly_local, clip_convex_by_convex_local, integrate_linear_prism_volume,
    polygon_area_2d_local, split_convex_by_linear_threshold, PlaneZ, StackPoly2D, SLIVER_AREA_EPS,
    STACK_POLY_CAP,
};
pub use draw::{
    build_arc_3pt, build_circle_3pt, build_circle_center_radius, build_concentric_circles,
    build_parallelogram_3pt, build_rectangle_2pt, build_regular_polygon, build_spline_curve,
    circle_segment_count, DRAW_DEFAULT_CHORD_TOL_M, DRAW_MAX_CIRCLE_SEGMENTS,
    DRAW_MAX_REGULAR_SIDES, DRAW_MAX_SPLINE_SUBDIVISIONS, DRAW_MIN_CIRCLE_SEGMENTS,
    DRAW_MIN_EXTENT_M,
};
pub use edit::{
    break_polyline_at, break_polyline_between, circular_array, connect_polylines,
    continue_polyline, drape_polyline, drape_polyline_with_density, extend_open_polyline_straight,
    extend_polygon_append, extend_polyline_to, linear_array, offset_polyline,
    offset_side_from_point_xy, order_points_to_line, order_points_to_polygon, project_by_height,
    project_by_height_angled, project_to_rl, project_to_rl_angled, project_to_rl_angled_with_ref,
    project_to_surface, project_to_surface_angled, project_to_surface_angled_with_ref,
    project_to_surface_with_density, resample_polyline_density, rotate_around_axis_point,
    rotate_around_axis_points, rotate_xy_point, rotate_xy_points, scale_point, scale_points,
    subdivide_polyline, translate_point, translate_points, ConnectEndpoints, OffsetOptions,
    OffsetSide, PolylineEnd, SamplingDensityOptions, SubdivideMode, SurfaceElevationResult,
    DEFAULT_CORNER_SLOPE_ANGLE_DEG, DEFAULT_CORNER_XY_ANGLE_DEG, DEFAULT_CUMULATIVE_TURN_DEG,
    DEFAULT_MITER_LIMIT, DEFAULT_SAMPLING_DENSITY_M, EDIT_COINCIDENT_EPS,
};
pub use edit_points::{
    delete_polyline_vertices, edit_polyline_z, filter_polyline_vertices, find_coincident_segments,
    find_coincident_vertices, identify_filtered_vertex_indices, insert_vertex_in_segment,
    min_vertices_for_polyline, move_polyline_vertex, reorder_polyline, resolve_constrained_point,
    resolve_vertex_path_indices, reverse_polyline, update_polyline_vertices_delta_z,
    DraftingConstraints, EditZMode, VertexFilterMethod,
};
pub use edit_polygons::{
    build_bounding_polygon_at_point, exclude_polygon_2d, intersect_polygons_2d, merge_polygons_2d,
    merge_polygons_all_2d, split_polygon_by_element, PolygonOpOptions,
};
pub use edit_segments::{
    apply_grade_to_segment_range, apply_uniform_grade_to_segment_range,
    compute_segment_intersection_xy, delete_polyline_segment, grade_value_to_slope,
    intersect_and_trim_same_polyline, intersect_and_trim_two_polylines, move_polyline_segment,
    rotate_polyline_segment, DeleteSegmentResult, GradeUnit, IntersectTrimResult,
    SegmentIntersectionPreview, SegmentMoveMode, TrimKeepSide,
};
pub use edit_utilities::{
    clip_point_to_polygon_2d, clip_polyline_to_polygon_2d, detect_embayed_sections,
    find_self_intersection_candidates, identify_spike_indices,
    polyline_touches_or_inside_polygon_2d, remove_duplicate_points, remove_embayed_section_manual,
    remove_embayed_sections_auto, remove_open_string_self_intersections, remove_spikes,
    set_open_polyline_at_point_to_boundary, set_polyline_to_boundary, smooth_approximation,
    smooth_line_bezier, smooth_string_default, trim_closed_polygon_to_boundary, BezierSmoothResult,
    BoundaryZMode, ClipPolygonMode, ClipScope, EmbayedRegion, PolylineSide,
    SelfIntersectionCandidate, SetBoundaryOp, DEFAULT_DUPLICATE_POINT_TOL_M,
    MAX_BEZIER_SMOOTH_VERTICES, MAX_SET_BOUNDARY_INTERSECTIONS,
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
pub use selection::{
    filter_lasso_points_2d, point_matches_fence_2d, point_matches_polygon_world_xy,
    polyline_edges_match_fence_2d, polyline_matches_fence_2d, polyline_matches_polygon_world_xy,
    wildcard_match_ci, FenceMatchMode,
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
