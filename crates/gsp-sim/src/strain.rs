//! Measures how far cloth is deformed, from positions alone.
//!
//! Nothing here looks at solver settings or solver state, so it can be used to check the solver.

use glam::{Vec2, Vec3};
use gsp_core::{Garment, Project};

/// Deformation of one triangle. Tensile strains are `(length - rest) / rest` along the material axes,
/// shear is the change in the angle between them, in radians.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Strain {
    pub warp: f32,
    pub weft: f32,
    pub shear: f32,
}

impl Strain {
    /// From the deformed warp and weft unit vectors.
    pub fn of(u: Vec3, v: Vec3) -> Strain {
        let (lu, lv) = (u.length(), v.length());
        Strain { warp: lu - 1.0, weft: lv - 1.0, shear: (u.dot(v) / (lu * lv).max(1e-9)).clamp(-1.0, 1.0).asin() }
    }
}

/// Rest shape of a triangle: how strongly each corner pulls along the warp (x) and the weft (y), 1/m.
#[derive(Clone, Copy, Debug)]
pub struct Rest {
    pub b: [Vec2; 3],
    /// m².
    pub area: f32,
}

impl Rest {
    /// `uv` in metres; `grain` is the unit warp direction in the pattern.
    pub fn new(uv: [Vec2; 3], grain: Vec2) -> Rest {
        let q = uv.map(|p| Vec2::new(p.dot(grain), grain.perp_dot(p)));
        let twice = (q[1] - q[0]).perp_dot(q[2] - q[0]);
        let b = std::array::from_fn(|i| {
            let e = q[(i + 2) % 3] - q[(i + 1) % 3];
            Vec2::new(-e.y, e.x) / twice
        });
        Rest { b, area: twice * 0.5 }
    }

    /// The warp and weft unit vectors as they lie on the deformed triangle. Works from edge vectors, which
    /// keeps more digits than positions far from the origin.
    #[inline]
    pub fn axes_from(&self, x: [Vec3; 3]) -> (Vec3, Vec3) {
        let (d, e) = (x[1] - x[0], x[2] - x[0]);
        (d * self.b[1].x + e * self.b[2].x, d * self.b[1].y + e * self.b[2].y)
    }

    pub fn strain(&self, x: [Vec3; 3]) -> Strain {
        let (u, v) = self.axes_from(x);
        Strain::of(u, v)
    }
}

/// Area-weighted statistics of one strain component, as fractions (or radians for shear).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spread {
    pub mean: f32,
    /// 95 % of the area is below this.
    pub p95: f32,
    pub max: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PieceStrain {
    pub piece: u32,
    pub name: String,
    pub fabric: String,
    /// The fabric's own limit, as a fraction.
    pub limit: f32,
    pub warp: Spread,
    pub weft: Spread,
    /// Magnitude; the sign only says which way it leans.
    pub shear: Spread,
    /// Warp or weft, whichever is larger, for triangles touching a seam and for the rest.
    pub seam: Spread,
    pub inner: Spread,
    /// Share of the area beyond `limit`.
    pub over: f32,
}

fn spread(mut v: Vec<(f32, f32)>) -> Spread {
    let total: f32 = v.iter().map(|x| x.1).sum();
    if total <= 0.0 {
        return Spread::default();
    }
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mean = v.iter().map(|x| x.0 * x.1).sum::<f32>() / total;
    let mut seen = 0.0;
    let p95 = v.iter().find(|x| {
        seen += x.1;
        seen >= total * 0.95
    });
    Spread { mean, p95: p95.or(v.last()).map_or(0.0, |x| x.0), max: v.last().map_or(0.0, |x| x.0) }
}

/// Strain of every triangle, mesh by mesh.
pub fn field(p: &Project, g: &Garment, pos: &[Vec3]) -> Vec<Vec<Strain>> {
    g.meshes
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let grain = Vec2::from_angle(p.piece(m.piece).map_or(90.0, |x| x.grain_deg).to_radians() as f32);
            m.tris
                .iter()
                .map(|t| {
                    let rest = Rest::new(t.map(|k| (m.uv[k as usize] * 0.001).as_vec2()), grain);
                    rest.strain(t.map(|k| pos[(k + g.start[i]) as usize]))
                })
                .collect()
        })
        .collect()
}

/// One report per piece, so that an elastic neckband never hides what the body fabric does.
pub fn by_piece(p: &Project, g: &Garment, pos: &[Vec3]) -> Vec<PieceStrain> {
    let mut sewn = vec![false; g.len()];
    for s in &g.stitches {
        for i in [s.v, s.a, s.b] {
            sewn[i as usize] = true;
        }
    }
    let all = field(p, g, pos);
    g.meshes
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            let piece = p.piece(m.piece)?;
            let fabric = p.fabric(piece.fabric).or(p.fabrics.first())?;
            let area = |t: &[u32; 3]| {
                let q = t.map(|k| m.uv[k as usize].as_vec2());
                (q[1] - q[0]).perp_dot(q[2] - q[0]) * 0.5
            };
            let rows: Vec<(Strain, f32, bool)> =
                m.tris.iter().zip(&all[i]).map(|(t, s)| (*s, area(t), t.iter().any(|k| sewn[(k + g.start[i]) as usize]))).collect();
            let pick = |f: &dyn Fn(&Strain) -> f32, keep: &dyn Fn(bool) -> bool| spread(rows.iter().filter(|r| keep(r.2)).map(|r| (f(&r.0), r.1)).collect());
            let most = |s: &Strain| s.warp.max(s.weft);
            let limit = fabric.physics.max_stretch * 0.01;
            let total: f32 = rows.iter().map(|r| r.1).sum();
            let over = rows.iter().filter(|r| most(&r.0) > limit).map(|r| r.1).fold(0.0, |a, b| a + b) / total.max(1e-9);
            Some(PieceStrain {
                piece: m.piece,
                name: piece.name.clone(),
                fabric: fabric.name.clone(),
                limit,
                warp: pick(&|s| s.warp, &|_| true),
                weft: pick(&|s| s.weft, &|_| true),
                shear: pick(&|s| s.shear.abs(), &|_| true),
                seam: pick(&most, &|s| s),
                inner: pick(&most, &|s| !s),
                over,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_deformations_are_read_back() {
        let uv = [Vec2::new(0.0, 0.0), Vec2::new(0.03, 0.01), Vec2::new(0.01, 0.04)];
        let r = Rest::new(uv, Vec2::Y);
        let put = |f: fn(Vec2) -> Vec3| r.strain(uv.map(f));
        let s = put(|p| Vec3::new(p.x, p.y * 1.10, 0.0));
        assert!((s.warp - 0.10).abs() < 1e-4 && s.weft.abs() < 1e-4 && s.shear.abs() < 1e-4, "{s:?}");
        let s = put(|p| Vec3::new(p.x * 1.05, 0.0, p.y));
        assert!((s.weft - 0.05).abs() < 1e-4 && s.warp.abs() < 1e-4, "{s:?}");
        let s = put(|p| Vec3::new(p.x + p.y * 0.2f32.tan(), p.y, 0.0));
        assert!((s.shear.abs() - 0.2).abs() < 1e-3 && s.weft.abs() < 1e-4, "{s:?}");
    }
}
