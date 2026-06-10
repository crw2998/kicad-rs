//! Device-coordinate transform exactness tests.
//!
//! Expected values are hand-traced from `PLOTTER::userToDeviceCoordinates`
//! (`common/plotters/plotter.cpp:93-115`) and `userToDeviceSize`
//! (`plotter.cpp:118-128`).

use kicad_math::{Vector2D, Vector2I};
use kicad_plot::page_info::PageSizeType;
use kicad_plot::{GerberPlotter, PageInfo, Plotter, PlotterState, PsPlotter, SvgPlotter};
use proptest::prelude::*;

fn state(scale: f64, iu_per_dev: f64, offset: Vector2I, paper: Vector2I) -> PlotterState {
    PlotterState {
        plot_scale: scale,
        iu_per_device_unit: iu_per_dev,
        plot_offset: offset,
        paper_size: paper,
        ..Default::default()
    }
}

#[test]
fn user_to_device_no_mirror() {
    // plotter.cpp:93: pos = coord - offset; x = pos.x*scale;
    // y = paper.y - pos.y*scale; then *= iuPerDeviceUnit.
    let st = state(2.0, 0.5, Vector2I::new(100, 200), Vector2I::new(10000, 8000));

    // pos = (1000, 1000); x = 2000; y = 8000 - 2000 = 6000; * 0.5
    assert_eq!(
        st.user_to_device_coordinates(Vector2I::new(1100, 1200)),
        Vector2D::new(1000.0, 3000.0)
    );
}

#[test]
fn user_to_device_mirror_horizontal() {
    // plotter.cpp:100-103: x = paper.x - pos.x*scale when mirroring horizontally
    let mut st = state(2.0, 0.5, Vector2I::new(100, 200), Vector2I::new(10000, 8000));
    st.plot_mirror = true;
    st.mirror_is_horizontal = true;

    // x = (10000 - 2000) * 0.5 = 4000
    assert_eq!(
        st.user_to_device_coordinates(Vector2I::new(1100, 1200)),
        Vector2D::new(4000.0, 3000.0)
    );
}

#[test]
fn user_to_device_mirror_vertical() {
    // plotter.cpp:104-105: y = pos.y * scale when mirroring vertically
    let mut st = state(2.0, 0.5, Vector2I::new(100, 200), Vector2I::new(10000, 8000));
    st.plot_mirror = true;
    st.mirror_is_horizontal = false;

    // y = 1000*2 * 0.5 = 1000
    assert_eq!(
        st.user_to_device_coordinates(Vector2I::new(1100, 1200)),
        Vector2D::new(1000.0, 1000.0)
    );
}

#[test]
fn user_to_device_yaxis_reversed() {
    // plotter.cpp:108-109: y = paper.y - y when the Y axis is reversed (SVG)
    let mut st = state(2.0, 0.5, Vector2I::new(100, 200), Vector2I::new(10000, 8000));
    st.yaxis_reversed = true;

    // y = 8000 - (8000 - 2000) = 2000; * 0.5 = 1000
    assert_eq!(
        st.user_to_device_coordinates(Vector2I::new(1100, 1200)),
        Vector2D::new(1000.0, 1000.0)
    );
}

#[test]
fn user_to_device_size() {
    let st = state(2.0, 0.25, Vector2I::new(0, 0), Vector2I::new(0, 0));

    // plotter.cpp:118: size * plotScale * iuPerDeviceUnit
    assert_eq!(st.user_to_device_size_v(Vector2I::new(10, 20)), Vector2D::new(5.0, 10.0));
    assert_eq!(st.user_to_device_size(10.0), 5.0);
}

#[test]
fn gerber_viewport_scales() {
    // GERBER_plotter.cpp:124-155: iuPerDeviceUnit =
    // 10^fmt / (iusPerDecimil * 10000) [in], * 25.4 for mm.
    let mut p = GerberPlotter::new();
    // pcbnew scale: 1 IU = 1 nm → 2540 IU per decimil
    p.set_viewport(Vector2I::new(0, 0), 2540.0, 1.0, false);
    p.set_gerber_coordinates_format(6, false);

    // 10^6 / (2540*10000) * 25.4 = 1.0 → device units are nm-sized (10^-6 mm)
    assert!((p.state().iu_per_device_unit - 1.0).abs() < 1e-12);
    assert_eq!(p.state().plot_scale, 1.0);
    assert_eq!(p.state().paper_size, Vector2I::new(0, 0));

    // 1 mm = 1_000_000 IU maps to 1_000_000 device units, Y negated
    // (paper.y = 0 → y = -pos.y); floating-point product, so compare with
    // an epsilon (KiROUND in emitDcode restores exactness).
    let dev = p.state().user_to_device_coordinates(Vector2I::new(1_000_000, 1_000_000));
    assert!((dev.x - 1_000_000.0).abs() < 1e-6);
    assert!((dev.y + 1_000_000.0).abs() < 1e-6);

    // inches, format 3.6
    p.set_gerber_coordinates_format(6, true);
    // 10^6 / (2540*10000) = 0.03937...
    assert!((p.state().iu_per_device_unit - 1.0 / 25.4).abs() < 1e-12);
}

#[test]
fn ps_viewport_scales() {
    // PS_plotter.cpp:286-300: iuPerDeviceUnit = 1/iusPerDecimil (decimils),
    // paper size = page mils * 10 * iusPerDecimil.
    let mut p = PsPlotter::new();
    p.state_mut().page_info = PageInfo::new(PageSizeType::A4, false);
    p.set_viewport(Vector2I::new(0, 0), 2540.0, 1.0, false);

    assert!((p.state().iu_per_device_unit - 1.0 / 2540.0).abs() < 1e-15);
    // A4 landscape = 11693 x 8268 mils
    assert_eq!(
        p.state().paper_size,
        Vector2I::new(11693 * 10 * 2540, 8268 * 10 * 2540)
    );
}

#[test]
fn svg_viewport_scales() {
    // SVG_plotter.cpp:180-199: iuPerDeviceUnit = 1 / (iusPerDecimil/2.54*1000)
    // → device units are mm; Y axis reversed.
    let mut p = SvgPlotter::new();
    p.state_mut().page_info = PageInfo::new(PageSizeType::A4, false);
    p.set_viewport(Vector2I::new(0, 0), 2540.0, 1.0, false);

    let ius_per_mm = 2540.0 / 2.54 * 1000.0; // = 1e6 (nm per mm)
    assert!((p.state().iu_per_device_unit - 1.0 / ius_per_mm).abs() < 1e-18);
    assert!(p.state().yaxis_reversed);

    // With Y reversed, device y == pos.y (in mm)
    let dev = p.state().user_to_device_coordinates(Vector2I::new(2_000_000, 3_000_000));
    assert!((dev.x - 2.0).abs() < 1e-9);
    assert!((dev.y - 3.0).abs() < 1e-9);
}

proptest! {
    /// userToDeviceCoordinates is affine: f(a+d) - f(a) is independent of a.
    #[test]
    fn transform_is_affine(
        ax in -100_000i32..100_000, ay in -100_000i32..100_000,
        bx in -100_000i32..100_000, by in -100_000i32..100_000,
        dx in -10_000i32..10_000, dy in -10_000i32..10_000
    ) {
        let st = state(2.0, 0.5, Vector2I::new(11, -7), Vector2I::new(10000, 8000));
        let a = Vector2I::new(ax, ay);
        let b = Vector2I::new(bx, by);
        let d = Vector2I::new(dx, dy);

        let fa = st.user_to_device_coordinates(a + d) - st.user_to_device_coordinates(a);
        let fb = st.user_to_device_coordinates(b + d) - st.user_to_device_coordinates(b);

        prop_assert!((fa.x - fb.x).abs() < 1e-6);
        prop_assert!((fa.y - fb.y).abs() < 1e-6);
    }

    /// Horizontal mirroring is an involution on the x device coordinate.
    #[test]
    fn mirror_x_relation(x in -100_000i32..100_000, y in -100_000i32..100_000) {
        let st = state(1.0, 1.0, Vector2I::new(0, 0), Vector2I::new(10000, 8000));
        let mut stm = st.clone();
        stm.plot_mirror = true;
        stm.mirror_is_horizontal = true;

        let p = Vector2I::new(x, y);
        let plain = st.user_to_device_coordinates(p);
        let mirrored = stm.user_to_device_coordinates(p);

        // x + x_mirrored = paper.x; y unchanged
        prop_assert!((plain.x + mirrored.x - 10000.0).abs() < 1e-9);
        prop_assert!((plain.y - mirrored.y).abs() < 1e-9);
    }
}
