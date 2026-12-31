use gsp_core::templates::{TShirt, tshirt};
use gsp_core::{Avatar, Body, Garment, Piece, Project, Sex};
use gsp_io::dxf::{self, Unit};
use gsp_io::{Error, pattern2d};
use std::f64::consts::PI;

fn shirt() -> Project {
    let mut p = Project::default();
    tshirt(&mut p, &TShirt::default(), &Body::build(&Avatar::default_for(Sex::Male)));
    p
}

fn close(what: &str, got: f64, want: f64, by: f64) {
    assert!((got - want).abs() < by, "{what}: got {got}, expected {want}");
}

#[test]
fn own_export_comes_back_with_shape_name_notches_grain_and_allowance() {
    let mut p = shirt();
    let e = p.pieces[0].nodes[0].id;
    p.pieces[0].notches.push(gsp_core::pattern::Notch { edge: e, t: 0.3 });
    let d = dxf::read(pattern2d::dxf(&p).as_bytes()).unwrap();
    assert_eq!(d.stated, Some(Unit::Millimetre));
    let back = d.pieces(Unit::Millimetre).unwrap().pieces;
    assert_eq!(back.len(), p.pieces.len());
    for a in &p.pieces {
        let b = back.iter().find(|b| b.name == a.name).unwrap_or_else(|| panic!("{} is missing", a.name));
        close(&a.name, b.perimeter(), a.perimeter(), 0.5);
        close(&a.name, b.area() / a.area(), 1.0, 1e-3);
        close(&a.name, b.seam_allowance, a.seam_allowance, 0.2);
        close(&a.name, b.grain_deg, a.grain_deg, 0.01);
        assert_eq!(b.notches.len(), a.notches.len(), "{}", a.name);
        // A few editable curves, not hundreds of short lines.
        assert!(b.nodes.len() <= a.nodes.len() + 4, "{}: {} points from {}", a.name, b.nodes.len(), a.nodes.len());
    }
}

#[test]
fn swapped_cut_and_sewing_layers_are_recognised() {
    let p = shirt();
    let text = pattern2d::dxf(&p);
    let swapped = text.replace("\n8\n14\n", "\n8\nx\n").replace("\n8\n1\n", "\n8\n14\n").replace("\n8\nx\n", "\n8\n1\n");
    assert_ne!(text, swapped);
    let area = |t: &str| dxf::read(t.as_bytes()).unwrap().pieces(Unit::Millimetre).unwrap().pieces.iter().map(|p| p.area()).sum::<f64>();
    close("area", area(&swapped), area(&text), 1.0);
}

/// `data/aama.dxf` was written by another program; `data/make_aama.py` says how.
#[test]
fn apparel_blocks_with_fold_bulge_and_loose_edges() {
    let d = dxf::read(include_bytes!("data/aama.dxf")).unwrap();
    assert_eq!(d.stated, Some(Unit::Millimetre));
    let i = d.pieces(Unit::Millimetre).unwrap();
    let get = |n: &str| -> &Piece { i.pieces.iter().find(|p| p.name == n).unwrap() };
    let (front, sleeve) = (get("Front"), get("Sleeve"));
    // Opened along the fold: twice the half, and symmetrical.
    let half = 250.0 * 700.0 - PI * 80.0 * 80.0 / 4.0;
    let size = front.bounds().1 - front.bounds().0;
    close("width", size.x, 500.0, 0.1);
    assert!(front.area() < half * 2.0 && front.area() > half * 2.0 * 0.95, "{}", front.area());
    assert_eq!((front.internal.len(), front.notches.len()), (2, 2));
    close("grain", front.grain_deg, 90.0, 0.01);
    close("sleeve grain", sleeve.grain_deg, 0.0, 0.01);
    // The cap is an arc: chord 300, bulge 0.5.
    let sweep = 4.0 * 0.5f64.atan();
    let r = 150.0 / (sweep / 2.0).sin();
    close("sleeve", sleeve.perimeter(), 600.0 + r * sweep, 0.5);
    close("sleeve height", sleeve.bounds().1.y - sleeve.bounds().0.y, 150.0 + 75.0, 0.3);
    assert_eq!(i.notes.len(), 2, "{:?}", i.notes);
    // Both blocks sit at the origin; they must not cover each other.
    let (a, b) = (front.bounds(), sleeve.bounds());
    assert!(front.pos.x + a.1.x <= sleeve.pos.x + b.0.x || sleeve.pos.y + b.1.y <= front.pos.y + a.0.y);
}

#[test]
fn units_change_the_size() {
    let d = dxf::read(include_bytes!("data/aama.dxf")).unwrap();
    let w = |u| {
        let p = &d.pieces(u).unwrap().pieces[1];
        p.bounds().1.x - p.bounds().0.x
    };
    close("inch", w(Unit::Inch) / w(Unit::Millimetre), 25.4, 0.01);
}

#[test]
fn imported_pieces_can_be_meshed() {
    let mut p = Project { pieces: dxf::read(include_bytes!("data/aama.dxf")).unwrap().pieces(Unit::Millimetre).unwrap().pieces, ..Default::default() };
    p.pieces.iter_mut().zip(1..).for_each(|(x, i)| x.id = i);
    let (g, errors) = Garment::build(&p, 14.0);
    assert!(errors.is_empty() && g.len() > 1000, "{errors:?} {}", g.len());
}

#[test]
fn bad_files_are_refused_without_a_crash() {
    let good = include_str!("data/aama.dxf");
    assert!(matches!(dxf::read(b"hello\nworld\n"), Err(Error::Dxf(_))));
    assert!(matches!(dxf::read(b"AutoCAD Binary DXF\r\n\x1a\0"), Err(Error::Dxf(_))));
    assert!(matches!(dxf::read(b""), Err(Error::Dxf(_))));
    let empty = dxf::read(b"0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n").unwrap();
    assert!(matches!(empty.pieces(Unit::Millimetre), Err(Error::NoShapes)));
    // Cut off anywhere, and with numbers replaced by nonsense.
    for n in (0..good.len()).step_by(997) {
        if let Ok(d) = dxf::read(&good.as_bytes()[..n]) {
            let _ = d.pieces(Unit::Inch);
        }
    }
    for bad in ["NaN", "1e999", "-", "0"] {
        if let Ok(d) = dxf::read(good.replace("250.0", bad).as_bytes()) {
            let _ = d.pieces(Unit::Millimetre);
        }
    }
}
