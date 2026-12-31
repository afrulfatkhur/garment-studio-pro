//! Fabrics. Physical behaviour and appearance are separate and can be mixed freely.
//!
//! # Where the numbers come from
//!
//! The presets are **approximate, typical values** for a named construction, not measurements of a
//! particular cloth. They were chosen by order of magnitude in the units textile laboratories use
//! (the KES-F system and the cantilever stiffness test, ASTM D1388) and converted to SI:
//!
//! | here | laboratory quantity | conversion |
//! | --- | --- | --- |
//! | `warp`, `weft` (N/m) | tensile force per width divided by strain | 1 gf/cm = 0.98 N/m |
//! | `shear` (N/m per radian) | KES shear stiffness G, gf/(cm degree) | x 56 |
//! | `bend_warp`, `bend_weft` (uN m) | KES bending rigidity B, gf cm2/cm | x 98 |
//!
//! To match a real cloth, have it tested and type the results in.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FabricPhysics {
    /// Tensile stiffness along the grain, N/m.
    pub warp: f32,
    /// Tensile stiffness across the grain, N/m.
    pub weft: f32,
    /// In-plane shear stiffness, N/m per radian.
    pub shear: f32,
    /// Bending rigidity when the cloth curves along the grain, uN m.
    pub bend_warp: f32,
    /// Bending rigidity when the cloth curves across the grain, uN m.
    pub bend_weft: f32,
    /// How much pulling one way narrows the other way; the geometric mean of the two directions.
    pub poisson: f32,
    /// g/m2.
    pub density: f32,
    /// mm.
    pub thickness: f32,
    /// Internal friction of the yarns, 0 (springy) to 1 (dead).
    pub damping: f32,
    pub friction: f32,
    /// Largest strain the cloth recovers from in its soft range, percent. Beyond it the yarns are straight
    /// and it resists much harder.
    pub max_stretch: f32,
    /// Strain beyond which part of the stretch stays for good, percent. 0 means never.
    pub yield_stretch: f32,
}

impl Default for FabricPhysics {
    /// A plain cotton; also fills in fields that an older file does not have.
    fn default() -> Self {
        FabricPhysics {
            warp: 16000.0,
            weft: 9000.0,
            shear: 55.0,
            bend_warp: 10.0,
            bend_weft: 6.0,
            poisson: 0.2,
            density: 150.0,
            thickness: 0.4,
            damping: 0.3,
            friction: 0.45,
            max_stretch: 6.0,
            yield_stretch: 8.0,
        }
    }
}

impl FabricPhysics {
    /// Strain per unit of tension along the warp and the weft, m/N.
    pub fn stretch_compliance(&self) -> [f32; 2] {
        [1.0 / self.warp.max(1.0), 1.0 / self.weft.max(1.0)]
    }

    /// Peirce's bending length, mm: how far the cloth sticks out before its own weight bends it.
    /// This is the number that decides how large folds are.
    pub fn bending_length(&self) -> f32 {
        let rigidity = 0.5 * (self.bend_warp + self.bend_weft) * 1e-6;
        (rigidity / (self.density * 0.001 * 9.81)).cbrt() * 1000.0
    }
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
    let physics = |[warp, weft, shear, bend_warp, bend_weft, poisson, density, thickness, damping, friction, max_stretch, yield_stretch]: [f32; 12]| {
        FabricPhysics { warp, weft, shear, bend_warp, bend_weft, poisson, density, thickness, damping, friction, max_stretch, yield_stretch }
    };
    //                    warp     weft     shear   bend warp/weft  pois  g/m2  mm    damp  fric  max%  yield%
    let (physics, look) = match name {
        // Shirting poplin.
        "Cotton" => (physics([16000., 9000., 55., 10., 6., 0.20, 150., 0.40, 0.30, 0.45, 6., 8.]), ([0.86, 0.85, 0.81], 0.85, 0.15, 1.0, Plain, 0.5)),
        // Woven filament, crisper than its weight suggests.
        "Polyester" => (physics([14000., 11000., 45., 8., 7., 0.20, 130., 0.30, 0.20, 0.30, 8., 12.]), ([0.16, 0.36, 0.62], 0.55, 0.25, 1.0, Plain, 0.3)),
        // Single jersey: wales along the grain are about twice as stiff as courses.
        "Jersey knit" => (physics([900., 420., 32., 3.5, 2.2, 0.35, 180., 0.60, 0.40, 0.45, 35., 60.]), ([0.40, 0.48, 0.56], 0.88, 0.25, 1.0, Knit, 0.6)),
        // Warp-knitted sports mesh.
        "Mesh" => (physics([1300., 650., 26., 4., 2.5, 0.35, 110., 0.50, 0.30, 0.35, 30., 50.]), ([0.80, 0.16, 0.16], 0.65, 0.15, 0.85, Mesh, 1.0)),
        // Elastane knit; no permanent set in any normal use.
        "Spandex" => (physics([260., 230., 40., 3., 3., 0.40, 220., 0.60, 0.30, 0.50, 90., 0.]), ([0.10, 0.11, 0.13], 0.45, 0.30, 1.0, Knit, 0.3)),
        // Rigid 12 oz twill.
        "Denim" => (physics([32000., 18000., 220., 130., 70., 0.15, 400., 0.90, 0.50, 0.55, 3., 5.]), ([0.13, 0.20, 0.34], 0.90, 0.05, 1.0, Twill, 1.0)),
        // Habotai weight.
        "Silk" => (physics([11000., 8000., 14., 3., 2., 0.20, 60., 0.12, 0.10, 0.20, 8., 12.]), ([0.78, 0.70, 0.60], 0.35, 0.50, 1.0, Smooth, 0.1)),
        // Coating flannel.
        "Wool" => (physics([7000., 5500., 42., 32., 25., 0.20, 300., 1.40, 0.45, 0.55, 10., 15.]), ([0.35, 0.33, 0.32], 0.95, 0.45, 1.0, Twill, 0.8)),
        "Satin" => (physics([13000., 8000., 20., 9., 4., 0.20, 120., 0.25, 0.15, 0.18, 6., 10.]), ([0.55, 0.10, 0.20], 0.28, 0.40, 1.0, Smooth, 0.1)),
        // Garment leather is a sheet, not a weave: nearly the same every way, and stiff in shear.
        "Leather" => (physics([26000., 24000., 8000., 320., 300., 0.35, 700., 1.20, 0.60, 0.60, 10., 12.]), ([0.20, 0.12, 0.08], 0.50, 0.05, 1.0, Grain, 0.8)),
        _ => return None,
    };
    Some((
        physics,
        FabricLook {
            color: look.0,
            roughness: look.1,
            metallic: 0.0,
            sheen: look.2,
            opacity: look.3,
            weave: look.4,
            relief: look.5,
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
