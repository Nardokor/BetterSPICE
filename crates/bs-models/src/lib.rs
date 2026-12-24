//! bs-models: the vendor SPICE model pipeline (docs/MODELS.md).
//!
//! - [`parse`]: tolerant parser for every SPICE dialect (encodings, continuations, comments,
//!   `.lib` sections, `.include`, `.model`, `.subckt`, encrypted blocks) with file:line diags.
//! - [`deck`]: self-contained extraction of one model / subcircuit and its dependencies.

pub mod cardnet;
pub mod catalog;
pub mod check;
pub mod convert;
pub mod dbench;
pub mod deck;
pub mod digital;
pub mod equiv;
pub mod equiv_multi;
pub mod resolve;
pub mod bench;
pub mod expr;
pub mod fit_error;
pub mod generic;
pub mod ic;
pub mod info;
pub mod live_cover;
pub mod local;
pub mod map;
pub mod moslevel;
pub mod namespace;
pub mod ng;
pub mod ngcompat;
pub mod ngmath;
pub mod parse;
pub mod repair;
pub mod text;
pub mod usermodel;

pub use parse::{Diag, Library, Severity};
pub mod validate;
pub mod cli;
pub mod partname;
pub mod pool;
pub mod pinzero;
pub mod accurate;
pub mod smoke;
pub mod pspice;
pub mod pspice_proc;
pub mod pspice_validate;
