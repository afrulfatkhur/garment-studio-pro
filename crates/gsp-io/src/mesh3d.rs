//! 3D export: Wavefront OBJ and binary glTF. Units are metres, y up.

use crate::{Asset, Result};
use glam::{Vec2, Vec3};
use gsp_core::garment::smooth_normals;
use gsp_core::{Body, FabricLook, Garment, Project};
use serde_json::{Value, json};
use std::fmt::Write;
use std::path::Path;

pub struct Scene<'a> {
    pub project: &'a Project,
    pub garment: &'a Garment,
    pub pos: &'a [Vec3],
    pub assets: &'a [Asset],
    /// Include the mannequin.
    pub body: Option<&'a Body>,
}

struct Part {
    name: String,
    material: usize,
    pos: Vec<Vec3>,
    normal: Vec<Vec3>,
    uv: Vec<Vec2>,
    tris: Vec<[u32; 3]>,
}

const SKIN: [f32; 3] = [0.80, 0.76, 0.72];

impl Scene<'_> {
    fn look(&self, fabric: u32) -> (usize, Option<&FabricLook>) {
        let i = self.project.fabrics.iter().position(|f| f.id == fabric).unwrap_or(0);
        (i, self.project.fabrics.get(i).map(|f| &f.look))
    }

    /// v runs downwards in both the texture and glTF, so it is negated here; OBJ flips it back.
    fn parts(&self) -> Vec<Part> {
        let n = smooth_normals(self.garment, self.pos);
        let mut out = vec![];
        for (i, m) in self.garment.meshes.iter().enumerate() {
            let Some(p) = self.project.piece(m.piece) else { continue };
            let (material, look) = self.look(p.fabric);
            let k = 1.0 / look.map_or(100.0, |l| l.texture_mm.max(1.0));
            out.push(Part {
                name: p.name.clone(),
                material,
                pos: self.pos[self.garment.range(i)].to_vec(),
                normal: n[self.garment.range(i)].to_vec(),
                uv: m.uv.iter().map(|q| Vec2::new(q.x as f32, -q.y as f32) * k).collect(),
                tris: m.tris.clone(),
            });
        }
        if let Some(b) = self.body {
            out.push(Part {
                name: "Mannequin".into(),
                material: self.project.fabrics.len(),
                pos: b.verts.clone(),
                normal: b.normals.clone(),
                uv: vec![Vec2::ZERO; b.verts.len()],
                tris: b.tris.clone(),
            });
        }
        out
    }

    fn asset(&self, id: Option<u32>) -> Option<&Asset> {
        self.assets.iter().find(|a| Some(a.id) == id)
    }

    /// Writes `path`, a `.mtl` beside it and any textures it uses.
    pub fn write_obj(&self, path: &Path) -> Result<()> {
        let stem = path.file_stem().map_or("garment".into(), |s| s.to_string_lossy().into_owned());
        let clean = |s: &str| s.replace(char::is_whitespace, "_");
        let mut o = format!("# Garment Studio Pro, metres, y up\nmtllib {}.mtl\n", clean(&stem));
        let mut m = String::new();
        for (i, f) in self.project.fabrics.iter().enumerate() {
            let l = &f.look;
            let c = l.color.map(linear);
            let _ = write!(
                m,
                "newmtl m{i}_{}\nKd {:.4} {:.4} {:.4}\nPr {:.3}\nPm {:.3}\nd {:.3}\n",
                clean(&f.name),
                c[0],
                c[1],
                c[2],
                l.roughness,
                l.metallic,
                l.opacity
            );
            let used = self.project.pieces.iter().any(|p| p.fabric == f.id);
            for (key, id) in [("map_Kd", l.texture), ("norm", l.normal_map)] {
                if let Some(a) = self.asset(id).filter(|_| used) {
                    let file = format!("{}_{}.{}", clean(&stem), a.id, extension(&a.bytes));
                    std::fs::write(path.with_file_name(&file), &a.bytes)?;
                    let _ = writeln!(m, "{key} {file}");
                }
            }
        }
        let _ = write!(m, "newmtl mannequin\nKd {:.4} {:.4} {:.4}\n", linear(SKIN[0]), linear(SKIN[1]), linear(SKIN[2]));
        let mut base = 1;
        for p in self.parts() {
            let mat = self.project.fabrics.get(p.material).map_or("mannequin".into(), |f| format!("m{}_{}", p.material, clean(&f.name)));
            let _ = writeln!(o, "o {}\nusemtl {mat}", clean(&p.name));
            for v in &p.pos {
                let _ = writeln!(o, "v {:.6} {:.6} {:.6}", v.x, v.y, v.z);
            }
            for v in &p.uv {
                let _ = writeln!(o, "vt {:.6} {:.6}", v.x, -v.y);
            }
            for v in &p.normal {
                let _ = writeln!(o, "vn {:.4} {:.4} {:.4}", v.x, v.y, v.z);
            }
            for t in &p.tris {
                let [a, b, c] = t.map(|i| i + base);
                let _ = writeln!(o, "f {a}/{a}/{a} {b}/{b}/{b} {c}/{c}/{c}");
            }
            base += p.pos.len() as u32;
        }
        std::fs::write(path, o)?;
        std::fs::write(path.with_file_name(format!("{}.mtl", clean(&stem))), m)?;
        Ok(())
    }

    pub fn glb(&self) -> Vec<u8> {
        let mut bin: Vec<u8> = vec![];
        let (mut views, mut acc, mut meshes, mut nodes): (Vec<Value>, Vec<Value>, Vec<Value>, Vec<Value>) = Default::default();
        let mut view = |bytes: &[u8], target: Option<u32>| {
            let at = bin.len();
            bin.extend_from_slice(bytes);
            bin.resize(bin.len().next_multiple_of(4), 0);
            let mut v = json!({"buffer": 0, "byteOffset": at, "byteLength": bytes.len()});
            if let Some(t) = target {
                v["target"] = json!(t);
            }
            views.push(v);
            views.len() - 1
        };
        for p in self.parts() {
            let floats = |it: &mut dyn Iterator<Item = f32>| it.flat_map(f32::to_le_bytes).collect::<Vec<u8>>();
            let (lo, hi) = p.pos.iter().fold((Vec3::MAX, Vec3::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
            let n = p.pos.len();
            let first = acc.len();
            let v = view(&floats(&mut p.pos.iter().flat_map(|v| v.to_array())), Some(34962));
            acc.push(json!({"bufferView": v, "componentType": 5126, "count": n, "type": "VEC3", "min": lo.to_array(), "max": hi.to_array()}));
            let v = view(&floats(&mut p.normal.iter().flat_map(|v| v.to_array())), Some(34962));
            acc.push(json!({"bufferView": v, "componentType": 5126, "count": n, "type": "VEC3"}));
            let v = view(&floats(&mut p.uv.iter().flat_map(|v| v.to_array())), Some(34962));
            acc.push(json!({"bufferView": v, "componentType": 5126, "count": n, "type": "VEC2"}));
            let idx: Vec<u8> = p.tris.iter().flatten().flat_map(|i| i.to_le_bytes()).collect();
            let v = view(&idx, Some(34963));
            acc.push(json!({"bufferView": v, "componentType": 5125, "count": p.tris.len() * 3, "type": "SCALAR"}));
            nodes.push(json!({"name": p.name, "mesh": meshes.len()}));
            meshes.push(json!({"name": p.name, "primitives": [{
                "attributes": {"POSITION": first, "NORMAL": first + 1, "TEXCOORD_0": first + 2},
                "indices": first + 3, "material": p.material}]}));
        }
        let (mut images, mut textures, mut materials): (Vec<Value>, Vec<Value>, Vec<Value>) = Default::default();
        for f in &self.project.fabrics {
            let l = &f.look;
            let used = self.project.pieces.iter().any(|p| p.fabric == f.id);
            let mut tex = |id: Option<u32>| {
                let a = self.asset(id).filter(|_| used)?;
                let v = view(&a.bytes, None);
                let mime = if extension(&a.bytes) == "png" { "image/png" } else { "image/jpeg" };
                textures.push(json!({"source": images.len()}));
                images.push(json!({"bufferView": v, "mimeType": mime, "name": a.name}));
                Some(textures.len() - 1)
            };
            let c = l.color.map(linear);
            let mut m = json!({"name": f.name, "doubleSided": true, "pbrMetallicRoughness": {
                "baseColorFactor": [c[0], c[1], c[2], l.opacity], "metallicFactor": l.metallic, "roughnessFactor": l.roughness}});
            if let Some(t) = tex(l.texture) {
                m["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": t});
            }
            if let Some(t) = tex(l.normal_map) {
                m["normalTexture"] = json!({"index": t});
            }
            if l.opacity < 1.0 {
                m["alphaMode"] = json!("BLEND");
            }
            materials.push(m);
        }
        let s = SKIN.map(linear);
        materials.push(
            json!({"name": "Mannequin", "pbrMetallicRoughness": {"baseColorFactor": [s[0], s[1], s[2], 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.6}}),
        );
        let mut doc = json!({
            "asset": {"version": "2.0", "generator": "Garment Studio Pro"},
            "scene": 0, "scenes": [{"nodes": (0..nodes.len()).collect::<Vec<_>>()}],
            "nodes": nodes, "meshes": meshes, "materials": materials,
            "accessors": acc, "bufferViews": views, "buffers": [{"byteLength": bin.len()}]});
        if !images.is_empty() {
            doc["images"] = json!(images);
            doc["textures"] = json!(textures);
        }
        let mut text = doc.to_string().into_bytes();
        text.resize(text.len().next_multiple_of(4), b' ');
        let mut out = vec![];
        for w in [0x46546C67u32, 2, (28 + text.len() + bin.len()) as u32, text.len() as u32, 0x4E4F534A] {
            out.extend(w.to_le_bytes());
        }
        out.extend(&text);
        out.extend((bin.len() as u32).to_le_bytes());
        out.extend(0x004E4942u32.to_le_bytes());
        out.extend(&bin);
        out
    }
}

fn extension(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") { "png" } else { "jpg" }
}

fn linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}
