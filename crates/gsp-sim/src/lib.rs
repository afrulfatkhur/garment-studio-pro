//! Cloth simulation: extended position based dynamics with small substeps.
//!
//! Units are metres, seconds and kilograms.

mod coarse;
pub mod lab;
mod membrane;
mod solver;
pub mod strain;
mod worker;

pub use solver::{Collider, Health, Solver, Stats};
pub use worker::{Command, Load, Shared, Simulation};
