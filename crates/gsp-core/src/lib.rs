//! Garment domain model. No I/O and no UI.
//!
//! Patterns are f64 millimetres, y up, outlines counter-clockwise.
//! The 3D world is f32 metres, y up, with the avatar facing +z.

pub mod avatar;
pub mod fabric;
pub mod garment;
pub mod mesh;
pub mod pattern;
pub mod project;
pub mod sewing;
pub mod templates;

pub use avatar::{Avatar, Body, Sex};
pub use fabric::{Fabric, FabricLook, FabricPhysics};
pub use garment::{Anchor, Garment, Placement};
pub use mesh::PieceMesh;
pub use pattern::{Node, Piece};
pub use project::{Project, SimSettings};
pub use sewing::{EdgeRef, Seam};
