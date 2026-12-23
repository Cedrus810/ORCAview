use glam::{DMat3, DQuat, DVec3};

/// Rigid motion that places one point set onto another.
#[derive(Debug, Clone, Copy)]
pub struct Superposition {
    rotation: DMat3,
    mobile_center: DVec3,
    target_center: DVec3,
}

impl Superposition {
    /// Least-squares fit of `mobile` onto `target` (Horn's quaternion method, never a mirror image).
    /// `None` if the sets are empty or differ in length.
    pub fn fit(mobile: &[DVec3], target: &[DVec3]) -> Option<Self> {
        if mobile.is_empty() || mobile.len() != target.len() {
            return None;
        }
        let n = mobile.len() as f64;
        let mobile_center = mobile.iter().sum::<DVec3>() / n;
        let target_center = target.iter().sum::<DVec3>() / n;
        let mut s = [[0.0_f64; 3]; 3];
        for (m, t) in mobile.iter().zip(target) {
            let (m, t) = ((*m - mobile_center).to_array(), (*t - target_center).to_array());
            for i in 0..3 {
                for j in 0..3 {
                    s[i][j] += m[i] * t[j];
                }
            }
        }
        let [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]] = s;
        let [w, x, y, z] = largest_eigenvector([
            [xx + yy + zz, yz - zy, zx - xz, xy - yx],
            [yz - zy, xx - yy - zz, xy + yx, zx + xz],
            [zx - xz, xy + yx, yy - xx - zz, yz + zy],
            [xy - yx, zx + xz, yz + zy, zz - xx - yy],
        ]);
        Some(Self {
            rotation: DMat3::from_quat(DQuat::from_xyzw(x, y, z, w).normalize()),
            mobile_center,
            target_center,
        })
    }

    pub fn apply(&self, point: DVec3) -> DVec3 {
        self.rotation * (point - self.mobile_center) + self.target_center
    }
}

/// Root-mean-square distance of matching points, without any fitting.
pub fn rmsd(a: &[DVec3], b: &[DVec3]) -> f64 {
    let sum: f64 = a.iter().zip(b).map(|(p, q)| p.distance_squared(*q)).sum();
    (sum / a.len().max(1) as f64).sqrt()
}

/// Cyclic Jacobi diagonalisation of a symmetric 4x4 matrix.
fn largest_eigenvector(mut a: [[f64; 4]; 4]) -> [f64; 4] {
    let mut v = [[0.0_f64; 4]; 4];
    for (i, row) in v.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    let scale: f64 = a.iter().flatten().map(|x| x * x).sum();
    loop {
        let off: f64 = (0..4)
            .flat_map(|p| (p + 1..4).map(move |q| (p, q)))
            .map(|(p, q)| a[p][q] * a[p][q])
            .sum();
        // Off-diagonal part at rounding level relative to the matrix itself.
        if off <= scale * f64::EPSILON * f64::EPSILON {
            break;
        }
        for p in 0..4 {
            for q in p + 1..4 {
                if a[p][q] == 0.0 {
                    continue;
                }
                let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for row in a.iter_mut() {
                    let (rp, rq) = (row[p], row[q]);
                    row[p] = c * rp - s * rq;
                    row[q] = s * rp + c * rq;
                }
                for k in 0..4 {
                    let (pk, qk) = (a[p][k], a[q][k]);
                    a[p][k] = c * pk - s * qk;
                    a[q][k] = s * pk + c * qk;
                }
                for row in v.iter_mut() {
                    let (rp, rq) = (row[p], row[q]);
                    row[p] = c * rp - s * rq;
                    row[q] = s * rp + c * rq;
                }
            }
        }
    }
    let best = (0..4).fold(0, |best, i| if a[i][i] > a[best][best] { i } else { best });
    [v[0][best], v[1][best], v[2][best], v[3][best]]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points() -> Vec<DVec3> {
        vec![
            DVec3::new(0.0, 0.0, 0.0),
            DVec3::new(1.5, 0.1, 0.0),
            DVec3::new(2.0, 1.4, 0.3),
            DVec3::new(-0.4, 0.9, -1.1),
        ]
    }

    #[test]
    fn recovers_a_rigid_motion() {
        let target = points();
        for angle in [0.0, 0.7, 3.0, std::f64::consts::PI] {
            let turn = DQuat::from_axis_angle(DVec3::new(1.0, -2.0, 0.5).normalize(), angle);
            let mobile: Vec<DVec3> = target
                .iter()
                .map(|p| turn * *p + DVec3::new(4.0, -3.0, 9.0))
                .collect();
            let fit = Superposition::fit(&mobile, &target).unwrap();
            let back: Vec<DVec3> = mobile.iter().map(|p| fit.apply(*p)).collect();
            assert!(rmsd(&back, &target) < 1e-9, "angle {angle}");
        }
    }

    #[test]
    fn mirror_image_is_not_superposed() {
        let target = points();
        let mobile: Vec<DVec3> = target.iter().map(|p| DVec3::new(-p.x, p.y, p.z)).collect();
        let fit = Superposition::fit(&mobile, &target).unwrap();
        let back: Vec<DVec3> = mobile.iter().map(|p| fit.apply(*p)).collect();
        assert!(rmsd(&back, &target) > 0.1);
    }

    #[test]
    fn single_atom_and_mismatch() {
        let one = [DVec3::X];
        assert!(Superposition::fit(&one, &[DVec3::Y]).unwrap().apply(DVec3::X).distance(DVec3::Y) < 1e-12);
        assert!(Superposition::fit(&one, &[]).is_none());
    }
}
