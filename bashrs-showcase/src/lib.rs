//! The browser page of `bashrs showcase` (#1361).
//!
//! [`page`] turns a script into HTML and holds everything that can be tested
//! without a browser. `dom` connects it to the controls.
//!
//! Contract: `purify-showcase-v1`.

pub mod page;

#[cfg(target_arch = "wasm32")]
mod dom;
