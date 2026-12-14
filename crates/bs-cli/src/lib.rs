//! Shared headless pieces of BetterSPICE: engine adapter, examples, document ops,
//! schematic renderer, agent hub (control API), browser relay and MCP server.
//! Used by the `bspice` binary and by the desktop app (`src-tauri`).

pub mod app_cmd;
pub mod bom;
pub mod diag;
pub mod drawing;
pub mod examples;
pub mod export_easyeda;
pub mod fsx;
pub mod hub;
pub mod kicad_export;
pub mod mcp;
pub mod mcp_apps;
pub mod mcp_skills;
pub mod ngloop;
pub mod ngnoise;
pub mod ngspice;
pub mod models_cmd;
pub mod model_import;
pub mod model_symbol;
pub mod parts_cmd;
pub mod placement;
pub mod probenames;
pub mod problem_report;
pub mod relay;
pub mod render;
pub mod report;
pub mod sim;
pub mod test_cmd;
pub mod tempsweep;
pub mod textout;
pub mod threads;
pub mod tol_cmd;

pub use bs_doc::{doc, reroute, symbols};
