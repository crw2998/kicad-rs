//! Drive the `kicad-sch` model + writer to author schematics from scratch.
//! Exposed as a library so multiple binaries can reuse `Builder`:
//!   * `trailcam-gen`  — the synthetic-symbol trail-camera design
//!   * `realref`       — the same idea built from REAL KiCad library symbols
//!   * `verify_lib`    — parses the installed KiCad symbol libraries

#![allow(dead_code)]

pub mod builder;
pub mod lint;
pub mod camera;
pub mod common;
pub mod esp32;
pub mod power;
pub mod sdcard;
