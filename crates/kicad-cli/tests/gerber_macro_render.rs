//! Regression tests for notes.md F5: `gerber convert png` must rasterise
//! aperture-macro (`%AM`) flashes. The rasteriser used to parse `%AM` and then
//! draw nothing for every macro flash, so every KiCad `RoundRect` SMD pad
//! vanished from the render.
//!
//! These tests drive the real `kicad-cli-rs` binary and decode the PNG it
//! writes, so they fail on a binary without macro rasterisation.

use std::path::{Path, PathBuf};
use std::process::Command;

use kicad_plot::gerber_plotter::{
    APER_MACRO_OUTLINE5P_HEADER, APER_MACRO_ROT_RECT_HEADER, APER_MACRO_ROUNDRECT_HEADER,
    APER_MACRO_SHAPE_OVAL_HEADER,
};

const DPI: f64 = 600.0;

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/gerber_macros").join(name)
}

/// A decoded RGBA render plus the window it was rendered with (gerber-native
/// mm, Y up), so file coordinates map to pixels exactly.
struct Render {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
    ox: f64,
    top: f64,
    stderr: String,
}

impl Render {
    fn copper(&self, x: f64, y: f64) -> bool {
        let s = DPI / 25.4;
        let c = ((x - self.ox) * s).round() as isize;
        let r = ((self.top - y) * s).round() as isize;
        if c < 0 || r < 0 || c as usize >= self.w || r as usize >= self.h {
            return false;
        }
        let i = (r as usize * self.w + c as usize) * 4;
        // White opaque background; copper is the (black) foreground.
        self.rgba[i + 3] > 0 && self.rgba[i..i + 3] != [255, 255, 255]
    }
}

/// Render `gbr` through `kicad-cli-rs gerber convert png` over the window
/// x in [ox, ox+ww], y in [oy, oy+wh] (mm).
fn render(gbr: &Path, ox: f64, oy: f64, ww: f64, wh: f64) -> Render {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out.png");
    let o = Command::new(env!("CARGO_BIN_EXE_kicad-cli-rs"))
        .args(["gerber", "convert", "png", "--dpi", "600", "--background", "#FFFFFF"])
        .args(["--origin-x", &ox.to_string(), "--origin-y", &oy.to_string()])
        .args(["--window-width", &ww.to_string(), "--window-height", &wh.to_string()])
        .arg("-o")
        .arg(&out)
        .arg(gbr)
        .output()
        .expect("run kicad-cli-rs");
    assert!(o.status.success(), "gerber convert png failed: {}", String::from_utf8_lossy(&o.stderr));
    let decoder = png::Decoder::new(std::fs::File::open(&out).unwrap());
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba, "plotter writes RGBA8");
    buf.truncate(info.buffer_size());
    Render {
        w: info.width as usize,
        h: info.height as usize,
        rgba: buf,
        ox,
        top: oy + wh,
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

/// Every `D03` flash of a gerber: (dcode, aperture name, half-extent x, half-extent y, x, y) in mm.
/// Handles the `%FSLAX46Y46*%` + `%MOMM*%` format KiCad writes.
fn flashes(text: &str) -> Vec<(i32, String, f64, f64, f64, f64)> {
    let mut apertures = std::collections::HashMap::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("%ADD") else { continue };
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let rest = &rest[digits.len()..];
        let (name, params) = rest.trim_end_matches("*%").split_once(',').unwrap();
        let p: Vec<f64> = params.split('X').map(|v| v.parse().unwrap()).collect();
        let (hx, hy) = match name {
            "C" => (p[0] / 2.0, p[0] / 2.0),
            "R" | "O" => (p[0] / 2.0, p[1] / 2.0),
            // radius, then 4 corner centres: extent = max |corner| + radius.
            "RoundRect" => (
                p[1..9].iter().step_by(2).fold(0.0f64, |m, v| m.max(v.abs())) + p[0],
                p[2..9].iter().step_by(2).fold(0.0f64, |m, v| m.max(v.abs())) + p[0],
            ),
            other => panic!("unexpected aperture {other}"),
        };
        apertures.insert(digits.parse::<i32>().unwrap(), (name.to_string(), hx, hy));
    }
    let mut cur = 0;
    let (mut x, mut y) = (0.0, 0.0);
    let mut out = Vec::new();
    for line in text.lines().filter(|l| !l.starts_with('%') && !l.starts_with("G04")) {
        let l = line.trim_end_matches('*');
        if let Some(d) = l.strip_prefix('D') {
            if let Ok(n) = d.parse::<i32>() {
                if n >= 10 {
                    cur = n;
                }
            }
            continue;
        }
        let num = |key: char| -> Option<f64> {
            let i = l.find(key)?;
            let v: String = l[i + 1..].chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
            Some(v.parse::<f64>().ok()? / 1e6)
        };
        if let Some(v) = num('X') {
            x = v;
        }
        if let Some(v) = num('Y') {
            y = v;
        }
        if l.ends_with("D03") {
            let (name, hx, hy) = apertures[&cur].clone();
            out.push((cur, name, hx, hy, x, y));
        }
    }
    out
}

/// F5 acceptance on real plotter output (smoke555 `blinky-F_Cu.gtl`: 27 flashes
/// = 22 RoundRect SMD pads + J1's R and C THT pads + 3 vias). Copper must be
/// present at the centre AND at four points inset to 70% of the pad's
/// half-extent for EVERY flash — a track ending at a pad centre can cover the
/// centre and the points along its own direction, but never all four, so the
/// check cannot pass on track copper alone.
#[test]
fn every_flash_including_roundrect_macro_pads_is_rasterised() {
    let path = data("blinky-F_Cu.gtl");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(APER_MACRO_ROUNDRECT_HEADER),
        "fixture must carry the RoundRect macro exactly as kicad-plot's gerber_plotter emits it"
    );
    let fl = flashes(&text);
    assert_eq!(fl.len(), 27, "fixture flash count");
    let n_macro = fl.iter().filter(|f| f.1 == "RoundRect").count();
    assert_eq!(n_macro, 22, "RoundRect-macro flashes in fixture");

    // Board is 40 x 30 mm at gerber y in [-30, 0]; pad a 1 mm margin.
    let r = render(&path, -1.0, -31.0, 42.0, 32.0);
    let missing: Vec<String> = fl
        .iter()
        .filter(|(_, _, hx, hy, x, y)| {
            ![(0.0, 0.0), (0.7, 0.0), (-0.7, 0.0), (0.0, 0.7), (0.0, -0.7)]
                .iter()
                .all(|(fx, fy)| r.copper(x + fx * hx, y + fy * hy))
        })
        .map(|(d, n, _, _, x, y)| format!("D{d} {n} at ({x}, {y})"))
        .collect();
    assert!(
        missing.is_empty(),
        "{} of {} flashes have no copper in the render (macro flashes dropped?): {missing:#?}\nstderr: {}",
        missing.len(),
        fl.len(),
        r.stderr
    );
    assert!(
        !r.stderr.contains("not supported"),
        "plotter-emitted macros must render without 'not supported' warnings: {}",
        r.stderr
    );
    // Background stays background: a point between pads with no copper.
    assert!(!r.copper(2.0, -2.0), "board corner must stay empty");
}

/// The other macros this repo's plotter emits (RotRect, HorizOval, OutlineNP,
/// FreePoly) plus the standard polygon (5) and thermal (7) primitives with a
/// variable definition and exposure-off: geometry, orientation (rotation is
/// counter-clockwise, Y up) and holes.
#[test]
fn plotter_macros_and_standard_primitives_render_with_correct_geometry() {
    let gbr = format!(
        "%FSLAX46Y46*%\n%MOMM*%\n%LPD*%\nG01*\n{APER_MACRO_ROT_RECT_HEADER}{APER_MACRO_SHAPE_OVAL_HEADER}{APER_MACRO_OUTLINE5P_HEADER}\
%AMFreePoly0*\n4,1,6,-1.000000,-1.000000,1.000000,-1.000000,1.000000,0.000000,0.000000,0.000000,\n\
0.000000,1.000000,-1.000000,1.000000,-1.000000,-1.000000,\n$1*%\n\
%AMThermalVar*\n0 thermal with a derived variable*\n$4=$1x0.5*\n7,0,0,$1,$2,$3,45*\n1,0,$4,0,0*%\n\
%AMPoly*\n5,1,6,0,0,$1,$2*%\n\
%ADD10RotRect,3.000000X1.000000X90.000000*%\n\
%ADD11HorizOval,1.000000X1.000000X0.000000X-1.000000X0.000000X0*%\n\
%ADD12Outline5P,-1.000000X-1.000000X1.000000X-1.000000X1.500000X0.500000X0.000000X1.500000X-1.500000X0.500000X0.000000*%\n\
%ADD13FreePoly0,90.000000*%\n\
%ADD14ThermalVar,3.000000X2.000000X0.400000*%\n\
%ADD15Poly,2.500000X0*%\n\
D10*\nX5000000Y-5000000D03*\nD11*\nX12000000Y-5000000D03*\nD12*\nX19000000Y-5000000D03*\n\
D13*\nX5000000Y-12000000D03*\nD14*\nX12000000Y-12000000D03*\nD15*\nX19000000Y-12000000D03*\nM02*\n"
    );
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("macros.gbr");
    std::fs::write(&path, gbr).unwrap();
    let r = render(&path, 0.0, -16.0, 24.0, 18.0);
    assert!(r.stderr.trim().is_empty(), "no warnings expected: {}", r.stderr);

    // RotRect 3 x 1 rotated 90 deg: tall, not wide.
    assert!(r.copper(5.0, -5.0) && r.copper(5.0, -3.7) && r.copper(5.0, -6.3), "RotRect vertical extent");
    assert!(!r.copper(6.2, -5.0) && !r.copper(3.8, -5.0), "RotRect must not keep its unrotated width");
    // HorizOval: ends at x = +-1 with 0.5 mm radius -> spans 12 +- 1.5.
    assert!(r.copper(10.6, -5.0) && r.copper(13.4, -5.0) && !r.copper(12.0, -4.3), "HorizOval");
    // Outline5P "house": apex at y + 1.5, not below y - 1.1.
    assert!(r.copper(19.0, -3.6) && !r.copper(19.0, -6.2), "Outline5P apex up (Y up)");
    // FreePoly L-shape: notch in (+x,+y) quadrant, rotated 90 deg CCW -> notch in (-x,+y).
    assert!(r.copper(5.5, -11.5), "FreePoly: rotated body quadrant (+x,+y) is copper");
    assert!(!r.copper(4.5, -11.5), "FreePoly: rotated notch quadrant (-x,+y) is empty");
    // Thermal: ring 3/2 mm with 45-deg gaps; centre hole empty; ring copper on axis.
    assert!(!r.copper(12.0, -12.0), "thermal centre must be a hole");
    assert!(r.copper(13.25, -12.0) && r.copper(12.0, -10.75), "thermal ring on the axes");
    assert!(!r.copper(12.0 + 1.25 * std::f64::consts::FRAC_1_SQRT_2, -12.0 + 1.25 * std::f64::consts::FRAC_1_SQRT_2), "thermal gap on the 45-deg diagonal");
    // Regular hexagon, diameter 2.5: vertex on +x at 1.25.
    assert!(r.copper(20.1, -12.0) && !r.copper(19.0, -10.85), "hexagon vertex on +x, flat top");
}

/// Constructs that are not supported are reported, never silently dropped.
#[test]
fn unsupported_macro_primitives_are_warned() {
    let gbr = "%FSLAX46Y46*%\n%MOMM*%\n%AMMix*\n1,1,1.0,0,0*\n6,0,0,5,0.5,0.5,2,0.1,6,0*\n99,1,2*%\n\
%ADD10Mix,1.0*%\n%ADD11Nope,1.0*%\nD10*\nX1000000Y-1000000D03*\nD11*\nX3000000Y-1000000D03*\nM02*\n";
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("warn.gbr");
    std::fs::write(&path, gbr).unwrap();
    let r = render(&path, 0.0, -2.0, 4.0, 2.0);
    for needle in ["primitive 6", "unknown primitive code 99", "undefined aperture macro Nope"] {
        assert!(r.stderr.contains(needle), "expected a warning containing '{needle}': {}", r.stderr);
    }
    // The supported circle in the same macro still renders.
    assert!(r.copper(1.0, -1.0), "circle primitive of a partly-unsupported macro still renders");
}
