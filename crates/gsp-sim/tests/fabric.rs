//! Material behaviour, checked against what the material values predict and not against earlier output.

use gsp_core::templates::{TShirt, tshirt};
use gsp_core::{Body, Fabric, Garment, Project};
use gsp_sim::lab::{self, Sample, Setup, upright};
use gsp_sim::strain::by_piece;
use gsp_sim::{Collider, Solver};
use std::sync::Arc;

fn fabric(name: &str) -> Fabric {
    Fabric::from_preset(0, name).unwrap()
}

/// Within `share` of the expected value, or within `slack` of it.
fn near(label: &str, got: f32, want: f32, share: f32, slack: f32) {
    assert!((got - want).abs() <= (want * share).max(slack), "{label}: got {got}, expected {want}");
}

const CAREFUL: Setup = Setup { spacing: 14.0, substeps: 60 };

/// Regression: every fabric used to stretch by the same percent or so under its own weight, whatever its
/// stiffness, because one solver pass could not carry the load. Denim hung with a mean strain above 1 %.
#[test]
fn hanging_cloth_stretches_only_as_much_as_its_stiffness_allows() {
    for name in ["Denim", "Silk", "Cotton", "Jersey knit", "Leather", "Spandex"] {
        let (got, want) = lab::hanging(&fabric(name), Setup::default());
        near(name, got, want, 0.15, 0.0002);
    }
}

#[test]
fn pull_tests_match_the_material_in_both_directions() {
    for name in ["Denim", "Silk", "Cotton", "Jersey knit", "Leather", "Spandex"] {
        for grain in [90.0, 0.0] {
            let (got, want) = lab::stretching(&fabric(name), grain, 10.0, CAREFUL);
            near(name, got, want, 0.15, 0.0005);
        }
    }
}

#[test]
fn jersey_gives_more_across_than_along() {
    let f = fabric("Jersey knit");
    let (warp, weft) = (lab::stretching(&f, 90.0, 10.0, Setup::default()).0, lab::stretching(&f, 0.0, 10.0, Setup::default()).0);
    assert!(weft > warp * 1.7, "warp {warp}, weft {weft}");
}

/// The warp must not get stiffer because the weft does. Springs along mesh edges fail this.
#[test]
fn warp_weft_and_shear_are_independent() {
    let base = fabric("Jersey knit");
    let mut other = base.clone();
    other.physics.weft *= 6.0;
    other.physics.shear *= 6.0;
    let pull = |f: &Fabric| lab::stretching(f, 90.0, 10.0, CAREFUL).0;
    near("warp", pull(&other), pull(&base), 0.10, 0.0);
}

#[test]
fn stiff_cloth_has_a_longer_bending_length() {
    let of = |n: &str| lab::bending(&fabric(n), 60.0, false, Setup { spacing: 10.0, substeps: 20 });
    let (denim, leather, cotton, jersey) = (of("Denim"), of("Leather"), of("Cotton"), of("Jersey knit"));
    near("denim", denim.0, denim.1, 0.15, 0.0);
    near("leather", leather.0, leather.1, 0.15, 0.0);
    assert!(denim.0 > cotton.0 * 1.25 && cotton.0 > jersey.0 * 1.05, "{denim:?} {cotton:?} {jersey:?}");
}

/// Known limitation: in the full solver a fold close to a clamp comes out too stiff, more so in soft cloth.
/// This keeps the error from growing unnoticed.
#[test]
fn folds_at_a_clamp_are_too_stiff_by_a_bounded_amount() {
    for (name, most) in [("Denim", 1.6), ("Cotton", 2.6)] {
        let b = lab::bending(&fabric(name), 400.0, true, Setup::default());
        assert!(b.0 < b.1 * most && b.0 > b.1 * 0.8, "{name}: {b:?}");
    }
}

#[test]
fn cylinder_and_bias_tell_fabrics_apart() {
    let over = |n: &str| lab::over_cylinder(&fabric(n), Setup::default());
    let (leather, denim, silk) = (over("Leather"), over("Denim"), over("Silk"));
    assert!(leather > silk + 8.0 && denim > silk + 5.0, "leather {leather}, denim {denim}, silk {silk}");
    let bias = |n: &str| lab::shearing(&fabric(n), 10.0, Setup::default()).0;
    let (silk, cotton, denim) = (bias("Silk"), bias("Cotton"), bias("Denim"));
    assert!(silk > cotton * 1.8 && cotton > denim * 1.8, "silk {silk}, cotton {cotton}, denim {denim}");
}

#[test]
fn elastic_cloth_returns_to_its_length() {
    for name in ["Spandex", "Jersey knit", "Denim"] {
        let (under, left) = lab::recovery(&fabric(name), 10.0, Setup::default());
        assert!(left < (under * 0.05).max(0.0003), "{name}: {under} under load, {left} afterwards");
    }
}

/// A soft made-up fabric, so that its limits are within reach of a small load.
fn weak(max: f32, yields: f32) -> Fabric {
    let mut f = fabric("Jersey knit");
    f.physics.warp = 200.0;
    f.physics.max_stretch = max;
    f.physics.yield_stretch = yields;
    f
}

#[test]
fn cloth_resists_harder_beyond_its_limit() {
    // 10.3 N/m on 200 N/m is 5 %; a further 10 N/m must add far less than another 5 %.
    let f = weak(5.0, 0.0);
    let (at, beyond) = (lab::stretching(&f, 90.0, 10.0, CAREFUL).0, lab::stretching(&f, 90.0, 20.0, CAREFUL).0);
    assert!((0.04..0.065).contains(&at), "{at}");
    assert!(beyond - at < 0.025, "{at} then {beyond}");
}

#[test]
fn only_stretch_beyond_the_yield_point_stays() {
    let (_, kept) = lab::recovery(&weak(4.0, 5.0), 40.0, CAREFUL);
    let (_, none) = lab::recovery(&weak(4.0, 0.0), 40.0, CAREFUL);
    assert!(kept > 0.01, "nothing stayed: {kept}");
    assert!(none.abs() < 0.004, "{none} stayed in a fabric that never yields");
}

fn wear(name: &str, spacing: f64, substeps: u32) -> (Project, Garment, Solver) {
    let mut p = Project::default();
    p.sim.spacing = spacing;
    p.sim.substeps = substeps;
    let body = Arc::new(Body::build(&p.avatar));
    tshirt(&mut p, &TShirt::default(), &body);
    let id = p.fabrics.iter().find(|f| f.name == name).unwrap().id;
    p.pieces.iter_mut().filter(|x| x.name != "Neckband").for_each(|x| x.fabric = id);
    let (g, _) = Garment::build(&p, spacing);
    let mut s = Solver::new(&p, &g, g.arrange(&p, &body), body);
    for i in 0..300 {
        assert!(s.step(), "{name} blew up at frame {i}");
    }
    (p, g, s)
}

/// Regression: the strain figure used to mix the rib neckband, stretched on by design, with the body fabric.
#[test]
fn the_rib_is_reported_apart_from_the_body_fabric() {
    let (p, g, s) = wear("Denim", 14.0, 20);
    let rows = by_piece(&p, &g, &s.pos);
    let row = |n: &str| rows.iter().find(|r| r.name == n).unwrap();
    assert_eq!((row("Front").fabric.as_str(), row("Neckband").fabric.as_str()), ("Denim", "Rib knit"));
    assert!(row("Neckband").warp.mean > 0.10, "{:?}", row("Neckband"));
    for n in ["Front", "Back", "Sleeve left", "Sleeve right"] {
        let r = row(n);
        assert!(r.warp.p95 < r.limit && r.weft.p95 < r.limit, "{r:?}");
        assert!(r.warp.mean < 0.004 && r.over < 0.06, "{r:?}");
    }
    assert!(s.stats.stretch < 3.0, "{:?}", s.stats);
}

#[test]
fn stiff_shirts_crease_less_and_stand_off_more() {
    let worn = |n: &str| {
        let (p, g, s) = wear(n, 14.0, 20);
        lab::drape_of(&g, 0, &s.pos, &Body::build(&p.avatar))
    };
    let (denim, leather, silk, jersey) = (worn("Denim"), worn("Leather"), worn("Silk"), worn("Jersey knit"));
    assert!(silk.crease > denim.crease * 1.5 && jersey.crease > leather.crease * 1.8, "{denim:?} {leather:?} {silk:?} {jersey:?}");
    assert!(leather.flare > jersey.flare + 1.5, "{leather:?} {jersey:?}");
}

/// Distances are taken between the final 3D positions.
#[test]
fn seams_stay_closed_for_stiff_and_soft_cloth() {
    for (spacing, substeps, most, mean) in [(14.0, 20, 1.15, 0.12), (22.0, 14, 1.6, 0.20)] {
        for name in ["Denim", "Silk", "Leather", "Spandex"] {
            let (_, g, s) = wear(name, spacing, substeps);
            let gaps = g.stitches.iter().map(|k| s.pos[k.a as usize].lerp(s.pos[k.b as usize], k.w).distance(s.pos[k.v as usize]) * 1000.0);
            let mut gaps: Vec<f32> = gaps.collect();
            gaps.sort_by(f32::total_cmp);
            let widest = gaps[gaps.len() - 1];
            assert!(widest < most, "{name} at {spacing} mm: {widest} mm");
            assert!(gaps.iter().sum::<f32>() / (gaps.len() as f32) < mean);
            assert!(spacing > 14.0 || gaps[gaps.len() * 99 / 100] < 1.0, "{name}");
            assert!((widest - s.stats.seam_gap).abs() < 1e-3, "the reported gap must be the real one");
            assert!(s.stats.depth < 0.5 && s.stats.speed < 20.0, "{name}: {:?}", s.stats);
        }
    }
}

/// The drape must not depend on how many processors a customer has.
#[test]
fn any_number_of_threads_gives_the_same_drape() {
    let run = |threads| {
        rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(|| {
            let mut s = Sample::new(&fabric("Cotton"), 600.0, 900.0, 90.0, Setup { spacing: 12.0, substeps: 10 }, Collider::None, upright(900.0));
            let top = s.top();
            s.pin(&top[..top.len() / 3]);
            assert!(s.run(0.5));
            s.solver.pos
        })
    };
    let one = run(1);
    assert!(one.len() > 3500);
    assert_eq!(one, run(2));
    assert_eq!(one, run(5));
}

#[test]
fn rough_handling_does_not_break_the_solver() {
    let mut s = Sample::new(&fabric("Spandex"), 300.0, 400.0, 90.0, Setup::default(), Collider::None, |q| upright(400.0)(q) * 1.0);
    let top = s.top();
    s.pin(&top);
    // Yank the clamp up and down by 6 cm, ten times a second.
    for f in 0..120 {
        for i in &top {
            s.solver.pos[*i].y += if f / 3 % 2 == 0 { 0.02 } else { -0.02 };
        }
        assert!(s.solver.step(), "frame {f}");
    }
    assert!(s.run(3.0));
    let r = s.strain();
    // A few triangles may stay crumpled where the cloth hit itself; the sheet as a whole must be sound.
    assert!(r.warp.p95 < 0.05 && r.weft.p95 < 0.05 && r.over < 0.01 && s.solver.stats.speed < 60.0, "{r:?} {:?}", s.solver.stats);
}

/// Prints the time per frame and guards against a gross slowdown. The bound is wide because test machines
/// differ; `docs/fabric-report.md` has the measured numbers.
#[test]
fn a_frame_stays_affordable() {
    if cfg!(debug_assertions) {
        return;
    }
    let (_, _, mut s) = wear("Denim", 14.0, 20);
    let mut ms: Vec<f32> = (0..31).map(|_| (s.step(), s.stats.frame_ms).1).collect();
    ms.sort_by(f32::total_cmp);
    println!("Normal quality: {:.1} ms per frame, {} particles", ms[15], s.stats.particles);
    assert!(ms[15] < 250.0, "{ms:?}");
}
