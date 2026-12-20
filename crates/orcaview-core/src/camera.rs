use glam::{Mat4, Quat, Vec2, Vec3};

use crate::{Atom, AtomId, Structure};

#[derive(Debug, Clone, Copy)]
pub struct Ray {
    pub origin: Vec3,
    pub direction: Vec3,
}

/// Zero-inertia quaternion Trackball camera.
/// Rotation is always free (no gimbal lock, no damping/drift on release).
#[derive(Debug, Clone)]
pub struct TrackballCamera {
    pub target: Vec3,
    pub distance: f32,
    pub orientation: Quat,
    pub fov_y_radians: f32,
    pub near: f32,
    pub far: f32,
    pub orthographic: bool,
}

impl Default for TrackballCamera {
    fn default() -> Self {
        Self {
            target: Vec3::ZERO,
            distance: 12.0,
            orientation: Quat::IDENTITY,
            fov_y_radians: 40.0_f32.to_radians(),
            near: 0.1,
            far: 500.0,
            orthographic: false,
        }
    }
}

impl TrackballCamera {
    pub fn eye_position(&self) -> Vec3 {
        self.target + self.orientation * Vec3::new(0.0, 0.0, self.distance)
    }

    pub fn view_matrix(&self) -> Mat4 {
        let eye = self.eye_position();
        let up = self.orientation * Vec3::Y;
        Mat4::look_at_rh(eye, self.target, up)
    }

    pub fn projection_matrix(&self, aspect: f32) -> Mat4 {
        let aspect = aspect.max(0.01);
        if self.orthographic {
            let half_h = self.distance * (self.fov_y_radians * 0.5).tan();
            let half_w = half_h * aspect;
            Mat4::orthographic_rh(-half_w, half_w, -half_h, half_h, -self.far, self.far)
        } else {
            Mat4::perspective_rh(self.fov_y_radians, aspect, self.near, self.far)
        }
    }

    /// Rotate around camera-local X/Y axes from pixel delta (normalized by viewport height).
    pub fn rotate_delta(&mut self, delta_px: Vec2, viewport_height: f32) {
        let scale = std::f32::consts::PI / viewport_height.max(1.0);
        let yaw = Quat::from_axis_angle(Vec3::Y, -delta_px.x * scale);
        let pitch = Quat::from_axis_angle(Vec3::X, -delta_px.y * scale);
        self.orientation = (self.orientation * yaw * pitch).normalize();
    }

    /// Pan target parallel to the view plane.
    pub fn pan_delta(&mut self, delta_px: Vec2, viewport_height: f32) {
        let world_per_px =
            2.0 * self.distance * (self.fov_y_radians * 0.5).tan() / viewport_height.max(1.0);
        let right = self.orientation * Vec3::X;
        let up = self.orientation * Vec3::Y;
        self.target += (-right * delta_px.x + up * delta_px.y) * world_per_px;
    }

    /// Zoom toward an anchor point (e.g., raycast hit point, or `self.target` if hovering background).
    pub fn zoom_toward(&mut self, zoom_factor: f32, anchor: Option<Vec3>) {
        let factor = zoom_factor.clamp(0.1, 10.0);
        let new_dist = (self.distance * factor).clamp(1.0, 400.0);
        if let Some(p) = anchor {
            let ratio = 1.0 - (new_dist / self.distance);
            self.target = self.target.lerp(p, ratio);
        }
        self.distance = new_dist;
    }

    pub fn frame_structure(&mut self, structure: &Structure) {
        if structure.atom_count() == 0 {
            self.target = Vec3::ZERO;
            self.distance = 12.0;
            return;
        }
        let center = structure.centroid();
        let max_r = structure
            .atoms()
            .iter()
            .map(|a| a.position.distance(center))
            .fold(1.5_f32, f32::max);
        self.target = center;
        self.distance = (max_r / (self.fov_y_radians * 0.5).sin()).max(4.0) * 1.15;
    }

    /// Generate a world-space picking ray from viewport pixel coordinates (origin top-left).
    pub fn ray_from_screen(&self, cursor_px: Vec2, viewport_size: Vec2) -> Ray {
        let ndc_x = (2.0 * cursor_px.x / viewport_size.x.max(1.0)) - 1.0;
        let ndc_y = 1.0 - (2.0 * cursor_px.y / viewport_size.y.max(1.0));
        let aspect = viewport_size.x / viewport_size.y.max(1.0);
        let inv_vp = (self.projection_matrix(aspect) * self.view_matrix()).inverse();

        let near = inv_vp.project_point3(Vec3::new(ndc_x, ndc_y, 0.0));
        let far = inv_vp.project_point3(Vec3::new(ndc_x, ndc_y, 1.0));
        let origin = if self.orthographic {
            near
        } else {
            self.eye_position()
        };
        Ray {
            origin,
            direction: (far - near).normalize_or_zero(),
        }
    }
}

/// CPU-side ray-sphere atom picking (zero GPU readback, microsecond latency for small/medium systems;
/// replace linear scan with BVH/grid acceleration for 50k-atom proteins).
pub fn pick_atom(structure: &Structure, ray: Ray, radius_scale: f32) -> Option<(AtomId, Vec3)> {
    pick_atom_with(structure, ray, radius_scale, |_| true)
}

/// `pick_atom` that skips atoms for which `visible` is false, so hidden atoms cannot be picked.
pub fn pick_atom_with(
    structure: &Structure,
    ray: Ray,
    radius_scale: f32,
    visible: impl Fn(&Atom) -> bool,
) -> Option<(AtomId, Vec3)> {
    let mut best_t = f32::INFINITY;
    let mut best_hit = None;

    for atom in structure.atoms() {
        if !visible(atom) {
            continue;
        }
        let r = (atom.element.covalent_radius() * radius_scale).max(0.25);
        let oc = ray.origin - atom.position;
        let b = oc.dot(ray.direction);
        let c = oc.length_squared() - r * r;
        let disc = b * b - c;
        if disc >= 0.0 {
            let t = -b - disc.sqrt();
            if t > 0.0 && t < best_t {
                best_t = t;
                best_hit = Some((atom.id, ray.origin + ray.direction * t));
            }
        }
    }
    best_hit
}
