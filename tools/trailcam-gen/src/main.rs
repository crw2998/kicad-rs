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

    let text = b.finish();
    let path = "/root/workspace/scratch/out/trailcam.kicad_sch";
    fs::write(path, &text).unwrap();
    println!("wrote {path} ({} bytes)", text.len());
}
