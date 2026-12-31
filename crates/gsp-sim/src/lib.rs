//! Cloth simulation: extended position based dynamics with small substeps.
//!
//! Units are metres, seconds and kilograms.

mod solver;
mod worker;

pub use solver::{Solver, Stats};
pub use worker::{Command, Load, Shared, Simulation};
