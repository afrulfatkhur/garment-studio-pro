//! Runs every fabric through the same tests and prints a report in Markdown:
//!
//!     cargo run --release -p gsp-sim --example fabric_lab > docs/fabric-report.md

use gsp_core::fabric::PRESETS;
use gsp_core::templates::{TShirt, tshirt};
use gsp_core::{Body, Fabric, Garment, Project};
use gsp_sim::lab::{self, Setup};
use gsp_sim::strain::by_piece;
use gsp_sim::{Solver, Stats};
use std::sync::Arc;

const QUALITY: [(&str, f64, u32); 4] = [("Draft", 22.0, 14), ("Normal", 14.0, 20), ("Fine", 9.0, 20), ("Very fine", 5.0, 20)];

struct Worn {
    project: Project,
    garment: Garment,
    body: Arc<Body>,
    solver: Solver,
    ms: f32,
}

fn wear(fabric: &str, spacing: f64, substeps: u32, seconds: f32, levels: bool) -> Worn {
    let mut project = Project::default();
    project.sim.spacing = spacing;
    project.sim.substeps = substeps;
    let body = Arc::new(Body::build(&project.avatar));
    tshirt(&mut project, &TShirt::default(), &body);
    let id = project.fabrics.iter().find(|f| f.name == fabric).map_or(0, |f| f.id);
    // The neckband keeps its own rib fabric.
    project.pieces.iter_mut().filter(|p| p.name != "Neckband").for_each(|p| p.fabric = id);
    let (garment, _) = Garment::build(&project, spacing);
    let mut solver = Solver::new(&project, &garment, garment.arrange(&project, &body), body.clone());
    if !levels {
        solver.without_levels();
    }
    let frames = (seconds * 60.0) as usize;
    let mut ms = 0.0;
    for i in 0..frames {
        assert!(solver.step(), "{fabric} became unstable");
        if i >= frames / 2 {
            ms += solver.stats.frame_ms;
        }
    }
    Worn { project, garment, body, solver, ms: ms / (frames - frames / 2) as f32 }
}

fn main() {
    let fabrics: Vec<Fabric> = PRESETS.iter().enumerate().filter_map(|(i, n)| Fabric::from_preset(i as u32, n)).collect();
    let (normal, careful) = (Setup::default(), Setup { spacing: 14.0, substeps: 60 });
    println!("# Fabric test report\n");
    println!("Made by `cargo run --release -p gsp-sim --example fabric_lab`. All fabrics get the same geometry, mesh,");
    println!("gravity, start, duration and collisions. Fabric values are approximate typical values, not laboratory");
    println!("measurements; see `crates/gsp-core/src/fabric.rs`.\n");

    println!("## 1 to 4: samples against theory\n");
    println!("Normal quality: 14 mm, 20 substeps. \"Expected\" follows from the material values alone. Pull tests hang 10 N/m on the sample.\n");
    println!(
        "| fabric | hanging strain % | expected | bending length mm | expected | warp pull % | expected | weft pull % | expected | bias pull: shear deg | lengthening % |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    for f in &fabrics {
        let (h, b) = (lab::hanging(f, normal), lab::bending(f, 60.0, false, normal));
        let (u, v, s) = (lab::stretching(f, 90.0, 10.0, normal), lab::stretching(f, 0.0, 10.0, normal), lab::shearing(f, 10.0, normal));
        println!(
            "| {} | {:.3} | {:.3} | {:.0} | {:.0} | {:.2} | {:.2} | {:.2} | {:.2} | {:.1} | {:.2} |",
            f.name,
            h.0 * 100.0,
            h.1 * 100.0,
            b.0,
            b.1,
            u.0 * 100.0,
            u.1 * 100.0,
            v.0 * 100.0,
            v.1 * 100.0,
            s.0.to_degrees(),
            s.1 * 100.0
        );
    }
    println!("\nThe same warp pull with 60 substeps, to show that the remaining difference is solver error and shrinks:\n");
    println!("| fabric | warp pull % | expected |\n| --- | --- | --- |");
    for f in &fabrics {
        let u = lab::stretching(f, 90.0, 10.0, careful);
        println!("| {} | {:.3} | {:.3} |", f.name, u.0 * 100.0, u.1 * 100.0);
    }

    println!("\n### Bending in the full solver\n");
    println!("The column above tests the bending model alone. The solver also has coarse levels that carry load across a piece;");
    println!("close to a clamp they make folds too stiff. Bending length in mm, 100 mm overhang:\n");
    println!(
        "| fabric | expected | 60 mm strip, model alone | 60 mm strip, full solver | 400 mm panel, full solver | the same, 9 mm mesh |\n| --- | --- | --- | --- | --- | --- |"
    );
    for f in &fabrics {
        let b = |width, levels| lab::bending(f, width, levels, normal).0;
        let fine = lab::bending(f, 400.0, true, Setup { spacing: 9.0, substeps: 20 }).0;
        println!(
            "| {} | {:.0} | {:.0} | {:.0} | {:.0} | {fine:.0} |",
            f.name,
            lab::bending(f, 60.0, false, normal).1,
            b(60.0, false),
            b(60.0, true),
            b(400.0, true)
        );
    }

    println!("\n## 5 and 7: cylinder and recovery\n");
    println!("Cylinder: distance between the two hanging halves, 60 mm below the axis of a 60 mm cylinder. Recovery: 10 N/m on, then off.\n");
    println!("| fabric | over cylinder mm | strain under load % | left after release % |\n| --- | --- | --- | --- |");
    for f in &fabrics {
        let r = lab::recovery(f, 10.0, normal);
        println!("| {} | {:.0} | {:.2} | {:.2} |", f.name, lab::over_cylinder(f, normal), r.0 * 100.0, r.1 * 100.0);
    }

    println!("\n## 6: T-shirt on the mannequin, Normal quality, 6 s\n");
    println!("Strain is that of the front piece only. The rib neckband is a separate fabric and is listed separately.\n");
    println!(
        "| fabric | limit % | front warp mean / p95 % | front weft mean / p95 % | area over limit % | solver error p95 % | crease deg | flare mm | seam gap max / mean mm | rib p95 % |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    for f in &fabrics {
        let w = wear(&f.name, 14.0, 20, 6.0, true);
        let rows = by_piece(&w.project, &w.garment, &w.solver.pos);
        let (r, rib) = (&rows[0], &rows[4]);
        let d = lab::drape_of(&w.garment, 0, &w.solver.pos, &w.body);
        let Stats { error, seam_gap, seam_mean, .. } = w.solver.stats;
        println!(
            "| {} | {:.0} | {:.2} / {:.2} | {:.2} / {:.2} | {:.1} | {error:.1} | {:.1} | {:.0} | {seam_gap:.2} / {seam_mean:.2} | {:.0} |",
            f.name,
            r.limit * 100.0,
            r.warp.mean * 100.0,
            r.warp.p95 * 100.0,
            r.weft.mean * 100.0,
            r.weft.p95 * 100.0,
            r.over * 100.0,
            d.crease,
            d.flare,
            rib.warp.p95 * 100.0
        );
    }

    println!("\n### What the coarse levels change on the shirt\n");
    println!("| fabric | levels | front warp p95 % | crease deg | flare mm |\n| --- | --- | --- | --- | --- |");
    for name in ["Denim", "Cotton", "Silk", "Jersey knit"] {
        for on in [true, false] {
            let w = wear(name, 14.0, 20, 6.0, on);
            let d = lab::drape_of(&w.garment, 0, &w.solver.pos, &w.body);
            let r = &by_piece(&w.project, &w.garment, &w.solver.pos)[0];
            println!("| {name} | {} | {:.2} | {:.1} | {:.0} |", if on { "on" } else { "off" }, r.warp.p95 * 100.0, d.crease, d.flare);
        }
    }

    println!("\n## Quality levels: seams and speed\n");
    println!("Denim T-shirt. Milliseconds are for this machine ({} threads).\n", std::thread::available_parallelism().map_or(1, |n| n.get()));
    println!("| quality | particles | ms per frame | seam gap max mm | mean mm | front warp p95 % |\n| --- | --- | --- | --- | --- | --- |");
    for (name, spacing, substeps) in QUALITY {
        let w = wear("Denim", spacing, substeps, if spacing < 6.0 { 3.0 } else { 5.0 }, true);
        let r = &by_piece(&w.project, &w.garment, &w.solver.pos)[0];
        let s = w.solver.stats;
        println!(
            "| {name}, {spacing} mm, {substeps} substeps | {} | {:.1} | {:.2} | {:.2} | {:.2} |",
            s.particles,
            w.ms,
            s.seam_gap,
            s.seam_mean,
            r.warp.p95 * 100.0
        );
    }
}
