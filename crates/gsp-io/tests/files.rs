use gsp_core::templates::{TShirt, tshirt};
use gsp_core::{Avatar, Body, Garment, Project, Sex};
use gsp_io::mesh3d::Scene;
use gsp_io::{Asset, Drape, Saved, pattern2d, store};
use std::path::PathBuf;

fn shirt() -> (Project, Body) {
    let mut p = Project::default();
    let body = Body::build(&Avatar::default_for(Sex::Male));
    tshirt(&mut p, &TShirt::default(), &body);
    (p, body)
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gsp-test-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn project_round_trip_is_lossless() {
    let (p, body) = shirt();
    let (g, _) = Garment::build(&p, 20.0);
    let pos = g.arrange(&p, &body);
    let s = Saved { drape: Drape::of(&g, &pos), project: p, assets: vec![Asset { id: 7, name: "denim.png".into(), bytes: vec![0, 1, 2, 255] }] };
    let f = dir("round").join("kaos ukuran M.gsp");
    store::save(&f, &s).unwrap();
    store::save(&f, &s).unwrap(); // overwriting an existing save must work too
    let back = store::load(&f).unwrap();
    assert_eq!(back.project, s.project);
    assert_eq!(back.assets, s.assets);
    let (g2, _) = Garment::build(&back.project, 20.0);
    assert_eq!(Drape::restore(&back.drape, &g2).unwrap(), pos);
}

#[test]
fn foreign_files_are_refused() {
    let f = dir("foreign").join("x.gsp");
    std::fs::write(&f, b"hello").unwrap();
    assert!(store::load(&f).is_err());
    assert!(store::load(&f.with_file_name("missing.gsp")).is_err());
}

#[test]
fn svg_round_trip_keeps_size_to_a_hundredth_of_a_millimetre() {
    let (p, _) = shirt();
    let back = pattern2d::import_svg(pattern2d::svg(&p).as_bytes()).unwrap();
    assert_eq!(back.len(), p.pieces.len());
    for (a, b) in p.pieces.iter().zip(&back) {
        assert_eq!(a.nodes.len(), b.nodes.len(), "{}", a.name);
        assert!((a.perimeter() - b.perimeter()).abs() < 0.05, "{}: {} vs {}", a.name, a.perimeter(), b.perimeter());
        let (sa, sb) = (a.bounds().1 - a.bounds().0, b.bounds().1 - b.bounds().0);
        assert!(sa.distance(sb) < 0.01, "{}: {sa} vs {sb}", a.name);
    }
}

#[test]
fn exports_for_outside_validation() {
    let (p, body) = shirt();
    let (g, _) = Garment::build(&p, 20.0);
    let pos = g.arrange(&p, &body);
    let d = std::env::var_os("GSP_EXPORT_DIR").map_or_else(|| dir("export"), PathBuf::from);
    std::fs::write(d.join("shirt.svg"), pattern2d::svg(&p)).unwrap();
    std::fs::write(d.join("shirt.pdf"), pattern2d::pdf(&p)).unwrap();
    std::fs::write(d.join("shirt.dxf"), pattern2d::dxf(&p)).unwrap();
    let s = Scene { project: &p, garment: &g, pos: &pos, assets: &[], body: Some(&body) };
    s.write_obj(&d.join("shirt.obj")).unwrap();
    std::fs::write(d.join("shirt.glb"), s.glb()).unwrap();
}

/// Rewrites a saved project the way format 1 stored fabrics, and opens it again.
#[test]
fn projects_from_the_first_version_get_real_units() {
    let (p, _) = shirt();
    let f = dir("old").join("old.gsp");
    store::save(&f, &Saved { project: p.clone(), ..Default::default() }).unwrap();
    let db = rusqlite::Connection::open(&f).unwrap();
    db.execute("update meta set value = '1' where key = 'format'", []).unwrap();
    // Untouched presets, one that the user made twice as stiff, and one the user named.
    let old = |warp: f32| format!(r#"{{"warp":{warp},"weft":1800,"shear":500,"bend":45,"density":400,"thickness":0.9,"friction":0.55,"max_stretch":2}}"#);
    let set = |name: &str, physics: String| {
        let n = db
            .execute("update fabric set body = json_set(body, '$.physics', json(?1)) where json_extract(body, '$.name') = ?2", [physics.as_str(), name])
            .unwrap();
        assert_eq!(n, 1, "{name}");
    };
    set("Denim", old(2200.0));
    let denim = |p: &Project| p.fabrics.iter().find(|f| f.name == "Denim").unwrap().physics;
    assert_eq!(denim(&store::load(&f).unwrap().project).warp, denim(&p).warp);
    assert_eq!(denim(&store::load(&f).unwrap().project).bend_warp, denim(&p).bend_warp);
    db.execute("update fabric set body = json_set(body, '$.physics.warp', 4400) where json_extract(body, '$.name') = 'Denim'", []).unwrap();
    assert_eq!(denim(&store::load(&f).unwrap().project).warp, denim(&p).warp * 2.0);
    db.execute("update fabric set body = json_set(body, '$.name', 'Kain A') where json_extract(body, '$.name') = 'Denim'", []).unwrap();
    let named = store::load(&f).unwrap().project;
    let q = named.fabrics.iter().find(|f| f.name == "Kain A").unwrap().physics;
    assert!(q.warp > 10000.0 && q.bend_warp > 20.0, "{q:?}");
}
