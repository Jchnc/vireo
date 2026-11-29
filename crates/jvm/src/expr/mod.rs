//! The expressions of the debug console, watches, conditions and log messages: a small Java,
//! with variables, fields, arrays, calls, arithmetic, comparisons, strings, casts, `instanceof`
//! and `new`, worked out in the stopped program. Lambdas are not: the program cannot be given
//! the class one would be.

mod eval;
mod lex;
mod parse;

pub use eval::{Target, evaluate};
pub use parse::{Expr, parse};
