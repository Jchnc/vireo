//! The expressions of the debug console, watches, conditions and log messages: a small Java,
//! with variables, fields, arrays, calls, arithmetic, comparisons, strings and casts, worked
//! out in the stopped program.

mod eval;
mod lex;
mod parse;

pub use eval::{Target, evaluate};
pub use parse::{Expr, parse};
