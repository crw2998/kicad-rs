use kicad_settings::color_settings::create_builtin_color_settings;
use kicad_settings::layer_ids::{LAYER_PCB_BACKGROUND, LAYER_GRID, F_CU, B_CU};

#[test]
fn builtin_default_background() {
    let builtins = create_builtin_color_settings();
    for theme in &builtins {
        let bg = theme.get_color(LAYER_PCB_BACKGROUND);
        let grid = theme.get_color(LAYER_GRID);
        println!(
            "{}: bg=({:.3},{:.3},{:.3},{:.3}) grid=({:.3},{:.3},{:.3}) fcu={:?} bcu={:?}",
            theme.name(), bg.r, bg.g, bg.b, bg.a, grid.r, grid.g, grid.b,
            theme.get_color(F_CU), theme.get_color(B_CU)
        );
    }
}
