//! `kicad-cli gerber` backend: the gerbview file readers + geometry +
//! info/diff/png implementations (see each submodule for the C++ sources).

pub mod aperture_macro;
pub mod image;
pub mod geometry;
pub mod render;
