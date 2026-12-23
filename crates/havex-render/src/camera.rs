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

/// Full `f64` orbit/pan/zoom 3D camera operating in local RTC space (`X=Easting, Y=Northing, Z=Up`).
///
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
        })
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

    /// Orient camera to perpendicular top-down plan view with North (`+Y`) up and East (`+X`) right.
    pub fn set_top_view_north_up(&mut self) {
        self.yaw_rad = 0.0;
        self.pitch_rad = MAX_PITCH_RAD;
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
                    required_dist = required_dist.max(rz + d_xy.max(near * 1.2));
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

    /// Finite reverse-Z perspective projection matrix (`f64`):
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
        let eye = self.eye_rtc();
        let light = DVec3::new(0.45, -0.35, 0.82).normalize();
        Ok(CameraUniform {
            view_proj: vp32.to_cols_array_2d(),
            eye_rtc: [eye.x as f32, eye.y as f32, eye.z as f32, 1.0],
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
        let tan_half_y = (0.5 * self.fov_y_rad).tan();

        let (forward, right, up) = self.basis_rtc();
        let dir = (forward + right * (ndc_x * aspect * tan_half_y) + up * (ndc_y * tan_half_y))
            .normalize();

        let origin_world = self.eye_world();
        Ok(Ray3D::new(origin_world, Vec3::new(dir.x, dir.y, dir.z))?)
    }
}
