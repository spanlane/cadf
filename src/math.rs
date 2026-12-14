//! Pure `no_std` CAD coordinate math: Arbitrary Axis Algorithm (OCS <-> WCS),
//! extrusion normal canonicalization, and strict `Rigid2D` matrix validation.

use crate::error::{Error, Result};
use crate::schema::DEFAULT_EXTRUSION_NORMAL;

/// Standard CAD Arbitrary Axis Algorithm threshold (`1.0 / 64.0`).
pub const AAA_THRESHOLD: f64 = 1.0 / 64.0;

/// Default tolerance used when comparing extrusion normals to `+Z` or testing non-zero length.
pub const DEFAULT_NORMAL_EPS: f64 = 1e-12;

/// Default tolerance used by [`validate_rigid_2d_matrix`] for `TransformPolicy::Rigid2D`.
pub const RIGID_2D_EPS: f64 = 1e-9;

/// Right-handed orthonormal Object Coordinate System (OCS) basis vectors `(u, v, w)` in WCS.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OcsBasis {
    /// OCS `+X` unit axis expressed in WCS.
    pub u: [f64; 3],
    /// OCS `+Y` unit axis expressed in WCS.
    pub v: [f64; 3],
    /// OCS `+Z` unit normal expressed in WCS.
    pub w: [f64; 3],
}

impl OcsBasis {
    /// Converts this basis into a `(u, v, w)` tuple.
    #[must_use]
    pub const fn as_tuple(self) -> ([f64; 3], [f64; 3], [f64; 3]) {
        (self.u, self.v, self.w)
    }
}

/// Pure `no_std` IEEE-754 absolute value.
#[must_use]
pub(crate) fn abs_f64(x: f64) -> f64 {
    f64::from_bits(x.to_bits() & !(1u64 << 63))
}

/// Pure `no_std` square root for non-negative finite `f64` values.
#[must_use]
pub(crate) fn sqrt_f64(x: f64) -> f64 {
    #[cfg(feature = "std")]
    {
        x.sqrt()
    }
    #[cfg(not(feature = "std"))]
    {
        if x <= 0.0 || !x.is_finite() {
            return if x == 0.0 { 0.0 } else { f64::NAN };
        }
        let mut y = f64::from_bits((x.to_bits() >> 1) + (0x3ff0_0000_0000_0000u64 >> 1));
        for _ in 0..8 {
            y = 0.5 * (y + x / y);
        }
        y
    }
}

/// 3D cross product `a x b`.
#[must_use]
pub(crate) fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// 3D dot product `a . b`.
#[must_use]
pub(crate) fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Normalizes a 3D vector, returning [`DEFAULT_EXTRUSION_NORMAL`] if zero or non-finite.
#[must_use]
pub(crate) fn normalize3(v: [f64; 3]) -> [f64; 3] {
    let len = sqrt_f64(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
    if len == 0.0 || !len.is_finite() {
        DEFAULT_EXTRUSION_NORMAL
    } else {
        [v[0] / len, v[1] / len, v[2] / len]
    }
}

/// Normalizes an extrusion vector to unit length, returning `None` when it is within `eps`
/// of the default `+Z` normal `[0.0, 0.0, 1.0]` (or when `normal` is zero/non-finite).
#[must_use]
pub fn normalize_unit_extrusion(normal: [f64; 3], eps: f64) -> Option<[f64; 3]> {
    let len = sqrt_f64(normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]);
    if len == 0.0 || !len.is_finite() {
        return None;
    }
    let unit = [normal[0] / len, normal[1] / len, normal[2] / len];
    let tol = if eps.is_finite() && eps >= 0.0 {
        eps
    } else {
        0.0
    };
    if abs_f64(unit[0]) <= tol && abs_f64(unit[1]) <= tol && abs_f64(unit[2] - 1.0) <= tol {
        None
    } else {
        Some(unit)
    }
}

/// Computes the orthonormal right-handed OCS basis `(u, v, w)` for `normal` using the
/// standard CAD Arbitrary Axis Algorithm (`AAA_THRESHOLD = 1.0 / 64.0`).
#[must_use]
pub fn arbitrary_axis_basis(normal: [f64; 3]) -> OcsBasis {
    let w = normalize3(normal);
    let ref_axis = if abs_f64(w[0]) < AAA_THRESHOLD && abs_f64(w[1]) < AAA_THRESHOLD {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let u = normalize3(cross3(ref_axis, w));
    let v = normalize3(cross3(w, u));
    OcsBasis { u, v, w }
}

/// Transforms a 3D point from Object Coordinate System (OCS) defined by `normal` into WCS.
#[must_use]
pub fn ocs_to_wcs(point: [f64; 3], normal: [f64; 3]) -> [f64; 3] {
    let OcsBasis { u, v, w } = arbitrary_axis_basis(normal);
    [
        point[0] * u[0] + point[1] * v[0] + point[2] * w[0],
        point[0] * u[1] + point[1] * v[1] + point[2] * w[1],
        point[0] * u[2] + point[1] * v[2] + point[2] * w[2],
    ]
}

/// Transforms a 3D point from World Coordinate System (WCS) into the OCS defined by `normal`.
#[must_use]
pub fn wcs_to_ocs(point: [f64; 3], normal: [f64; 3]) -> [f64; 3] {
    let OcsBasis { u, v, w } = arbitrary_axis_basis(normal);
    [dot3(point, u), dot3(point, v), dot3(point, w)]
}

/// Validates that a row-major 4x4 matrix `matrix` represents a strict planar rigid 2D
/// transformation (proper 2D rotation in XY + XY translation, no Z translation/scale/tilt,
/// no scaling/shearing, no reflection, and affine bottom row `[0, 0, 0, 1]`).
///
/// Rejects invalid matrices with [`Error::InvalidData`].
pub fn validate_rigid_2d_matrix(matrix: [f64; 16], eps: f64) -> Result<()> {
    if !eps.is_finite() || eps < 0.0 {
        return Err(Error::InvalidData(
            "rigid 2D validation tolerance must be finite and non-negative",
        ));
    }
    if matrix.iter().any(|v| !v.is_finite()) {
        return Err(Error::InvalidData(
            "rigid 2D transform matrix contains non-finite value",
        ));
    }
    // Affine bottom row: [0, 0, 0, 1]
    if abs_f64(matrix[12]) > eps
        || abs_f64(matrix[13]) > eps
        || abs_f64(matrix[14]) > eps
        || abs_f64(matrix[15] - 1.0) > eps
    {
        return Err(Error::InvalidData(
            "rigid 2D transform matrix bottom row must be [0, 0, 0, 1]",
        ));
    }
    // Planar Z invariance: no 3D tilt, no Z scale, no Z translation
    if abs_f64(matrix[2]) > eps
        || abs_f64(matrix[6]) > eps
        || abs_f64(matrix[8]) > eps
        || abs_f64(matrix[9]) > eps
        || abs_f64(matrix[11]) > eps
        || abs_f64(matrix[10] - 1.0) > eps
    {
        return Err(Error::InvalidData(
            "rigid 2D transform matrix must preserve Z plane without tilt, scale, or translation",
        ));
    }
    // Orthonormal upper-left 2x2 R = [[m0, m1], [m4, m5]]
    let m0 = matrix[0];
    let m1 = matrix[1];
    let m4 = matrix[4];
    let m5 = matrix[5];
    if abs_f64((m0 * m0 + m4 * m4) - 1.0) > eps
        || abs_f64((m1 * m1 + m5 * m5) - 1.0) > eps
        || abs_f64(m0 * m1 + m4 * m5) > eps
    {
        return Err(Error::InvalidData(
            "rigid 2D transform matrix upper-left 2x2 must be orthonormal",
        ));
    }
    // Proper rotation (det == +1, rejecting reflections/mirrors)
    let det = m0 * m5 - m1 * m4;
    if abs_f64(det - 1.0) > eps {
        return Err(Error::InvalidData(
            "rigid 2D transform matrix must have determinant +1 (reflections are rejected)",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocs_round_trip_matches_aaa() {
        let normals = [
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0 / 128.0, 1.0 / 128.0, 1.0],
            [0.5, -0.3, 0.8],
        ];
        let p = [12.5, -7.25, 3.75];
        for n in normals {
            let wcs = ocs_to_wcs(p, n);
            let ocs = wcs_to_ocs(wcs, n);
            assert!(abs_f64(ocs[0] - p[0]) < 1e-12);
            assert!(abs_f64(ocs[1] - p[1]) < 1e-12);
            assert!(abs_f64(ocs[2] - p[2]) < 1e-12);
        }
    }

    #[test]
    fn rigid_2d_accepts_rotation_and_xy_translation() {
        let angle = core::f64::consts::FRAC_PI_4;
        let (s, c) = (angle.sin(), angle.cos());
        let m = [
            c, -s, 0.0, 42.0, //
            s, c, 0.0, -17.5, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ];
        assert!(validate_rigid_2d_matrix(m, RIGID_2D_EPS).is_ok());
    }

    #[test]
    fn rigid_2d_rejects_reflection_scale_shear_and_z_shift() {
        // Reflection (det = -1)
        let reflect = [
            -1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ];
        assert!(validate_rigid_2d_matrix(reflect, RIGID_2D_EPS).is_err());

        // Uniform scale 2x
        let scale = [
            2.0, 0.0, 0.0, 0.0, //
            0.0, 2.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ];
        assert!(validate_rigid_2d_matrix(scale, RIGID_2D_EPS).is_err());

        // Z translation
        let z_shift = [
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 5.0, //
            0.0, 0.0, 0.0, 1.0,
        ];
        assert!(validate_rigid_2d_matrix(z_shift, RIGID_2D_EPS).is_err());

        // Shear
        let shear = [
            1.0, 0.5, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ];
        assert!(validate_rigid_2d_matrix(shear, RIGID_2D_EPS).is_err());
    }
}
