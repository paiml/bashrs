//! Formal verification specifications for the bashrs workspace.
//!
//! This crate provides design-by-contract specifications using Verus-style
//! pre/postconditions and Kani-style bounded model checking harnesses.

pub mod verification_specs;

#[cfg(test)]
mod build_speed_tests;
#[cfg(test)]
mod release_floor_tests;

// CE-5 (#1236): `ci / test` runs library tests only. The contract gates and the
// contract tests under tests/ are compiled into this target so that job runs them.
#[cfg(test)]
mod contract_gate_tests;
// CE-7 (#1238): every Kani harness a contract cites is a real proof with a recorded successful run.
#[cfg(test)]
mod contract_kani_tests;
// CE-9 (#1240): the Lean model proofs and the discharge summary, checked without `lean` or `lake`.
#[cfg(test)]
mod contract_lean_tests;
#[cfg(test)]
#[path = "../tests/contract_traits.rs"]
mod contract_traits;
#[cfg(test)]
#[path = "../tests/contracts_bump.rs"]
mod contracts_bump;
#[cfg(test)]
#[path = "../tests/contracts_toolchain.rs"]
mod contracts_toolchain;

// CE-6 (#1237): FALSIFY-RDM-001/002 of contracts/readme-root.yaml run in process.
#[cfg(test)]
#[path = "../tests/readme_root_falsification.rs"]
mod readme_root_falsification;
