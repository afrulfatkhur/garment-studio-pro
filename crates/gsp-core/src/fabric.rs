//! Fabrics. Physical behaviour and appearance are separate and can be mixed freely.
//!
//! The presets are starting values chosen to behave plausibly in this solver.
//! They are not laboratory measurements of real cloth.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FabricPhysics {
    /// Tensile stiffness along the grain, N/m.
    pub warp: f32,
    /// Tensile stiffness across the grain, N/m.
    pub weft: f32,
    /// Diagonal stiffness, N/m.
    pub shear: f32,
    /// Fold resistance, 0 (liquid) to 100 (board).
    pub bend: f32,
    /// g/m².
    pub density: f32,
    /// mm.
    pub thickness: f32,
    pub friction: f32,
    /// Hard limit on how far an edge may stretch, in percent.
    pub max_stretch: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Weave {
    Plain,
    Twill,
    Knit,
    Mesh,
    Smooth,
    Grain,
}

impl Weave {
    pub const ALL: [Weave; 6] = [Weave::Plain, Weave::Twill, Weave::Knit, Weave::Mesh, Weave::Smooth, Weave::Grain];
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FabricLook {
    /// sRGB.
    pub color: [f32; 3],
    pub roughness: f32,
    pub metallic: f32,
    pub sheen: f32,
    pub opacity: f32,
    pub weave: Weave,
    /// Depth of the woven surface relief.
    pub relief: f32,
    /// Asset id of an imported colour texture.
    #[serde(default)]
    pub texture: Option<u32>,
    /// Asset id of an imported tangent-space normal map.
    #[serde(default)]
    pub normal_map: Option<u32>,
    /// Width of one texture repeat, mm.
    pub texture_mm: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fabric {
    pub id: u32,
    pub name: String,
    pub physics: FabricPhysics,
    pub look: FabricLook,
}

pub const PRESETS: [&str; 10] = ["Cotton", "Polyester", "Jersey knit", "Mesh", "Spandex", "Denim", "Silk", "Wool", "Satin", "Leather"];

pub fn preset(name: &str) -> Option<(FabricPhysics, FabricLook)> {
    use Weave::*;
    //          warp   weft   shear bend  g/m²  mm    fric  max%   colour              rough sheen opac weave   relief
    let r = match name {
        "Cotton" => (900., 800., 120., 12., 150., 0.40, 0.45, 4., [0.86, 0.85, 0.81], 0.85, 0.15, 1.0, Plain, 0.5),
        "Polyester" => (1000., 900., 150., 9., 130., 0.30, 0.30, 5., [0.16, 0.36, 0.62], 0.55, 0.25, 1.0, Plain, 0.3),
        "Jersey knit" => (260., 160., 60., 4., 180., 0.60, 0.45, 18., [0.40, 0.48, 0.56], 0.88, 0.25, 1.0, Knit, 0.6),
        "Mesh" => (300., 220., 50., 4., 110., 0.50, 0.35, 15., [0.80, 0.16, 0.16], 0.65, 0.15, 0.85, Mesh, 1.0),
        "Spandex" => (120., 110., 45., 3., 220., 0.60, 0.50, 40., [0.10, 0.11, 0.13], 0.45, 0.30, 1.0, Knit, 0.3),
        "Denim" => (2200., 1800., 500., 45., 400., 0.90, 0.55, 2., [0.13, 0.20, 0.34], 0.90, 0.05, 1.0, Twill, 1.0),
        "Silk" => (700., 650., 40., 1.5, 70., 0.15, 0.20, 4., [0.78, 0.70, 0.60], 0.35, 0.50, 1.0, Smooth, 0.1),
        "Wool" => (800., 700., 160., 22., 300., 1.40, 0.55, 6., [0.35, 0.33, 0.32], 0.95, 0.45, 1.0, Twill, 0.8),
        "Satin" => (800., 700., 60., 4., 120., 0.25, 0.18, 4., [0.55, 0.10, 0.20], 0.28, 0.40, 1.0, Smooth, 0.1),
        "Leather" => (2600., 2400., 900., 70., 700., 1.20, 0.60, 2., [0.20, 0.12, 0.08], 0.50, 0.05, 1.0, Grain, 0.8),
        _ => return None,
    };
    Some((
        FabricPhysics { warp: r.0, weft: r.1, shear: r.2, bend: r.3, density: r.4, thickness: r.5, friction: r.6, max_stretch: r.7 },
        FabricLook {
            color: r.8,
            roughness: r.9,
            metallic: 0.0,
            sheen: r.10,
            opacity: r.11,
            weave: r.12,
            relief: r.13,
            texture: None,
            normal_map: None,
            texture_mm: 100.0,
        },
    ))
}

impl Fabric {
    pub fn from_preset(id: u32, name: &str) -> Option<Fabric> {
        preset(name).map(|(physics, look)| Fabric { id, name: name.into(), physics, look })
    }
}
