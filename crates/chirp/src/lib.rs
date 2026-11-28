//! Chirp, Vireo's HTTP client: the format of `.http` files, the variables of a request, cURL in
//! and out, and the engine that sends a request and brings back what the server says.
//!
//! Nothing here draws or touches the window: the workspace shows requests and answers, and calls
//! the engine on a thread of its own. Nothing is ever sent but by [`spawn`] or [`send`], which
//! only run when asked.

pub mod collection;
pub mod cookies;
pub mod curl;
pub mod day;
pub mod draft;
pub mod dynamic;
pub mod engine;
pub mod env;
pub mod history;
pub mod model;
pub mod parse;
pub mod prepare;
pub mod secrets;
pub mod tls;
pub mod vars;
pub mod view;
pub mod write;

pub use cookies::{Cookie, CookieJar};
pub use dynamic::Dynamic;
pub use engine::{
    Cancel, Event, Head, Hop, Options, ProxyMode, Response, SendError, Session, Update, send, spawn,
};
pub use env::Environments;
pub use model::{Header, Request, Settings};
pub use parse::{Document, Entry, parse};
pub use prepare::{Context, PrepareError, Prepared, fill, prepare};
pub use vars::{Answer, Expanded, Piece, Variables, expand, pieces};
