#[allow(clippy::expect_used)] // Parser uses expect() for internal invariants
pub mod parser;

mod nesting;
pub(crate) mod placeholder;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "parser_coverage_tests.rs"]
mod parser_coverage_tests;

#[cfg(test)]
#[path = "parser_coverage_tests2.rs"]
mod parser_coverage_tests2;

#[cfg(test)]
#[path = "parser_coverage_tests3.rs"]
mod parser_coverage_tests3;

#[cfg(test)]
#[path = "parser_coverage_tests4.rs"]
mod parser_coverage_tests4;

#[cfg(test)]
#[path = "parser_coverage_tests5.rs"]
mod parser_coverage_tests5;

#[cfg(test)]
#[path = "parser_unsupported_expr_tests.rs"]
mod parser_unsupported_expr_tests;

pub use parser::parse;
