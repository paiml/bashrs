//! Formal verification specifications for the bashrs workspace.
//!
//! This crate provides design-by-contract specifications using Verus-style
//! pre/postconditions and Kani-style bounded model checking harnesses.

pub mod verification_specs;

#[cfg(test)]
mod build_speed_tests;
#[cfg(test)]
mod release_floor_tests;
