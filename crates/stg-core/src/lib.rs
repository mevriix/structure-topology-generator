//! Geometry core for the structure topology generator.
//!
//! Shapes are modelled as signed distance fields (negative inside, positive
//! outside), built from two constrained [`section::Section`]s and a seeded
//! generator, then meshed with surface nets and exported as STL or 3MF.
//! Units are millimetres throughout, with Z up and the bottom section at Z = 0.

mod blunt;
pub mod combine;
pub mod cradle;
mod depth;
mod dressing;
pub mod ends;
pub mod export;
pub mod forms;
pub mod generator;
pub mod headphones;
pub mod import;
pub mod lattice;
pub mod limbs;
mod limits;
mod local;
pub mod mesh;
pub mod model;
pub mod noise;
pub mod picture;
pub mod pose;
pub mod printer;
pub mod rng;
pub mod sculpture;
pub mod sdf;
pub mod section;
pub mod simplify;
pub mod solid;
pub mod solids;
pub mod styles;

pub mod weathering;

pub use generator::{Generated, Params, generate};
pub use mesh::Mesh;
