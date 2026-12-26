use crate::error::RenderError;
use bytemuck::{Pod, Zeroable};
use glam::{DMat4, DVec3, DVec4};
use havex_geom::{Aabb3, Ray3D, Vec3};

/// Minimum orbit distance in meters to keep camera basis well-conditioned.
pub const MIN_CAMERA_DISTANCE: f64 = 0.05;

/// Maximum absolute pitch angle in radians (~89.5 deg) to prevent gimbal lock at +Z/-Z poles.
pub const MAX_PITCH_RAD: f64 = 89.5 * std::f64::consts::PI / 180.0;

/// GPU camera uniform uploaded once per frame (converted to `f32` only at upload time).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct CameraUniform {
    /// Column-major reverse-Z view-projection matrix in local RTC space.
    pub view_proj: [[f32; 4]; 4],
    /// Camera eye position in local RTC space (`xyz`, `w = 1.0`).
    pub eye_rtc: [f32; 4],
    /// Normalized directional light vector (`xyz`) and ambient factor (`w`).
    pub light_dir_ambient: [f32; 4],
}

/// A single plane `a*x + b*y + c*z + d >= 0` in RTC `f64` space with unit normal `(a, b, c)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane64 {
    pub normal: DVec3,
    pub d: f64,
}

impl Plane64 {
    /// Build a normalized plane from raw coefficients `(a, b, c, d)`.
    #[inline]
    pub fn from_vec4_normalized(v: DVec4) -> Self {
        let n = DVec3::new(v.x, v.y, v.z);
        let len = n.length();
        if len > 0.0 && len.is_finite() {
            Self {
                normal: n / len,
                d: v.w / len,
            }
        } else {
            Self {
                normal: DVec3::Z,
                d: 0.0,
            }
        }
    }

    /// Signed distance from point `p` to the plane (`>= 0.0` is inside the frustum half-space).
    #[inline]
    pub fn signed_distance(&self, p: DVec3) -> f64 {
        self.normal.dot(p) + self.d
    }
}

/// Six inward-pointing frustum planes extracted in `f64` RTC space for CPU chunk culling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frustum64 {
    /// Planes ordered as `[left, right, bottom, top, near, far]`.
    pub planes: [Plane64; 6],
}

impl Frustum64 {
    /// Extract the 6 frustum planes from a reverse-Z (`near -> 1.0`, `far -> 0.0`)
    /// `DMat4` view-projection matrix using the Gribb–Hartmann method.
    pub fn from_view_proj_reverse_z(vp: DMat4) -> Self {
        let r0 = vp.row(0);
        let r1 = vp.row(1);
        let r2 = vp.row(2);
        let r3 = vp.row(3);

        Self {
            planes: [
                Plane64::from_vec4_normalized(r3 + r0), // Left:   x + w >= 0
                Plane64::from_vec4_normalized(r3 - r0), // Right:  w - x >= 0
                Plane64::from_vec4_normalized(r3 + r1), // Bottom: y + w >= 0
                Plane64::from_vec4_normalized(r3 - r1), // Top:    w - y >= 0
                Plane64::from_vec4_normalized(r3 - r2), // Near:   w - z >= 0 (reverse-Z z <= 1)
                Plane64::from_vec4_normalized(r2),      // Far:    z >= 0     (reverse-Z z >= 0)
            ],
        }
    }

    /// Returns `true` if the RTC-space AABB `[min, max]` intersects or lies inside the frustum.
    ///
    /// Uses the p-vertex (most positive corner along each plane normal) test.
    #[inline]
    pub fn intersects_aabb_rtc(&self, min: [f64; 3], max: [f64; 3]) -> bool {
        for plane in &self.planes {
            let px = if plane.normal.x >= 0.0 {
                max[0]
            } else {
                min[0]
            };
            let py = if plane.normal.y >= 0.0 {
                max[1]
            } else {
                min[1]
            };
            let pz = if plane.normal.z >= 0.0 {
                max[2]
            } else {
                min[2]
            };
            if plane.signed_distance(DVec3::new(px, py, pz)) < 0.0 {
                return false;
            }
        }
        true
    }

    /// Convenience overload for `f32` RTC AABB bounds (promoted to `f64`).
    #[inline]
    pub fn intersects_aabb_rtc_f32(&self, min: [f32; 3], max: [f32; 3]) -> bool {
        self.intersects_aabb_rtc(
            [f64::from(min[0]), f64::from(min[1]), f64::from(min[2])],
            [f64::from(max[0]), f64::from(max[1]), f64::from(max[2])],
        )
    }
}

/// 3D camera projection mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectionMode {
    /// Standard perspective projection (foreshortening with depth).
    #[default]
    Perspective,
    /// Parallel orthographic projection (no perspective distortion; CAD/Minescape style).
    Orthographic,
}

/// Full `f64` orbit/pan/zoom 3D camera operating in local RTC space (`X=Easting, Y=Northing, Z=Up`).
///
/// Standard 3D CAD / MineScape viewport camera orientations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewOrientation {
    /// Plan view from above (+Z), North (+Y) up, East (+X) right.
    Top,
    /// Plan view from below (-Z).
    Bottom,
    /// Side elevation from West (-X), looking East (+X).
    Left,
    /// Side elevation from East (+X), looking West (-X).
    Right,
    /// Front elevation from South (-Y), looking North (+Y).
    Front,
    /// Back elevation from North (+Y), looking South (-Y).
    Back,
    /// Isometric view from North-East (+E, +N, +Z).
    Ne,
    /// Isometric view from North-West (-E, +N, +Z).
    Nw,
    /// Isometric view from South-East (+E, -N, +Z).
    Se,
    /// Isometric view from South-West (-E, -N, +Z).
    Sw,
}

impl ViewOrientation {
    pub const ORTHOGONAL: [Self; 6] = [
        Self::Top,
        Self::Bottom,
        Self::Left,
        Self::Right,
        Self::Front,
        Self::Back,
    ];

    pub const ISOMETRIC: [Self; 4] = [Self::Ne, Self::Nw, Self::Se, Self::Sw];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Bottom => "Bottom",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Front => "Front",
            Self::Back => "Back",
            Self::Ne => "NE",
            Self::Nw => "NW",
            Self::Se => "SE",
            Self::Sw => "SW",
        }
    }

    /// `(yaw_rad, pitch_rad)` matching `Camera64::eye_rtc` (`+X = East`, `+Y = North`, `+Z = Up`).
    pub fn yaw_pitch_rad(self) -> (f64, f64) {
        use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
        // True isometric elevation: atan(1 / sqrt(2)) ~= 35.26438968 deg.
        let iso_pitch = std::f64::consts::FRAC_1_SQRT_2.atan();
        match self {
            Self::Top => (0.0, MAX_PITCH_RAD),
            Self::Bottom => (0.0, -MAX_PITCH_RAD),
            Self::Left => (3.0 * FRAC_PI_2, 0.0),
            Self::Right => (FRAC_PI_2, 0.0),
            Self::Front => (0.0, 0.0),
            Self::Back => (PI, 0.0),
            Self::Ne => (3.0 * FRAC_PI_4, iso_pitch),
            Self::Nw => (5.0 * FRAC_PI_4, iso_pitch),
            Self::Se => (FRAC_PI_4, iso_pitch),
            Self::Sw => (7.0 * FRAC_PI_4, iso_pitch),
        }
    }
}

/// All transforms, frustum planes, and picking rays stay in `f64` to guarantee millimeter precision
/// on large UTM coordinates. Matrices are downcast to `f32` only when building [`CameraUniform`].
#[derive(Debug, Clone, PartialEq)]
pub struct Camera64 {
    /// Global UTM project origin `[E, N, Z]` subtracted from world coordinates to enter RTC space.
    pub project_origin: [f64; 3],
    /// Orbit target / look-at pivot in RTC `f64` meters.
    pub target_rtc: DVec3,
    /// Orbit radius from `target_rtc` to camera eye in meters.
    pub distance: f64,
    /// Azimuth around +Z up in radians (`0.0` looks North / `+Y`, `+pi/2` looks West / `-X`).
    pub yaw_rad: f64,
    /// Elevation angle from XY horizontal plane in radians (`+pi/4` looks down from 45 deg above).
    pub pitch_rad: f64,
    /// Vertical field of view in radians.
    pub fov_y_rad: f64,
    /// Near clip distance in meters (`> 0.0`, mapped to `1.0` in reverse-Z NDC).
    pub near: f64,
    /// Far clip distance in meters (`> near`, mapped to `0.0` in reverse-Z NDC).
    pub far: f64,
    /// Active projection mode (`Perspective` or `Orthographic`).
    pub projection: ProjectionMode,
}

impl Camera64 {
    /// Create a default camera centered at `project_origin`, looking from South-West elevated 35 deg.
    pub fn new(project_origin: [f64; 3]) -> Result<Self, RenderError> {
        if !project_origin.iter().all(|v| v.is_finite()) {
            return Err(RenderError::InvalidOrigin(
                project_origin[0],
                project_origin[1],
                project_origin[2],
            ));
        }
        Ok(Self {
            project_origin,
            target_rtc: DVec3::ZERO,
            distance: 500.0,
            yaw_rad: 0.0,
            pitch_rad: 35.0_f64.to_radians(),
            fov_y_rad: 45.0_f64.to_radians(),
            near: 0.5,
            far: 50_000.0,
            projection: ProjectionMode::Perspective,
        })
    }

    /// Vertical half-height in meters at `target_rtc`, shared between Perspective and Orthographic
    /// so switching projection modes preserves exact scale at the focus target.
    #[inline]
    pub fn ortho_half_height(&self) -> f64 {
        (self.distance * (0.5 * self.fov_y_rad).tan()).max(1e-4)
    }

    /// Half-depth in meters of the symmetric orthographic depth range centered on `target_rtc`.
    #[inline]
    pub fn ortho_half_depth(&self) -> f64 {
        self.far.max(self.distance * 4.0).max(5_000.0)
    }

    /// Depth of a world-space point matching the `t` metric returned by [`Self::screen_to_world_ray`].
    #[inline]
    pub fn view_depth_world(&self, point_world: Vec3) -> f64 {
        match self.projection {
            ProjectionMode::Perspective => point_world.distance_3d(self.eye_world()),
            ProjectionMode::Orthographic => {
                let (forward, _, _) = self.basis_rtc();
                let near_origin_rtc = self.target_rtc - forward * self.ortho_half_depth();
                let p_rtc = DVec3::new(
                    point_world.x - self.project_origin[0],
                    point_world.y - self.project_origin[1],
                    point_world.z - self.project_origin[2],
                );
                (p_rtc - near_origin_rtc).dot(forward)
            }
        }
    }

    /// Update `project_origin` while preserving the camera's world-space target position.
    pub fn set_project_origin(&mut self, new_origin: [f64; 3]) -> Result<(), RenderError> {
        if !new_origin.iter().all(|v| v.is_finite()) {
            return Err(RenderError::InvalidOrigin(
                new_origin[0],
                new_origin[1],
                new_origin[2],
            ));
        }
        let world_target = self.target_world();
        self.project_origin = new_origin;
        self.target_rtc = DVec3::new(
            world_target.x - new_origin[0],
            world_target.y - new_origin[1],
            world_target.z - new_origin[2],
        );
        Ok(())
    }

    /// Camera eye position in RTC `f64` space.
    #[inline]
    pub fn eye_rtc(&self) -> DVec3 {
        let cp = self.pitch_rad.cos();
        let sp = self.pitch_rad.sin();
        let sy = self.yaw_rad.sin();
        let cy = self.yaw_rad.cos();
        let offset = DVec3::new(cp * sy, -cp * cy, sp) * self.distance;
        self.target_rtc + offset
    }

    /// Camera eye position in full `f64` UTM world space.
    #[inline]
    pub fn eye_world(&self) -> Vec3 {
        let e = self.eye_rtc();
        Vec3::new(
            self.project_origin[0] + e.x,
            self.project_origin[1] + e.y,
            self.project_origin[2] + e.z,
        )
    }

    /// Orbit target position in full `f64` UTM world space.
    #[inline]
    pub fn target_world(&self) -> Vec3 {
        Vec3::new(
            self.project_origin[0] + self.target_rtc.x,
            self.project_origin[1] + self.target_rtc.y,
            self.project_origin[2] + self.target_rtc.z,
        )
    }

    /// Orthonormal camera basis `(forward, right, up)` in RTC `f64` space.
    #[inline]
    pub fn basis_rtc(&self) -> (DVec3, DVec3, DVec3) {
        let eye = self.eye_rtc();
        let forward = (self.target_rtc - eye).normalize();
        let right = forward.cross(DVec3::Z).normalize();
        let up = right.cross(forward).normalize();
        (forward, right, up)
    }

    /// Orbit around `target_rtc` by `delta_yaw_rad` and `delta_pitch_rad`.
    pub fn orbit(&mut self, delta_yaw_rad: f64, delta_pitch_rad: f64) {
        if delta_yaw_rad.is_finite() {
            self.yaw_rad = (self.yaw_rad + delta_yaw_rad).rem_euclid(std::f64::consts::TAU);
        }
        if delta_pitch_rad.is_finite() {
            self.pitch_rad =
                (self.pitch_rad + delta_pitch_rad).clamp(-MAX_PITCH_RAD, MAX_PITCH_RAD);
        }
    }

    /// Orbit the camera rig rigidly around an arbitrary `f64` `pivot_rtc` point.
    ///
    /// Preserves the pivot's screen position and distance from the camera eye even after panning
    /// `target_rtc` away from the pivot. Degenerates identically to [`Self::orbit`] when
    /// `pivot_rtc == self.target_rtc`.
    pub fn orbit_around_pivot_rtc(
        &mut self,
        pivot_rtc: DVec3,
        delta_yaw_rad: f64,
        delta_pitch_rad: f64,
    ) {
        if !pivot_rtc.is_finite() {
            self.orbit(delta_yaw_rad, delta_pitch_rad);
            return;
        }
        let (forward0, right0, up0) = self.basis_rtc();
        let v = self.target_rtc - pivot_rtc;
        let vx = v.dot(right0);
        let vy = v.dot(up0);
        let vz = v.dot(-forward0);

        self.orbit(delta_yaw_rad, delta_pitch_rad);

        let (forward1, right1, up1) = self.basis_rtc();
        self.target_rtc = pivot_rtc + right1 * vx + up1 * vy + (-forward1) * vz;
    }

    /// Pan target in camera's right/up plane by distances in meters.
    pub fn pan(&mut self, delta_right_m: f64, delta_up_m: f64) {
        if !delta_right_m.is_finite() || !delta_up_m.is_finite() {
            return;
        }
        let (_forward, right, up) = self.basis_rtc();
        self.target_rtc += right * delta_right_m + up * delta_up_m;
    }

    /// Pan target from screen-space pixel deltas `(dx_px, dy_px)` at the target depth plane.
    pub fn pan_screen(&mut self, dx_px: f64, dy_px: f64, viewport_height: f64) {
        if !dx_px.is_finite()
            || !dy_px.is_finite()
            || !viewport_height.is_finite()
            || viewport_height <= 0.0
        {
            return;
        }
        let world_height_at_target = 2.0 * self.distance * (0.5 * self.fov_y_rad).tan();
        let meters_per_px = world_height_at_target / viewport_height;
        self.pan(-dx_px * meters_per_px, dy_px * meters_per_px);
    }

    /// Multiplicative zoom (`factor < 1.0` zooms in, `factor > 1.0` zooms out).
    pub fn zoom(&mut self, factor: f64) {
        if factor.is_finite() && factor > 0.0 {
            self.distance = (self.distance * factor).clamp(MIN_CAMERA_DISTANCE, 1_000_000.0);
        }
    }

    /// Multiplicative zoom anchored at viewport-local pixel `(screen_x, screen_y)` so the
    /// world point under the cursor stays at the same screen position.
    ///
    /// In `Perspective` mode, an optional `anchor_world` (e.g. a raycast surface hit under the
    /// cursor) is used as the 3D zoom center when it lies in front of the eye; otherwise the
    /// anchor falls back to the target depth plane. In `Orthographic` mode, target-plane shift
    /// preserves screen position for every depth along the cursor ray.
    pub fn zoom_at_screen(
        &mut self,
        factor: f64,
        screen_x: f64,
        screen_y: f64,
        viewport_width: f64,
        viewport_height: f64,
        anchor_world: Option<Vec3>,
    ) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        if !screen_x.is_finite()
            || !screen_y.is_finite()
            || !viewport_width.is_finite()
            || !viewport_height.is_finite()
            || viewport_width <= 0.0
            || viewport_height <= 0.0
        {
            self.zoom(factor);
            return;
        }

        let old_distance = self.distance;
        let new_distance = (old_distance * factor).clamp(MIN_CAMERA_DISTANCE, 1_000_000.0);
        if !old_distance.is_finite()
            || old_distance <= 0.0
            || (new_distance - old_distance).abs() <= f64::EPSILON
        {
            self.distance = new_distance;
            return;
        }

        let (forward, right, up) = self.basis_rtc();

        if self.projection == ProjectionMode::Perspective {
            if let Some(anchor) = anchor_world.filter(|p| p.is_finite()) {
                let anchor_rtc = DVec3::new(
                    anchor.x - self.project_origin[0],
                    anchor.y - self.project_origin[1],
                    anchor.z - self.project_origin[2],
                );
                if (anchor_rtc - self.eye_rtc()).dot(forward) > 0.0 {
                    let effective_factor = new_distance / old_distance;
                    self.target_rtc =
                        anchor_rtc + (self.target_rtc - anchor_rtc) * effective_factor;
                    self.distance = new_distance;
                    return;
                }
            }
        }

        let ndc_x = (2.0 * screen_x / viewport_width) - 1.0;
        let ndc_y = 1.0 - (2.0 * screen_y / viewport_height);
        let aspect = viewport_width / viewport_height;
        let half_h0 = self.ortho_half_height();
        self.distance = new_distance;
        let half_h1 = self.ortho_half_height();
        let delta_h = half_h0 - half_h1;
        let delta_w = delta_h * aspect;
        self.target_rtc += right * (ndc_x * delta_w) + up * (ndc_y * delta_h);
    }

    /// Orient camera to perpendicular top-down plan view with North (`+Y`) up and East (`+X`) right.
    pub fn set_top_view_north_up(&mut self) {
        self.set_orientation(ViewOrientation::Top);
    }

    /// Orient camera to a standard orthogonal or cardinal isometric preset while preserving
    /// `target_rtc` and `distance`.
    pub fn set_orientation(&mut self, orientation: ViewOrientation) {
        let (yaw, pitch) = orientation.yaw_pitch_rad();
        self.yaw_rad = yaw;
        self.pitch_rad = pitch.clamp(-MAX_PITCH_RAD, MAX_PITCH_RAD);
    }

    /// Set the orbit target from full `f64` UTM world coordinates `[E, N, Z]`.
    pub fn set_target_world(&mut self, target_world: [f64; 3]) -> Result<(), RenderError> {
        if !target_world.iter().all(|v| v.is_finite()) {
            return Err(RenderError::InvalidCameraParameter(
                "target_world must be finite",
            ));
        }
        self.target_rtc = DVec3::new(
            target_world[0] - self.project_origin[0],
            target_world[1] - self.project_origin[1],
            target_world[2] - self.project_origin[2],
        );
        Ok(())
    }

    /// Frame a world-space `Aabb3` tightly inside the viewport with a thin margin and adjust
    /// `near`/`far` using the camera's current orientation.
    pub fn fit_to_bounds(&mut self, world_aabb: Aabb3, aspect: f64) -> Result<(), RenderError> {
        if !aspect.is_finite() || aspect <= 0.0 {
            return Err(RenderError::InvalidCameraParameter(
                "aspect must be finite and > 0",
            ));
        }
        if !world_aabb.min.is_finite() || !world_aabb.max.is_finite() {
            return Err(RenderError::InvalidCameraParameter("aabb must be finite"));
        }

        let center_world = DVec3::new(
            0.5 * (world_aabb.min.x + world_aabb.max.x),
            0.5 * (world_aabb.min.y + world_aabb.max.y),
            0.5 * (world_aabb.min.z + world_aabb.max.z),
        );
        self.target_rtc = DVec3::new(
            center_world.x - self.project_origin[0],
            center_world.y - self.project_origin[1],
            center_world.z - self.project_origin[2],
        );

        let half = DVec3::new(
            0.5 * (world_aabb.max.x - world_aabb.min.x).abs(),
            0.5 * (world_aabb.max.y - world_aabb.min.y).abs(),
            0.5 * (world_aabb.max.z - world_aabb.min.z).abs(),
        );
        let radius = half.length().max(1.0);
        let near = (radius * 0.001).clamp(0.05, 5.0);
        let tan_half_y = (0.5 * self.fov_y_rad).tan().max(1e-4);
        let tan_half_x = (tan_half_y * aspect).max(1e-4);
        let (forward, right, up) = self.basis_rtc();
        let back = -forward;

        // Thin 5% viewport buffer so all 8 AABB corners fit tightly inside the frustum.
        const FIT_BUFFER: f64 = 1.05;
        let mut required_dist = if half.length() < 1e-6 {
            (1.0 / tan_half_y.min(tan_half_x)) * FIT_BUFFER
        } else {
            MIN_CAMERA_DISTANCE
        };

        for sx in [-1.0_f64, 1.0_f64] {
            for sy in [-1.0_f64, 1.0_f64] {
                for sz in [-1.0_f64, 1.0_f64] {
                    let offset = DVec3::new(sx * half.x, sy * half.y, sz * half.z);
                    let rx = offset.dot(right).abs();
                    let ry = offset.dot(up).abs();
                    let rz = offset.dot(back);
                    let d_xy = (rx / tan_half_x).max(ry / tan_half_y) * FIT_BUFFER;
                    let corner_dist = match self.projection {
                        ProjectionMode::Perspective => rz + d_xy.max(near * 1.2),
                        ProjectionMode::Orthographic => d_xy,
                    };
                    required_dist = required_dist.max(corner_dist);
                }
            }
        }

        self.distance = required_dist.max(MIN_CAMERA_DISTANCE);
        self.near = near;
        self.far = (self.distance + radius * 10.0).max(self.near + 100.0);
        Ok(())
    }

    /// Right-handed view matrix in `f64` RTC space (`+X = right`, `+Y = up`, `-Z = forward`).
    #[inline]
    pub fn view_matrix_f64(&self) -> DMat4 {
        let eye = self.eye_rtc();
        let (forward, right, up) = self.basis_rtc();
        let back = -forward;
        DMat4::from_cols(
            DVec4::new(right.x, up.x, back.x, 0.0),
            DVec4::new(right.y, up.y, back.y, 0.0),
            DVec4::new(right.z, up.z, back.z, 0.0),
            DVec4::new(-right.dot(eye), -up.dot(eye), -back.dot(eye), 1.0),
        )
    }

    /// Finite reverse-Z projection matrix (`f64`):
    /// maps `near -> 1.0` and `far -> 0.0` in `wgpu` NDC `[0, 1]`.
    pub fn projection_reverse_z_f64(&self, aspect: f64) -> Result<DMat4, RenderError> {
        if !aspect.is_finite() || aspect <= 0.0 {
            return Err(RenderError::InvalidCameraParameter(
                "aspect must be finite and > 0",
            ));
        }
        if !self.fov_y_rad.is_finite()
            || self.fov_y_rad <= 0.0
            || self.fov_y_rad >= std::f64::consts::PI
        {
            return Err(RenderError::InvalidCameraParameter(
                "fov_y_rad must be in (0, pi)",
            ));
        }
        if !self.near.is_finite()
            || !self.far.is_finite()
            || self.near <= 0.0
            || self.far <= self.near
        {
            return Err(RenderError::InvalidCameraParameter(
                "near/far must satisfy 0 < near < far",
            ));
        }

        match self.projection {
            ProjectionMode::Perspective => {
                let f = 1.0 / (0.5 * self.fov_y_rad).tan();
                let denom = self.far - self.near;
                let a = self.near / denom;
                let b = (self.near * self.far) / denom;

                Ok(DMat4::from_cols(
                    DVec4::new(f / aspect, 0.0, 0.0, 0.0),
                    DVec4::new(0.0, f, 0.0, 0.0),
                    DVec4::new(0.0, 0.0, a, -1.0),
                    DVec4::new(0.0, 0.0, b, 0.0),
                ))
            }
            ProjectionMode::Orthographic => {
                let half_h = self.ortho_half_height();
                let half_w = half_h * aspect;
                let half_d = self.ortho_half_depth();
                let inv_2d = 1.0 / (2.0 * half_d);

                Ok(DMat4::from_cols(
                    DVec4::new(1.0 / half_w, 0.0, 0.0, 0.0),
                    DVec4::new(0.0, 1.0 / half_h, 0.0, 0.0),
                    DVec4::new(0.0, 0.0, inv_2d, 0.0),
                    DVec4::new(0.0, 0.0, (self.distance + half_d) * inv_2d, 1.0),
                ))
            }
        }
    }

    /// Combined reverse-Z view-projection matrix in `f64` RTC space.
    pub fn view_proj_reverse_z_f64(&self, aspect: f64) -> Result<DMat4, RenderError> {
        Ok(self.projection_reverse_z_f64(aspect)? * self.view_matrix_f64())
    }

    /// Extract the 6 `f64` frustum planes in RTC space for CPU chunk culling.
    pub fn frustum_f64(&self, aspect: f64) -> Result<Frustum64, RenderError> {
        let vp = self.view_proj_reverse_z_f64(aspect)?;
        Ok(Frustum64::from_view_proj_reverse_z(vp))
    }

    /// Build the GPU uniform struct (downcasting `DMat4` to `f32` only at the GPU boundary).
    pub fn to_uniform(&self, aspect: f64) -> Result<CameraUniform, RenderError> {
        let vp64 = self.view_proj_reverse_z_f64(aspect)?;
        let vp32 = vp64.as_mat4();
        // In Orthographic mode, place eye_rtc on the near plane so shader view_dir stays
        // in front of all visible geometry even when zoomed in past target_rtc.
        let eye = match self.projection {
            ProjectionMode::Perspective => self.eye_rtc(),
            ProjectionMode::Orthographic => {
                let (forward, _, _) = self.basis_rtc();
                self.target_rtc - forward * self.ortho_half_depth()
            }
        };
        let mesh_bias_scale = match self.projection {
            ProjectionMode::Perspective => 1.0_f32,
            ProjectionMode::Orthographic => {
                // Keep max coplanar mesh tie-break <= ~2 mm in linear Orthographic depth.
                let target_depth_bias = 0.002 / (2.0 * self.ortho_half_depth());
                ((target_depth_bias as f32) / crate::mesh_gpu::MAX_MESH_ORDER_DEPTH_BIAS)
                    .clamp(0.0, 1.0)
            }
        };
        let light = DVec3::new(0.45, -0.35, 0.82).normalize();
        Ok(CameraUniform {
            view_proj: vp32.to_cols_array_2d(),
            eye_rtc: [eye.x as f32, eye.y as f32, eye.z as f32, mesh_bias_scale],
            light_dir_ambient: [light.x as f32, light.y as f32, light.z as f32, 0.28],
        })
    }

    /// Generate an exact `f64` world-space picking [`Ray3D`] from screen pixel coordinates
    /// `(screen_x, screen_y)` where `(0, 0)` is top-left of the viewport.
    ///
    /// Output is directly compatible with `havex_geom::raycast_nearest` and `raycast_nearest_multi`.
    pub fn screen_to_world_ray(
        &self,
        screen_x: f64,
        screen_y: f64,
        viewport_width: f64,
        viewport_height: f64,
    ) -> Result<Ray3D, RenderError> {
        if !viewport_width.is_finite()
            || !viewport_height.is_finite()
            || viewport_width <= 0.0
            || viewport_height <= 0.0
        {
            return Err(RenderError::InvalidCameraParameter(
                "viewport dimensions must be finite and > 0",
            ));
        }
        if !screen_x.is_finite() || !screen_y.is_finite() {
            return Err(RenderError::InvalidCameraParameter(
                "screen coordinates must be finite",
            ));
        }

        let ndc_x = (2.0 * screen_x / viewport_width) - 1.0;
        let ndc_y = 1.0 - (2.0 * screen_y / viewport_height);
        let aspect = viewport_width / viewport_height;
        let (forward, right, up) = self.basis_rtc();

        match self.projection {
            ProjectionMode::Perspective => {
                let tan_half_y = (0.5 * self.fov_y_rad).tan();
                let dir =
                    (forward + right * (ndc_x * aspect * tan_half_y) + up * (ndc_y * tan_half_y))
                        .normalize();
                let origin_world = self.eye_world();
                Ok(Ray3D::new(origin_world, Vec3::new(dir.x, dir.y, dir.z))?)
            }
            ProjectionMode::Orthographic => {
                let half_h = self.ortho_half_height();
                let half_w = half_h * aspect;
                let near_origin_rtc = self.target_rtc - forward * self.ortho_half_depth()
                    + right * (ndc_x * half_w)
                    + up * (ndc_y * half_h);
                let origin_world = Vec3::new(
                    self.project_origin[0] + near_origin_rtc.x,
                    self.project_origin[1] + near_origin_rtc.y,
                    self.project_origin[2] + near_origin_rtc.z,
                );
                Ok(Ray3D::new(
                    origin_world,
                    Vec3::new(forward.x, forward.y, forward.z),
                )?)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orthographic_reverse_z_maps_near_target_far_and_matches_perspective_scale(
    ) -> Result<(), RenderError> {
        let mut cam = Camera64::new([500_000.0, 9_800_000.0, 100.0])?;
        let aspect = 16.0 / 9.0;
        let (forward, right, up) = cam.basis_rtc();

        // Point offset 25 m right & 15 m up on the target plane should project to the exact
        // same NDC in both Perspective and Orthographic (zero jump on toggle).
        let p_on_target = cam.target_rtc + right * 25.0 + up * 15.0;

        cam.projection = ProjectionMode::Perspective;
        let vp_persp = cam.view_proj_reverse_z_f64(aspect)?;
        let c_persp = vp_persp * DVec4::new(p_on_target.x, p_on_target.y, p_on_target.z, 1.0);
        let ndc_persp = c_persp.truncate() / c_persp.w;

        cam.projection = ProjectionMode::Orthographic;
        let vp_ortho = cam.view_proj_reverse_z_f64(aspect)?;
        let c_ortho = vp_ortho * DVec4::new(p_on_target.x, p_on_target.y, p_on_target.z, 1.0);
        assert!((c_ortho.w - 1.0).abs() < 1e-12);
        assert!((c_ortho.x - ndc_persp.x).abs() < 1e-12);
        assert!((c_ortho.y - ndc_persp.y).abs() < 1e-12);
        assert!((c_ortho.z - 0.5).abs() < 1e-12);

        // Points closer or farther along forward keep identical screen XY (no foreshortening).
        let p_closer = p_on_target - forward * 400.0;
        let p_farther = p_on_target + forward * 400.0;
        let c_closer = vp_ortho * DVec4::new(p_closer.x, p_closer.y, p_closer.z, 1.0);
        let c_farther = vp_ortho * DVec4::new(p_farther.x, p_farther.y, p_farther.z, 1.0);
        assert!((c_closer.x - c_ortho.x).abs() < 1e-12);
        assert!((c_closer.y - c_ortho.y).abs() < 1e-12);
        assert!((c_farther.x - c_ortho.x).abs() < 1e-12);
        assert!((c_farther.y - c_ortho.y).abs() < 1e-12);
        assert!(c_closer.z > c_ortho.z && c_ortho.z > c_farther.z);

        // Near -> 1.0, Far -> 0.0 in reverse-Z.
        let half_d = cam.ortho_half_depth();
        let p_near = cam.target_rtc - forward * half_d;
        let p_far = cam.target_rtc + forward * half_d;
        let c_near = vp_ortho * DVec4::new(p_near.x, p_near.y, p_near.z, 1.0);
        let c_far = vp_ortho * DVec4::new(p_far.x, p_far.y, p_far.z, 1.0);
        assert!((c_near.z - 1.0).abs() < 1e-12);
        assert!(c_far.z.abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn orthographic_screen_rays_are_parallel_and_hit_target_on_utm_coords(
    ) -> Result<(), RenderError> {
        let origin = [542_100.0, 9_876_500.0, 120.0];
        let mut cam = Camera64::new(origin)?;
        cam.projection = ProjectionMode::Orthographic;

        let r_center = cam.screen_to_world_ray(400.0, 300.0, 800.0, 600.0)?;
        let r_corner = cam.screen_to_world_ray(100.0, 150.0, 800.0, 600.0)?;

        // Parallel directions.
        assert!((r_center.direction.x - r_corner.direction.x).abs() < 1e-12);
        assert!((r_center.direction.y - r_corner.direction.y).abs() < 1e-12);
        assert!((r_center.direction.z - r_corner.direction.z).abs() < 1e-12);

        // Center ray passes exactly through target_world at t == view_depth_world(target_world).
        let target = cam.target_world();
        let depth = cam.view_depth_world(target);
        let hit = Vec3::new(
            r_center.origin.x + r_center.direction.x * depth,
            r_center.origin.y + r_center.direction.y * depth,
            r_center.origin.z + r_center.direction.z * depth,
        );
        assert!(hit.distance_3d(target) < 1e-9);
        Ok(())
    }

    #[test]
    fn orthographic_frustum_culling_accepts_inside_and_rejects_outside() -> Result<(), RenderError>
    {
        let mut cam = Camera64::new([500_000.0, 9_800_000.0, 0.0])?;
        cam.projection = ProjectionMode::Orthographic;
        let frustum = cam.frustum_f64(16.0 / 9.0)?;

        assert!(frustum.intersects_aabb_rtc([-10.0, -10.0, -10.0], [10.0, 10.0, 10.0]));
        assert!(!frustum.intersects_aabb_rtc([50_000.0, 50_000.0, 0.0], [50_100.0, 50_100.0, 10.0]));
        Ok(())
    }

    #[test]
    fn view_orientations_place_eye_in_expected_cardinal_quadrants() -> Result<(), RenderError> {
        let mut cam = Camera64::new([500_000.0, 9_800_000.0, 100.0])?;
        cam.distance = 100.0;

        cam.set_orientation(ViewOrientation::Top);
        assert!(cam.eye_rtc().z > 99.0);

        cam.set_orientation(ViewOrientation::Bottom);
        assert!(cam.eye_rtc().z < -99.0);

        cam.set_orientation(ViewOrientation::Front);
        assert!(cam.eye_rtc().y < -99.0 && cam.eye_rtc().z.abs() < 1e-9);

        cam.set_orientation(ViewOrientation::Back);
        assert!(cam.eye_rtc().y > 99.0 && cam.eye_rtc().z.abs() < 1e-9);

        cam.set_orientation(ViewOrientation::Left);
        assert!(cam.eye_rtc().x < -99.0 && cam.eye_rtc().z.abs() < 1e-9);

        cam.set_orientation(ViewOrientation::Right);
        assert!(cam.eye_rtc().x > 99.0 && cam.eye_rtc().z.abs() < 1e-9);

        cam.set_orientation(ViewOrientation::Ne);
        assert!(cam.eye_rtc().x > 0.0 && cam.eye_rtc().y > 0.0 && cam.eye_rtc().z > 0.0);

        cam.set_orientation(ViewOrientation::Nw);
        assert!(cam.eye_rtc().x < 0.0 && cam.eye_rtc().y > 0.0 && cam.eye_rtc().z > 0.0);

        cam.set_orientation(ViewOrientation::Se);
        assert!(cam.eye_rtc().x > 0.0 && cam.eye_rtc().y < 0.0 && cam.eye_rtc().z > 0.0);

        cam.set_orientation(ViewOrientation::Sw);
        assert!(cam.eye_rtc().x < 0.0 && cam.eye_rtc().y < 0.0 && cam.eye_rtc().z > 0.0);

        // set_target_world roundtrip on large UTM coordinates.
        let utm = [542_345.678, 9_876_543.210, 123.456];
        cam.set_target_world(utm)?;
        let rt = cam.target_world();
        assert!((rt.x - utm[0]).abs() < 1e-9);
        assert!((rt.y - utm[1]).abs() < 1e-9);
        assert!((rt.z - utm[2]).abs() < 1e-9);
        Ok(())
    }

    #[test]
    fn zoom_at_screen_keeps_cursor_point_fixed_in_perspective_and_ortho() -> Result<(), RenderError>
    {
        let origin = [542_100.0, 9_876_500.0, 120.0];
        let vw = 1280.0;
        let vh = 720.0;
        let aspect = vw / vh;
        let sx = 940.0;
        let sy = 210.0;
        let ndc_x = (2.0 * sx / vw) - 1.0;
        let ndc_y = 1.0 - (2.0 * sy / vh);

        // 1. Perspective without surface hit (target-plane anchor).
        let mut cam = Camera64::new(origin)?;
        cam.projection = ProjectionMode::Perspective;
        let (_, right, up) = cam.basis_rtc();
        let half_h = cam.ortho_half_height();
        let p_plane_rtc =
            cam.target_rtc + right * (ndc_x * half_h * aspect) + up * (ndc_y * half_h);

        cam.zoom_at_screen(0.65, sx, sy, vw, vh, None);
        let vp = cam.view_proj_reverse_z_f64(aspect)?;
        let clip = vp * DVec4::new(p_plane_rtc.x, p_plane_rtc.y, p_plane_rtc.z, 1.0);
        let proj = clip.truncate() / clip.w;
        assert!((proj.x - ndc_x).abs() < 1e-11);
        assert!((proj.y - ndc_y).abs() < 1e-11);

        // 2. Perspective with 3D surface anchor at a different depth than target_rtc.
        let mut cam_anchor = Camera64::new(origin)?;
        cam_anchor.projection = ProjectionMode::Perspective;
        let ray = cam_anchor.screen_to_world_ray(sx, sy, vw, vh)?;
        let anchor_world = Vec3::new(
            ray.origin.x + ray.direction.x * 730.0,
            ray.origin.y + ray.direction.y * 730.0,
            ray.origin.z + ray.direction.z * 730.0,
        );
        let anchor_rtc = DVec3::new(
            anchor_world.x - origin[0],
            anchor_world.y - origin[1],
            anchor_world.z - origin[2],
        );
        let orig_target = cam_anchor.target_rtc;
        let orig_dist = cam_anchor.distance;

        cam_anchor.zoom_at_screen(0.6, sx, sy, vw, vh, Some(anchor_world));
        let vp_a = cam_anchor.view_proj_reverse_z_f64(aspect)?;
        let clip_a = vp_a * DVec4::new(anchor_rtc.x, anchor_rtc.y, anchor_rtc.z, 1.0);
        let proj_a = clip_a.truncate() / clip_a.w;
        assert!((proj_a.x - ndc_x).abs() < 1e-11);
        assert!((proj_a.y - ndc_y).abs() < 1e-11);

        // Symmetric zoom-out restores original camera state.
        cam_anchor.zoom_at_screen(1.0 / 0.6, sx, sy, vw, vh, Some(anchor_world));
        assert!((cam_anchor.distance - orig_dist).abs() < 1e-9);
        assert!((cam_anchor.target_rtc - orig_target).length() < 1e-9);

        // 3. Orthographic preserves screen position for arbitrary depth along cursor ray.
        let mut cam_ortho = Camera64::new(origin)?;
        cam_ortho.projection = ProjectionMode::Orthographic;
        let ray_o = cam_ortho.screen_to_world_ray(sx, sy, vw, vh)?;
        let pt_o_world = Vec3::new(
            ray_o.origin.x + ray_o.direction.x * 4_200.0,
            ray_o.origin.y + ray_o.direction.y * 4_200.0,
            ray_o.origin.z + ray_o.direction.z * 4_200.0,
        );
        let pt_o_rtc = DVec3::new(
            pt_o_world.x - origin[0],
            pt_o_world.y - origin[1],
            pt_o_world.z - origin[2],
        );
        cam_ortho.zoom_at_screen(0.5, sx, sy, vw, vh, None);
        let vp_o = cam_ortho.view_proj_reverse_z_f64(aspect)?;
        let clip_o = vp_o * DVec4::new(pt_o_rtc.x, pt_o_rtc.y, pt_o_rtc.z, 1.0);
        assert!((clip_o.x - ndc_x).abs() < 1e-11);
        assert!((clip_o.y - ndc_y).abs() < 1e-11);

        // 4. Clamped minimum distance does not drift target_rtc.
        let mut cam_min = Camera64::new(origin)?;
        cam_min.distance = MIN_CAMERA_DISTANCE;
        let t0 = cam_min.target_rtc;
        cam_min.zoom_at_screen(0.5, sx, sy, vw, vh, None);
        assert!((cam_min.target_rtc - t0).length() < 1e-12);
        Ok(())
    }
}
