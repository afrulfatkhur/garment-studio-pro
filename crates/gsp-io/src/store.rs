//! The `.gsp` project file: one SQLite database.

use crate::{Error, Result};
use glam::Vec3;
use gsp_core::templates::RIB;
use gsp_core::{Fabric, Garment, Project};
use rusqlite::{Connection, OpenFlags, params};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::path::Path;

/// 2: fabrics got separate warp and weft bending and real units (see [`upgrade`]).
const FORMAT: u32 = 2;

/// An imported image, stored exactly as it was on disk.
#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub id: u32,
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Draped positions of one piece, usable only with the mesh they were made from.
#[derive(Clone, Debug, PartialEq)]
pub struct Drape {
    pub piece: u32,
    pub mesh_hash: u64,
    pub pos: Vec<Vec3>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    pub project: Project,
    pub assets: Vec<Asset>,
    pub drape: Vec<Drape>,
}

impl Drape {
    pub fn of(g: &Garment, pos: &[Vec3]) -> Vec<Drape> {
        g.meshes.iter().enumerate().map(|(i, m)| Drape { piece: m.piece, mesh_hash: m.hash(), pos: pos[g.range(i)].to_vec() }).collect()
    }

    /// Reassembles positions if every mesh still matches.
    pub fn restore(drape: &[Drape], g: &Garment) -> Option<Vec<Vec3>> {
        let mut out = Vec::with_capacity(g.len());
        for m in &g.meshes {
            let d = drape.iter().find(|d| d.piece == m.piece && d.mesh_hash == m.hash() && d.pos.len() == m.uv.len())?;
            out.extend_from_slice(&d.pos);
        }
        (!out.is_empty()).then_some(out)
    }
}

/// Writes to a temporary file beside the target and renames it, so a crash cannot damage the old save.
pub fn save(path: &Path, s: &Saved) -> Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".saving");
    let tmp = std::path::PathBuf::from(tmp);
    if tmp.exists() {
        std::fs::remove_file(&tmp)?;
    }
    let written = write(&tmp, s);
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn write(path: &Path, s: &Saved) -> Result<()> {
    let mut db = Connection::open(path)?;
    db.pragma_update(None, "journal_mode", "MEMORY")?;
    db.pragma_update(None, "foreign_keys", true)?;
    db.execute_batch(include_str!("schema.sql"))?;
    let tx = db.transaction()?;
    let p = &s.project;
    for (k, v) in [
        ("app", "garment-studio-pro".to_string()),
        ("format", FORMAT.to_string()),
        ("name", p.name.clone()),
        ("avatar", serde_json::to_string(&p.avatar)?),
        ("sim", serde_json::to_string(&p.sim)?),
        ("next_id", p.next_id.to_string()),
    ] {
        tx.execute("insert into meta values (?1, ?2)", params![k, v])?;
    }
    fn put<T: Serialize>(tx: &rusqlite::Transaction, table: &str, rows: &[T], id: impl Fn(&T) -> u32) -> Result<()> {
        let mut q = tx.prepare(&format!("insert into {table} values (?1, ?2, ?3)"))?;
        for (ord, r) in rows.iter().enumerate() {
            q.execute(params![id(r), ord as i64, serde_json::to_string(r)?])?;
        }
        Ok(())
    }
    put(&tx, "piece", &p.pieces, |x| x.id)?;
    put(&tx, "seam", &p.seams, |x| x.id)?;
    put(&tx, "fabric", &p.fabrics, |x| x.id)?;
    for a in &s.assets {
        tx.execute("insert into asset values (?1, ?2, ?3)", params![a.id, a.name, a.bytes])?;
    }
    for d in &s.drape {
        let bytes: Vec<u8> = d.pos.iter().flat_map(|v| v.to_array()).flat_map(f32::to_le_bytes).collect();
        tx.execute("insert into drape values (?1, ?2, ?3)", params![d.piece, d.mesh_hash as i64, bytes])?;
    }
    tx.commit()?;
    db.close().map_err(|(_, e)| e)?;
    Ok(())
}

pub fn load(path: &Path) -> Result<Saved> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let meta = |k: &str| -> Result<String> { db.query_row("select value from meta where key = ?1", [k], |r| r.get(0)).map_err(|_| Error::NotAProject) };
    if meta("app")? != "garment-studio-pro" {
        return Err(Error::NotAProject);
    }
    let format = meta("format")?.parse().unwrap_or(0);
    if format > FORMAT {
        return Err(Error::TooNew(format));
    }
    fn all<T: DeserializeOwned>(db: &Connection, table: &str) -> Result<Vec<T>> {
        let mut q = db.prepare(&format!("select body from {table} order by ord"))?;
        let rows = q.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|r| Ok(serde_json::from_str(&r?)?)).collect()
    }
    let fabrics = if format < 2 {
        all::<Value>(&db, "fabric")?.into_iter().map(|f| Ok(serde_json::from_value(upgrade(f))?)).collect::<Result<_>>()?
    } else {
        all(&db, "fabric")?
    };
    let project = Project {
        name: meta("name")?,
        pieces: all(&db, "piece")?,
        seams: all(&db, "seam")?,
        fabrics,
        avatar: serde_json::from_str(&meta("avatar")?)?,
        sim: serde_json::from_str(&meta("sim")?)?,
        next_id: meta("next_id")?.parse().map_err(|_| Error::NotAProject)?,
    };
    let mut q = db.prepare("select id, name, bytes from asset order by id")?;
    let assets = q.query_map([], |r| Ok(Asset { id: r.get(0)?, name: r.get(1)?, bytes: r.get(2)? }))?.collect::<std::result::Result<_, _>>()?;
    let mut q = db.prepare("select piece, mesh_hash, xyz from drape")?;
    let drape = q
        .query_map([], |r| {
            let raw: Vec<u8> = r.get(2)?;
            let f: Vec<f32> = raw.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
            Ok(Drape { piece: r.get(0)?, mesh_hash: r.get::<_, i64>(1)? as u64, pos: f.as_chunks::<3>().0.iter().copied().map(Vec3::from_array).collect() })
        })?
        .collect::<std::result::Result<_, _>>()?;
    Ok(Saved { project, assets, drape })
}

/// The fabrics of format 1: name, then warp, weft, shear, bend, density, thickness, friction, most stretch.
const OLD: [(&str, [f32; 8]); 11] = [
    ("Cotton", [900., 800., 120., 12., 150., 0.40, 0.45, 4.]),
    ("Polyester", [1000., 900., 150., 9., 130., 0.30, 0.30, 5.]),
    ("Jersey knit", [260., 160., 60., 4., 180., 0.60, 0.45, 18.]),
    ("Mesh", [300., 220., 50., 4., 110., 0.50, 0.35, 15.]),
    ("Spandex", [120., 110., 45., 3., 220., 0.60, 0.50, 40.]),
    ("Denim", [2200., 1800., 500., 45., 400., 0.90, 0.55, 2.]),
    ("Silk", [700., 650., 40., 1.5, 70., 0.15, 0.20, 4.]),
    ("Wool", [800., 700., 160., 22., 300., 1.40, 0.55, 6.]),
    ("Satin", [800., 700., 60., 4., 120., 0.25, 0.18, 4.]),
    ("Leather", [2600., 2400., 900., 70., 700., 1.20, 0.60, 2.]),
    ("Rib knit", [70., 260., 60., 30., 240., 0.9, 0.45, 45.]),
];

/// Format 1 kept stiffness on the old solver's own scale, far below that of real cloth. A fabric gets the new
/// values of the preset it is named after, times whatever the user had changed. Unknown names count as cotton.
fn upgrade(mut fabric: Value) -> Value {
    let name = fabric["name"].as_str().unwrap_or("").to_string();
    let (known, old) = OLD.iter().find(|o| o.0 == name).unwrap_or(&OLD[0]);
    let new = if *known == "Rib knit" { RIB } else { Fabric::from_preset(0, known).map(|f| f.physics).unwrap_or_default() };
    let had = &fabric["physics"];
    let times = |key: &str, i: usize| had[key].as_f64().map_or(1.0, |v| v as f32 / old[i]);
    let bend = times("bend", 3);
    let physics = gsp_core::FabricPhysics {
        warp: new.warp * times("warp", 0),
        weft: new.weft * times("weft", 1),
        shear: new.shear * times("shear", 2),
        bend_warp: new.bend_warp * bend,
        bend_weft: new.bend_weft * bend,
        density: new.density * times("density", 4),
        thickness: new.thickness * times("thickness", 5),
        friction: (new.friction * times("friction", 6)).min(1.0),
        max_stretch: new.max_stretch * times("max_stretch", 7),
        ..new
    };
    fabric["physics"] = serde_json::to_value(physics).unwrap_or_default();
    fabric
}
