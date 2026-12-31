//! Files: the `.gsp` project, pattern exchange (SVG, PDF, DXF) and mesh export (OBJ, GLB).

pub mod dxf;
pub mod mesh3d;
pub mod pattern2d;
pub mod store;

pub use store::{Asset, Drape, Saved};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    File(#[from] std::io::Error),
    #[error("project database: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("project data: {0}")]
    Data(#[from] serde_json::Error),
    #[error("SVG: {0}")]
    Svg(#[from] usvg::Error),
    #[error("{0}")]
    Dxf(&'static str),
    #[error("This file is not a Garment Studio Pro project")]
    NotAProject,
    #[error("This project was made by a newer version (format {0})")]
    TooNew(u32),
    #[error("No closed shapes were found in this file")]
    NoShapes,
}

pub type Result<T> = std::result::Result<T, Error>;
