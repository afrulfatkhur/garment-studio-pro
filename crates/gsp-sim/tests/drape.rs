use gsp_core::templates::{TShirt, tshirt};
use gsp_core::{Avatar, Body, Garment, Project, Sex};
use gsp_sim::{Solver, Stats};
use std::sync::Arc;

fn drape(sex: Sex, fabric: &str, spacing: f64, seconds: f32) -> (Project, Garment, Arc<Body>, Solver) {
    let mut p = Project { avatar: Avatar::default_for(sex), ..Default::default() };
    p.sim.spacing = spacing;
    let body = Arc::new(Body::build(&p.avatar));
    tshirt(&mut p, &TShirt::default(), &body);
    let id = p.fabrics.iter().find(|f| f.name == fabric).unwrap().id;
    p.pieces.iter_mut().take(4).for_each(|x| x.fabric = id);
    let (g, err) = Garment::build(&p, spacing);
    assert!(err.is_empty());
    let pos = g.arrange(&p, &body);
    let mut s = Solver::new(&p, &g, pos, body.clone());
    let mut ms = 0.0;
    let frames = (seconds * 60.0) as usize;
    for i in 0..frames {
        assert!(s.step(), "{fabric} became unstable at frame {i}");
        ms += s.stats.frame_ms;
    }
    println!("{sex:?} {fabric:12} {spacing} mm  avg {:.1} ms  {:?}", ms / frames as f32, s.stats);
    (p, g, body, s)
}

fn check(label: &str, s: &Stats) {
    assert!(s.seam_gap < 4.0, "{label}: seam open by {} mm", s.seam_gap);
    assert!(s.depth < 0.5, "{label}: {} mm inside the body", s.depth);
}

#[test]
fn tshirt_hangs_from_the_shoulders() {
    for sex in [Sex::Male, Sex::Female] {
        let (_, g, body, s) = drape(sex, "Jersey knit", 18.0, 8.0);
        check("jersey", &s.stats);
        assert!(s.stats.speed < 60.0, "still moving at {} mm/s", s.stats.speed);
        // The rib neckband is stretched on by 19% by design, and makes up more than 1% of the edges.
        assert!(s.stats.stretch < 20.0, "stretched {}%", s.stats.stretch);
        // The hem must hang level around the hips and the neckline stay on the shoulders.
        let front = &s.pos[g.range(0)];
        let hem = front.iter().map(|p| p.y).fold(9.0, f32::min);
        let top = front.iter().map(|p| p.y).fold(0.0, f32::max);
        assert!((0.55..0.80).contains(&(top - hem)), "front spans {} m", top - hem);
        assert!((top - body.neck_side_y).abs() < 0.06, "top at {top}, shoulder at {}", body.neck_side_y);
    }
}

#[test]
fn every_preset_is_stable() {
    for f in gsp_core::fabric::PRESETS {
        let (.., s) = drape(Sex::Male, f, 25.0, 4.0);
        check(f, &s.stats);
    }
}

#[test]
fn same_input_same_drape() {
    let a = drape(Sex::Male, "Cotton", 30.0, 1.0).3.pos;
    let b = drape(Sex::Male, "Cotton", 30.0, 1.0).3.pos;
    assert_eq!(a, b);
}

#[test]
fn wind_moves_cloth() {
    let (p, _, _, mut s) = drape(Sex::Male, "Silk", 25.0, 3.0);
    let before = s.pos.iter().map(|p| p.z).sum::<f32>() / s.pos.len() as f32;
    s.settings = p.sim;
    s.settings.wind = [0.0, 0.0, 6.0];
    (0..90).for_each(|_| assert!(s.step()));
    let after = s.pos.iter().map(|p| p.z).sum::<f32>() / s.pos.len() as f32;
    assert!(after > before + 0.003, "{before} -> {after}");
}
