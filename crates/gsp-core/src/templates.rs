//! Starter garments, drafted from measurements.

use crate::avatar::Body;
use crate::fabric::FabricPhysics;
use crate::garment::{Anchor, Placement};
use crate::pattern::{Notch, Piece};
use crate::project::Project;
use crate::sewing::EdgeRef;
use glam::DVec2;

/// Neckband rib: approximate, like every preset. It gives easily along the band and always springs back.
pub const RIB: FabricPhysics = FabricPhysics {
    warp: 110.0,
    weft: 600.0,
    shear: 45.0,
    bend_warp: 9.0,
    bend_weft: 9.0,
    poisson: 0.35,
    density: 240.0,
    thickness: 0.9,
    damping: 0.4,
    friction: 0.45,
    max_stretch: 80.0,
    yield_stretch: 0.0,
};

/// Finished garment measurements in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TShirt {
    /// Half the chest girth, side seam to side seam.
    pub half_chest: f64,
    pub length: f64,
    pub shoulder: f64,
    pub neck_width: f64,
    pub neck_drop: f64,
    pub armhole: f64,
    pub sleeve: f64,
    pub cuff: f64,
    pub band: f64,
}

impl Default for TShirt {
    /// Regular fit, size M.
    fn default() -> Self {
        TShirt { half_chest: 520., length: 720., shoulder: 450., neck_width: 190., neck_drop: 105., armhole: 215., sleeve: 215., cuff: 170., band: 20. }
    }
}

fn v(x: f64, y: f64) -> DVec2 {
    DVec2::new(x, y)
}

// Edge ids shared by the front and back pieces.
const SIDE_A: u32 = 1;
const ARMHOLE_A: u32 = 2;
const SHOULDER_A: u32 = 3;
const NECK: u32 = 4;
const SHOULDER_B: u32 = 5;
const ARMHOLE_B: u32 = 6;
const SIDE_B: u32 = 7;

fn body_piece(id: u32, name: &str, t: &TShirt, neck_drop: f64) -> Piece {
    let (w, s, n) = (t.half_chest / 2.0, t.shoulder / 2.0, t.neck_width / 2.0);
    let slope = (s - n) * 0.27;
    let tip = t.length - slope;
    let pit = tip - t.armhole;
    let mut p = Piece::polygon(id, name, &[v(-w, 0.), v(w, 0.), v(w, pit), v(s, tip), v(n, t.length), v(-n, t.length), v(-s, tip), v(-w, pit)]);
    let (reach, rise) = ((w - s) * 1.15, t.armhole * 0.55);
    p.nodes[2].out = v(-reach, 4.0);
    p.nodes[3].inn = v(-10., -rise);
    p.nodes[6].out = v(10., -rise);
    p.nodes[7].inn = v(reach, 4.0);
    // A cubic with vertical handles of length h dips by 3/4 h.
    let h = neck_drop / 0.75;
    p.nodes[4].out = v(-n * 0.12, -h);
    p.nodes[5].inn = v(n * 0.12, -h);
    p.notches = vec![Notch { edge: ARMHOLE_A, t: 0.4 }, Notch { edge: ARMHOLE_B, t: 0.6 }];
    p
}

/// Sleeve whose cap is drafted to fit an armhole. Edges: 0 hem, 1 underarm, 2 cap, 3 cap, 4 underarm.
fn sleeve_piece(id: u32, name: &str, t: &TShirt, armhole: f64) -> Piece {
    let cap = t.armhole * 0.52;
    let draft = |w: f64| {
        let hem = cap - t.sleeve;
        let c = t.cuff.min(w);
        let mut p = Piece::polygon(id, name, &[v(-c, hem), v(c, hem), v(w, 0.), v(0., cap), v(-w, 0.)]);
        p.nodes[2].out = v(-w * 0.30, 6.0);
        p.nodes[3].inn = v(w * 0.38, 0.0);
        p.nodes[3].out = v(-w * 0.38, 0.0);
        p.nodes[4].inn = v(w * 0.30, 6.0);
        p.notches = vec![Notch { edge: 2, t: 0.4 }, Notch { edge: 3, t: 0.6 }];
        p
    };
    let (mut lo, mut hi) = (80.0, 500.0);
    for _ in 0..40 {
        let m = (lo + hi) / 2.0;
        if draft(m).cubic(2).length() < armhole * 1.01 { lo = m } else { hi = m }
    }
    draft(lo)
}

/// Neckbands need more stretch than the body cloth. Finds or adds a rib that matches its colour.
fn rib_fabric(project: &mut Project, like: u32) -> u32 {
    if let Some(f) = project.fabrics.iter().find(|f| f.name == "Rib knit") {
        return f.id;
    }
    let Some(mut f) = project.fabric(like).cloned() else { return like };
    f.id = project.fresh_id();
    f.name = "Rib knit".into();
    f.physics = RIB;
    let id = f.id;
    project.fabrics.push(f);
    id
}

/// Replaces the project's pieces and seams with a drafted T-shirt arranged on `body`.
pub fn tshirt(project: &mut Project, t: &TShirt, body: &Body) {
    project.pieces.clear();
    project.seams.clear();
    let ids: [u32; 5] = std::array::from_fn(|_| project.fresh_id());
    let [f, b, sl, sr, band] = ids;
    let mut front = body_piece(f, "Front", t, t.neck_drop);
    let mut back = body_piece(b, "Back", t, 22.0);
    let armhole = front.edge(ARMHOLE_A).unwrap().length();
    let mut left = sleeve_piece(sl, "Sleeve left", t, armhole);
    let mut right = sleeve_piece(sr, "Sleeve right", t, armhole);
    let neckline = front.edge(NECK).unwrap().length() + back.edge(NECK).unwrap().length();
    // Rib is cut short and stretched on, which makes its free edge hug the neck.
    let len = neckline * 0.84;
    let mut rib = Piece::polygon(band, "Neckband", &[v(0., 0.), v(len, 0.), v(len, t.band), v(0., t.band)]);
    rib.grain_deg = 0.0;

    // Hang the body so its highest point sits just above the shoulder line.
    let center = t.length / 2.0;
    let top = ((body.neck_side_y - body.chest.origin.y) * 1000.0) as f64 + 14.0;
    let along = (top - (t.length - center)) as f32;
    for (p, around) in [(&mut front, 0.0), (&mut back, 180.0)] {
        p.placement = Placement { anchor: Anchor::Chest, around, along, distance: 185.0, wrap: 320.0 };
    }
    for (p, anchor) in [(&mut left, Anchor::LeftArm), (&mut right, Anchor::RightArm)] {
        let (lo, hi) = p.bounds();
        p.placement = Placement { anchor, around: 0.0, along: 45.0 - (hi.y - lo.y) as f32 / 2.0, distance: 85.0, wrap: 85.0 };
    }
    let r = (len / std::f64::consts::TAU) as f32 * 1.04;
    // Necks differ in length and lean, so try heights and keep the one with the most room.
    let ring = rib.flatten(24);
    let room = |along: f32| {
        let at = Placement { anchor: Anchor::Neck, around: -90.0, along, distance: r, wrap: r };
        let gap = ring.windows(2).flat_map(|w| (0..12).map(move |k| w[0].lerp(w[1], k as f64 / 12.0)));
        gap.map(|q| body.distance(at.place(body, rib.center(), q)).0).fold(f32::MAX, f32::min)
    };
    let along = (-10..70).step_by(3).map(|a| a as f32).max_by(|a, b| room(*a).total_cmp(&room(*b))).unwrap_or(20.0);
    rib.placement = Placement { anchor: Anchor::Neck, around: -90.0, along, distance: r, wrap: r };

    // Compact layout: body side by side, sleeves above, band on top.
    let gap = t.half_chest + 60.0;
    let above = t.length + t.sleeve - t.armhole * 0.52 + 70.0;
    back.pos = v(gap, 0.);
    left.pos = v(0., above);
    right.pos = v(gap, above);
    rib.pos = v(gap / 2.0 - len / 2.0, above + t.armhole * 0.52 + 90.0);
    for p in [&mut front, &mut back, &mut left, &mut right, &mut rib] {
        p.fabric = project.fabrics.iter().find(|x| x.name == "Jersey knit").map_or(0, |x| x.id);
    }
    rib.fabric = rib_fabric(project, rib.fabric);
    project.pieces = vec![front, back, left, right, rib];

    let e = EdgeRef::whole;
    let mut one = |a: EdgeRef, b: EdgeRef| project.sew(vec![a], vec![b.flipped()]);
    one(e(f, SIDE_A), e(b, SIDE_B));
    one(e(f, SIDE_B), e(b, SIDE_A));
    one(e(f, SHOULDER_A), e(b, SHOULDER_B));
    one(e(f, SHOULDER_B), e(b, SHOULDER_A));
    // On the left arm the sleeve's +x half faces the back; on the right arm it faces the front.
    one(e(b, ARMHOLE_B), e(sl, 2));
    one(e(f, ARMHOLE_A), e(sl, 3));
    one(e(f, ARMHOLE_B), e(sr, 2));
    one(e(b, ARMHOLE_A), e(sr, 3));
    one(e(sl, 1), e(sl, 4));
    one(e(sr, 1), e(sr, 4));
    one(e(band, 1), e(band, 3));
    project.sew(vec![e(f, NECK), e(b, NECK)], vec![e(band, 0).flipped()]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avatar::{Avatar, Sex};
    use crate::garment::{Garment, auto_seams};
    use crate::sewing::validate;
    use std::collections::HashSet;

    fn shirt() -> (Project, Body) {
        let mut p = Project::default();
        let body = Body::build(&Avatar::default_for(Sex::Male));
        tshirt(&mut p, &TShirt::default(), &body);
        (p, body)
    }

    #[test]
    fn finished_measurements_are_exact() {
        let (p, _) = shirt();
        let (lo, hi) = p.pieces[0].bounds();
        assert!((hi.x - lo.x - 520.0).abs() < 1e-6 && (hi.y - lo.y - 720.0).abs() < 1e-6);
        let cap = p.pieces[2].edge(2).unwrap().length();
        let hole = p.pieces[0].edge(ARMHOLE_A).unwrap().length();
        assert!((cap / hole - 1.01).abs() < 0.002, "{cap} {hole}");
    }

    #[test]
    fn seams_are_valid_and_meshes_are_clean() {
        let (p, body) = shirt();
        let issues = validate(&p);
        assert!(issues.is_empty(), "{issues:?}");
        for spacing in [30.0, 14.0, 9.0] {
            let (g, err) = Garment::build(&p, spacing);
            assert!(err.is_empty() && g.meshes.len() == 5);
            for (m, piece) in g.meshes.iter().zip(&p.pieces) {
                let area: f64 = m
                    .tris
                    .iter()
                    .map(|t| {
                        let [a, b, c] = t.map(|i| m.uv[i as usize]);
                        (b - a).perp_dot(c - a) / 2.0
                    })
                    .sum();
                assert!((area / piece.area() - 1.0).abs() < 0.01, "{} area {area} vs {}", piece.name, piece.area());
                let used: HashSet<u32> = m.tris.iter().flatten().copied().collect();
                assert_eq!(used.len(), m.uv.len(), "loose vertices in {}", piece.name);
            }
            let pos = g.arrange(&p, &body);
            assert!(pos.iter().all(|v| v.is_finite()));
            let worst = g.stitches.iter().map(|s| pos[s.v as usize].distance(pos[s.a as usize])).fold(0.0, f32::max);
            assert!(worst < 0.45, "a stitch starts {worst} m apart; a seam is probably twisted");
        }
    }

    #[test]
    fn pieces_start_outside_the_body() {
        let (p, body) = shirt();
        let (g, _) = Garment::build(&p, 20.0);
        let pos = g.arrange(&p, &body);
        for (i, m) in g.meshes.iter().enumerate() {
            let name = &p.piece(m.piece).unwrap().name;
            let inside = pos[g.range(i)].iter().filter(|v| body.distance(**v).0 < 0.0).count();
            let low = pos[g.range(i)].iter().map(|v| body.distance(*v).0).fold(1.0, f32::min);
            assert!(inside * 50 <= m.uv.len(), "{name}: {inside} of {} vertices start inside the body, {low} deep, {:?}", m.uv.len(), piece_at(&p, m.piece));
        }
    }

    fn piece_at(p: &Project, id: u32) -> Placement {
        p.piece(id).unwrap().placement
    }

    #[test]
    fn auto_sewing_finds_the_shirt_seams() {
        let (mut p, body) = shirt();
        let key = |a: &EdgeRef, b: &EdgeRef| {
            let (x, y) = ((a.piece, a.edge), (b.piece, b.edge));
            (x.min(y), x.max(y))
        };
        let want: HashSet<_> = p.seams.iter().filter(|s| s.a.len() == 1 && s.b.len() == 1).map(|s| key(&s.a[0], &s.b[0])).collect();
        p.seams.clear();
        let got: HashSet<_> = auto_seams(&p, &body).iter().map(|(a, b)| key(a, b)).collect();
        let missing: Vec<_> = want.difference(&got).collect();
        assert!(missing.is_empty(), "missing {missing:?}; proposed {got:?}");
        assert!(got.is_subset(&want), "invented {:?}", got.difference(&want).collect::<Vec<_>>());
    }

    #[test]
    fn a_2d_edit_carries_the_drape() {
        let (mut p, body) = shirt();
        let (g0, _) = Garment::build(&p, 20.0);
        let x0 = g0.arrange(&p, &body);
        let f = p.pieces[0].id;
        p.split_edge(f, 0, 0.5).unwrap();
        let (g1, err) = Garment::build(&p, 20.0);
        assert!(err.is_empty());
        let x1 = g1.carry_over(&p, &body, &g0, &x0);
        let want = g1.arrange(&p, &body);
        let worst = x1.iter().zip(&want).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max);
        assert!(worst < 0.002, "moved {worst} m");
    }
}
