//! The `.gsp` project file: one SQLite database.

use crate::{Error, Result};
use glam::Vec3;
use gsp_core::{Garment, Project};
use rusqlite::{Connection, OpenFlags, params};
use serde::{Serialize, de::DeserializeOwned};
use std::path::Path;

const FORMAT: u32 = 1;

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
    let project = Project {
        name: meta("name")?,
        pieces: all(&db, "piece")?,
        seams: all(&db, "seam")?,
        fabrics: all(&db, "fabric")?,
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
