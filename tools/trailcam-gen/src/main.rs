//! Generate a 12 V trail-camera schematic by driving the kicad-sch model +
//! writer directly (no GUI). Composed from four independently-authored blocks
//! that connect through shared net names (see BLOCK-AUTHOR-GUIDE.md).

// The Builder exposes a broad authoring API; not every helper is used by this
// particular design.
#![allow(dead_code)]

use trailcam_gen::builder::Builder;
use trailcam_gen::{camera, common, esp32, power, sdcard};
use std::fs;

fn main() {
    let mut b = Builder::new("12V Trail Camera — ESP32 + OV2640 + microSD");

    common::define_common(&mut b);
    power::build(&mut b); // 12V in -> MP1584 buck -> 5V -> AMS1117 -> 3V3
    esp32::build(&mut b); // ESP32-WROOM-32 MCU + straps, drives CAM_*/SD_* nets
    camera::build(&mut b); // OV2640 camera module on the DVP bus
    sdcard::build(&mut b); // microSD socket on the SD bus

    // `save` writes the schematic AND a project `sym-lib-table` + a
    // `.kicad_sym` for the synthetic symbols, so `sch erc` can resolve every
    // library nickname instead of raising one `lib_symbol_issues` warning per
    // placed symbol.
    let dir = std::path::Path::new("/root/workspace/scratch/out");
    let path = b.save(dir, "trailcam").unwrap();
    let len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    println!("wrote {} ({len} bytes) + sym-lib-table", path.display());
}
