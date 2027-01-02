//! Pure-Rust Horizon Cartographer core (zero `mod_api` imports).
//!
//! Shared between the `horizon_cartographer` native mod crate and the standalone
//! `tests/logic` verification suite so all math, shading, region persistence,
//! waypoint rules, radar classification, config codecs, and PNG encoding can be
//! exhaustively tested anywhere with `cargo test`.

pub mod color;
pub mod config;
pub mod crc32;
pub mod png_export;
pub mod radar;
pub mod screen_kit;
pub mod tile;
pub mod viewport;
pub mod waypoint;
