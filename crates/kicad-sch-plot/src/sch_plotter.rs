//! `SCH_PLOTTER` orchestration (`eeschema/sch_plotter.cpp`).
//!
//! Headless multi-page schematic plotting.  The CLI front-end
//! (`kicad/cli/command_sch_export_plot.cpp`) builds a [`SchPlotOpts`] and a
//! [`PlotFormat`] and calls [`SchPlotter::plot`]; the produced bytes are
//! returned per output file so the caller can persist them.

use std::path::{Path, PathBuf};

use kicad_math::Vector2I;
use kicad_plot::page_info::{PageInfo, PageSizeType};
use kicad_plot::types::{Color4D, PlotFormat};
use kicad_plot::{DxfPlotter, Plotter, PsPlotter, SvgPlotter};
use kicad_sch::sch_screen::SchItem;
use kicad_sch_conn::schematic::{LoadError, Schematic};
use kicad_sch_conn::sch_sheet_path::{SheetList, SheetPath};

use crate::items;
use crate::plot_opts::{PageFormatReq, SchPlotOpts};
use crate::render_settings as rs;
use crate::theme;

/// Schematic IU per mil = 254 (`schIUScale.IU_PER_MILS`).
fn iu_per_mils() -> f64 {
    rs::iu_per_mils()
}

/// The value passed to `Plotter::set_viewport` as `ius_per_decimil`:
/// `schIUScale.IU_PER_MILS / 10` = 25.4.
fn ius_per_decimil() -> f64 {
    iu_per_mils() / 10.0
}

/// One produced output file: its path and the rendered bytes.
#[derive(Debug, Clone)]
pub struct PlotOutput {
    /// Absolute path the file should be written to.
    pub path: PathBuf,
    /// Rendered bytes (SVG/PS/DXF text, or PDF binary).
    pub bytes: Vec<u8>,
}

/// Errors raised by the schematic plotter.
#[derive(Debug, thiserror::Error)]
pub enum SchPlotError {
    /// The schematic (or one of its sub-sheets) failed to load.
    #[error("failed to load schematic: {0}")]
    Load(#[from] LoadError),
    /// No sheets matched the requested page selection.
    #[error("no sheets to plot")]
    NoSheets,
    /// The requested format is not supported headless.
    #[error("unsupported plot format: {0:?}")]
    Unsupported(PlotFormat),
}

/// `SCH_PLOTTER`.
pub struct SchPlotter {
    schematic: Schematic,
    last_output_file_path: Option<PathBuf>,
    /// Non-fatal messages raised while rendering (currently: drawing-sheet
    /// content that could not be plotted).  The C++ passes a `REPORTER*`
    /// around for this; collecting them lets the CLI print them to stderr.
    warnings: Vec<String>,
    /// `(sheet KIID path, item uuid)` pairs whose `SCH_CONNECTION` is a bus
    /// (`SCH_LABEL_BASE::Plot`: `layer = connection->IsBus() ? LAYER_BUS :
    /// m_layer`).  Computed once per `plot()` from the connection graph.
    bus_items: std::collections::HashSet<(kicad_core::kiid::KiidPath, kicad_core::kiid::Kiid)>,
}

impl SchPlotter {
    /// Load a schematic from its root `.kicad_sch` file.
    pub fn load(root: &Path) -> Result<SchPlotter, SchPlotError> {
        let schematic = Schematic::load(root)?;
        Ok(SchPlotter::new(schematic))
    }

    /// Construct from an already-loaded [`Schematic`].
    pub fn new(schematic: Schematic) -> SchPlotter {
        SchPlotter {
            schematic,
            last_output_file_path: None,
            warnings: Vec::new(),
            bus_items: Default::default(),
        }
    }

    /// `SCH_PLOTTER::GetLastOutputFilePath()`.
    pub fn last_output_file_path(&self) -> Option<&Path> {
        self.last_output_file_path.as_deref()
    }

    /// Non-fatal messages raised by the last [`SchPlotter::plot`] call (the
    /// C++ `REPORTER` stream).  Each is worth printing to stderr: they name
    /// drawing-sheet content that was requested but not drawn.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// `SCH_PLOTTER::Plot` — render every requested sheet for the given
    /// format and return one [`PlotOutput`] per produced file.
    ///
    /// SVG/PS/DXF produce one file per sheet; PDF produces a single
    /// multi-page file.
    pub fn plot(
        &mut self,
        format: PlotFormat,
        opts: &SchPlotOpts,
    ) -> Result<Vec<PlotOutput>, SchPlotError> {
        self.bus_items = compute_bus_items(&self.schematic);
        self.warnings.clear();
        match format {
            PlotFormat::Svg => self.create_per_sheet(opts, PlotFormat::Svg),
            PlotFormat::Post => self.create_per_sheet(opts, PlotFormat::Post),
            PlotFormat::Dxf => self.create_per_sheet(opts, PlotFormat::Dxf),
            PlotFormat::Png => self.create_per_sheet(opts, PlotFormat::Png),
            PlotFormat::Pdf => self.create_pdf(opts),
            other => Err(SchPlotError::Unsupported(other)),
        }
    }

    /// Build the ordered list of sheet paths to plot, honouring `plot_all`
    /// and the explicit page selection.
    fn sheet_list(&self, opts: &SchPlotOpts) -> SheetList {
        let mut list = SheetList::build(&self.schematic);
        list.sort_by_page_numbers(&self.schematic, true);

        if !opts.plot_pages.is_empty() {
            list.paths.retain(|p| {
                let n = p.page_number(&self.schematic);
                opts.plot_pages.iter().any(|sel| sel == &n)
            });
        }

        list
    }

    /// The screen index backing a sheet path's last node.
    fn screen_of(&self, path: &SheetPath) -> Option<usize> {
        path.last_screen()
    }

    /// `SCHEMATIC::GetUniqueFilenameForCurrentSheet` (`eeschema/schematic.cpp:1114`),
    /// plus the `/` and `\` sanitisation the plot paths apply afterwards
    /// (`eeschema/sch_plotter.cpp:79-80, 384-385, 539-540, 899-900`).
    ///
    /// > Filename is rootSheetName-sheetName-...-sheetName
    ///
    /// i.e. the *root file's* stem, then `"-" + SCH_SHEET::GetName()` for every
    /// further node on the path — **not** the `/`-joined human-readable path.
    /// 9.0.2 (`schematic.cpp:656`) is identical apart from master's
    /// virtual-root skip (`schematic.cpp:1120-1127`), which has no analogue
    /// here: our [`SheetPath`] never carries a virtual root node.
    fn sheet_filename(&self, path: &SheetPath) -> String {
        // `wxFileName rootFn( CurrentSheet().at( 0 )->GetFileName() ); rootFn.GetName()`
        let mut base = self
            .schematic
            .screens
            .get(self.schematic.root_screen)
            .and_then(|s| s.abs_path.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Schematic".to_owned());

        for node in path.nodes.iter().skip(1) {
            base.push('-');
            base.push_str(&self.schematic.sheet_shown_name(node));
        }

        // `fname.Replace( "/", "_" ); fname.Replace( "\\", "_" );`
        base.replace(['/', '\\'], "_")
    }

    fn output_path(&self, opts: &SchPlotOpts, fname: &str, ext: &str) -> PathBuf {
        if !opts.output_file.is_empty() {
            return PathBuf::from(&opts.output_file);
        }

        let dir = if opts.output_directory.is_empty() {
            PathBuf::from(".")
        } else {
            PathBuf::from(&opts.output_directory)
        };

        dir.join(format!("{fname}.{ext}"))
    }

    /// Compute the plot page given the page-size-select option.
    fn plot_page(&self, actual: &PageInfo, select: PageFormatReq) -> PageInfo {
        match select {
            PageFormatReq::A => PageInfo::new(PageSizeType::A, actual.is_portrait()),
            PageFormatReq::A4 => PageInfo::new(PageSizeType::A4, actual.is_portrait()),
            PageFormatReq::Auto => actual.clone(),
        }
    }

    /// SVG / PS / DXF: one file per sheet.
    fn create_per_sheet(
        &mut self,
        opts: &SchPlotOpts,
        format: PlotFormat,
    ) -> Result<Vec<PlotOutput>, SchPlotError> {
        let list = self.sheet_list(opts);
        if list.paths.is_empty() {
            return Err(SchPlotError::NoSheets);
        }

        let ext = kicad_plot::plotter::get_default_plot_extension(format);
        let mut outputs = Vec::new();

        // Collect (screen_idx, fname) first to avoid borrow conflicts.
        let jobs: Vec<(usize, String, SheetPath)> = list
            .paths
            .iter()
            .filter_map(|p| self.screen_of(p).map(|s| (s, self.sheet_filename(p), p.clone())))
            .collect();

        let mut warnings: Vec<String> = Vec::new();

        for (screen_idx, fname, path) in jobs {
            let (bytes, mut warns) = self.render_one_sheet(format, screen_idx, &path, opts);
            warnings.append(&mut warns);
            let out_path = self.output_path(opts, &fname, ext);
            self.last_output_file_path = Some(out_path.clone());
            outputs.push(PlotOutput { path: out_path, bytes });
        }

        dedup_warnings(&mut warnings);
        self.warnings.append(&mut warnings);

        Ok(outputs)
    }

    /// Render a single sheet to a fresh plotter of the requested format.
    /// Returns the bytes plus any non-fatal warnings raised while rendering.
    fn render_one_sheet(
        &self,
        format: PlotFormat,
        screen_idx: usize,
        path: &SheetPath,
        opts: &SchPlotOpts,
    ) -> (Vec<u8>, Vec<String>) {
        match format {
            PlotFormat::Svg => {
                let mut p = SvgPlotter::new();
                p.state_mut().creator = "Eeschema-SVG".to_owned();
                let warns = self.run_one_sheet(&mut p, screen_idx, path, opts);
                (p.into_output(), warns)
            }
            PlotFormat::Post => {
                let mut p = PsPlotter::new();
                p.state_mut().creator = "Eeschema-PS".to_owned();
                let warns = self.run_one_sheet(&mut p, screen_idx, path, opts);
                (p.into_output(), warns)
            }
            PlotFormat::Dxf => {
                let mut p = DxfPlotter::new();
                p.state_mut().creator = "Eeschema-DXF".to_owned();
                let warns = self.run_one_sheet(&mut p, screen_idx, path, opts);
                (p.into_output(), warns)
            }
            PlotFormat::Png => {
                // `SCH_PLOTTER::plotOneSheetPNG` (`sch_plotter.cpp:760`):
                // pixel size from the plot page at the clamped DPI.
                let mut p = kicad_plot::PngPlotter::new();
                p.state_mut().creator = "Eeschema-PNG".to_owned();

                let screen = &self.schematic.screens[screen_idx];
                let plot_page = self.plot_page(&screen.file.paper, opts.page_size_select);
                let dpi = opts
                    .png_dpi
                    .clamp(kicad_plot::png_plotter::MIN_PNG_DPI, kicad_plot::png_plotter::MAX_PNG_DPI);
                let pixel_w =
                    kicad_core::kiround(plot_page.get_width_mils() * dpi as f64 / 1000.0);
                let pixel_h =
                    kicad_core::kiround(plot_page.get_height_mils() * dpi as f64 / 1000.0);
                p.set_pixel_size(pixel_w, pixel_h);
                p.set_resolution(dpi);
                p.set_antialias(opts.png_antialias);
                let warns = self.run_one_sheet(&mut p, screen_idx, path, opts);
                (p.into_output(), warns)
            }
            _ => (Vec::new(), Vec::new()),
        }
    }

    /// Configure a concrete plotter, start it, plot the sheet and end it.
    fn run_one_sheet<P: Plotter>(
        &self,
        plotter: &mut P,
        screen_idx: usize,
        path: &SheetPath,
        opts: &SchPlotOpts,
    ) -> Vec<String> {
        let screen = &self.schematic.screens[screen_idx];
        let actual = &screen.file.paper;
        let plot_page = self.plot_page(actual, opts.page_size_select);

        let scalex = plot_page.get_width_mils() / actual.get_width_mils();
        let scaley = plot_page.get_height_mils() / actual.get_height_mils();
        let scale = scalex.min(scaley);

        let color_mode = !opts.black_and_white;
        {
            let st = plotter.state_mut();
            st.color_mode = color_mode;
            st.page_info = plot_page.clone();
            st.render_settings.default_pen_width = rs::default_pen_width();
            st.render_settings.min_pen_width = rs::min_pen_width();
            st.render_settings.background_color = theme::SCHEMATIC_BACKGROUND;
        }

        plotter.set_viewport(Vector2I::new(0, 0), ius_per_decimil(), scale, false);
        let page_no = path.page_number(&self.schematic);
        plotter.open_file("");
        plotter.start_plot(&page_no);

        let warnings = self.plot_sheet_contents(plotter, screen_idx, path, opts, color_mode);

        plotter.end_plot();

        warnings
    }

    /// Shared body: background fill, drawing sheet, then the screen items.
    /// Returns the drawing-sheet warnings (empty when the sheet is excluded).
    fn plot_sheet_contents(
        &self,
        plotter: &mut dyn Plotter,
        screen_idx: usize,
        path: &SheetPath,
        opts: &SchPlotOpts,
        color_mode: bool,
    ) -> Vec<String> {
        let screen = &self.schematic.screens[screen_idx];
        let actual = &screen.file.paper;

        // Background fill.
        if opts.use_background_color && color_mode {
            let end = Vector2I::new(
                actual.get_width_iu(iu_per_mils()),
                actual.get_height_iu(iu_per_mils()),
            );
            items::plot_background_rect(plotter, theme::SCHEMATIC_BACKGROUND, end);
        }

        // Drawing sheet (title block + frame).
        let mut warnings = Vec::new();

        if opts.plot_drawing_sheet {
            // `plotter->RenderSettings()->GetLayerColor( LAYER_SCHEMATIC_DRAWINGSHEET )`,
            // or BLACK in B&W mode (`sch_plotter.cpp:255-258`).
            let color = if color_mode { theme::DRAWINGSHEET } else { Color4D::BLACK };

            // `m_schematic->SetSheetNumberAndCount()` (`schematic.cpp`): the
            // sheet count is the size of the *whole* hierarchy's sheet list,
            // not of the trimmed plot selection, and the first page is the one
            // whose virtual page number is 1.
            let ctx = crate::drawing_sheet::DrawingSheetCtx {
                page_info: actual,
                title_block: &screen.file.title_block,
                sheet_number: &path.page_number(&self.schematic),
                sheet_count: self.total_sheet_count(),
                sheet_name: &path
                    .last()
                    .map(|n| self.schematic.sheet_shown_name(n))
                    .unwrap_or_default(),
                sheet_path: &path.path_human_readable(&self.schematic, false, false),
                file_name: &screen.abs_path.to_string_lossy(),
                color,
                is_first_page: path.virtual_page_number == 1,
                project: Some(kicad_wks::DsProject {
                    project_name: self.schematic.project_name.clone(),
                    ..Default::default()
                }),
                kicad_version: opts.kicad_version.clone(),
                drawing_sheet_file: &opts.drawing_sheet_file,
            };

            warnings = crate::drawing_sheet::plot_drawing_sheet(plotter, &ctx);
        }

        // Schematic items: background pass, then foreground, then junctions.
        self.plot_screen(plotter, screen_idx, path, color_mode, opts.plot_dnp_master);

        warnings
    }

    /// `SCHEMATIC::SetSheetNumberAndCount()`'s sheet count: the number of
    /// sheets in the full hierarchy (`SCH_SHEET_LIST( Root() ).size()`).
    fn total_sheet_count(&self) -> i32 {
        SheetList::build(&self.schematic).paths.len() as i32
    }

    /// `SCH_SCREEN::Plot` — ordered passes over the screen items.
    fn plot_screen(
        &self,
        plotter: &mut dyn Plotter,
        screen_idx: usize,
        path: &SheetPath,
        color_mode: bool,
        plot_dnp_master: bool,
    ) {
        let screen = &self.schematic.screens[screen_idx];
        // `SCH_SHEET_PATH::UpdateAllScreenReferences` equivalent: symbols
        // resolve unit/reference per the current sheet's KIID path.
        let kiid_path = path.kiid_path();
        let is_bus = |uuid: &kicad_core::kiid::Kiid| -> bool {
            self.bus_items.contains(&(kiid_path.clone(), *uuid))
        };
        // `SCHEMATIC_SETTINGS::GetJunctionSize()` with the default junction
        // size choice (3 → multiplier 6.0) and the default net-class wire
        // width (6 mils): 6 × 6.0 = 36 mils.  Matches
        // `mils_to_iu(DEFAULT_JUNCTION_DIAM)`.
        let junction_diam = kicad_core::base_units::SCH_IU_SCALE
            .mils_to_iu(kicad_sch::sch_junction::DEFAULT_JUNCTION_DIAM);

        // Background pass (fills first).
        for item in &screen.file.items {
            match item {
                SchItem::Shape(s) => {
                    items::plot_shape(plotter, true, s, color_mode, items::identity);
                }
                SchItem::Symbol(sym) => {
                    crate::symbol::plot_symbol_on_sheet(
                        plotter, true, sym, color_mode, plot_dnp_master, Some(&kiid_path),
                    );
                }
                SchItem::RuleArea(ra) => {
                    items::plot_rule_area(plotter, true, ra, color_mode);
                }
                SchItem::TextBox(tb) => {
                    items::plot_textbox(plotter, true, tb, color_mode);
                }
                // `SCH_SHEET::Plot` runs in *both* passes (`SCH_SCREEN::Plot`,
                // `sch_screen.cpp:983-987`): the background pass paints the
                // body fill (or, with a transparent sheet background, strokes
                // the border — see `items::plot_sheet_body`).  The pins and
                // fields return early on the background pass, as in the C++.
                SchItem::Sheet(sh) => {
                    items::plot_sheet_body(plotter, true, sh, color_mode);
                }
                _ => {}
            }
        }

        // Foreground pass for non-junction items.
        for item in &screen.file.items {
            match item {
                SchItem::Line(l) => items::plot_line(plotter, false, l, color_mode),
                SchItem::NoConnect(nc) => items::plot_no_connect(plotter, false, nc),
                SchItem::BusEntry(be) => items::plot_bus_entry(plotter, false, be, color_mode),
                SchItem::Shape(s) => items::plot_shape(plotter, false, s, color_mode, items::identity),
                SchItem::Symbol(sym) => crate::symbol::plot_symbol_on_sheet(
                    plotter, false, sym, color_mode, plot_dnp_master, Some(&kiid_path),
                ),
                SchItem::RuleArea(ra) => items::plot_rule_area(plotter, false, ra, color_mode),
                SchItem::HierLabel(h) => {
                    let bus = is_bus(&h.label.text.common.uuid);
                    items::plot_hier_label_shape(plotter, false, h, color_mode);
                    items::plot_label_text_kind(
                        plotter, &h.label, color_mode, items::LabelKind::Hier, bus,
                    );
                }
                SchItem::Label(l) => items::plot_label_text(
                    plotter, &l.label, color_mode, is_bus(&l.label.text.common.uuid),
                ),
                SchItem::GlobalLabel(g) => {
                    let bus = is_bus(&g.label.text.common.uuid);
                    items::plot_global_label_shape(plotter, false, g, color_mode);
                    items::plot_label_text_kind(
                        plotter, &g.label, color_mode, items::LabelKind::Global, bus,
                    );
                }
                SchItem::Text(t) => items::plot_text_item(plotter, t, color_mode),
                SchItem::TextBox(tb) => items::plot_textbox(plotter, false, tb, color_mode),
                // `SCH_SHEET::Plot` (`sch_sheet.cpp:1512`): body, then the
                // sheet pins (`:1583`), then the sheet fields (`:1587`).
                SchItem::Sheet(sh) => {
                    items::plot_sheet_body(plotter, false, sh, color_mode);

                    for pin in &sh.pins {
                        let bus = is_bus(&pin.label.text.common.uuid);
                        items::plot_sheet_pin_shape(plotter, false, pin, color_mode);
                        items::plot_label_text_kind(
                            plotter, &pin.label, color_mode, items::LabelKind::Hier, bus,
                        );
                    }

                    for field in &sh.fields {
                        // `SCH_FIELD::Plot`: layer colour with the field's own
                        // text-colour override (`sch_field.cpp:1347-1354`).
                        let color = if !color_mode
                            || crate::convert::is_unspecified(field.text.color)
                        {
                            theme::default_layer_color(field.default_layer())
                        } else {
                            crate::convert::color(field.text.color)
                        };

                        let shown = crate::text::sheet_field_shown_text(field);
                        crate::text::plot_sheet_field(
                            plotter,
                            false,
                            &field.text,
                            field.text.visible,
                            &shown,
                            color,
                        );
                    }
                }
                _ => {}
            }
        }

        // Junctions last so they sit on top of the wires.
        for item in &screen.file.items {
            if let SchItem::Junction(j) = item {
                items::plot_junction(plotter, false, j, color_mode, junction_diam);
            }
        }
    }

    /// PDF: single multi-page document.
    fn create_pdf(&mut self, opts: &SchPlotOpts) -> Result<Vec<PlotOutput>, SchPlotError> {
        use kicad_plot::PdfPlotter;

        let list = self.sheet_list(opts);
        if list.paths.is_empty() {
            return Err(SchPlotError::NoSheets);
        }

        let jobs: Vec<(usize, SheetPath)> = list
            .paths
            .iter()
            .filter_map(|p| self.screen_of(p).map(|s| (s, p.clone())))
            .collect();

        let color_mode = !opts.black_and_white;
        let mut warnings: Vec<String> = Vec::new();
        let mut plotter = PdfPlotter::new();
        plotter.state_mut().color_mode = color_mode;
        plotter.state_mut().render_settings.default_pen_width = rs::default_pen_width();
        plotter.state_mut().render_settings.min_pen_width = rs::min_pen_width();
        plotter.state_mut().render_settings.background_color = theme::SCHEMATIC_BACKGROUND;
        plotter.state_mut().creator = "Eeschema-PDF".to_owned();
        plotter.open_file("");

        let fname = jobs
            .first()
            .map(|(_, p)| self.sheet_filename(p))
            .unwrap_or_else(|| "Schematic".to_owned());

        for (i, (screen_idx, path)) in jobs.iter().enumerate() {
            let screen = &self.schematic.screens[*screen_idx];
            let actual = &screen.file.paper;
            let plot_page = self.plot_page(actual, opts.page_size_select);
            let scalex = plot_page.get_width_mils() / actual.get_width_mils();
            let scaley = plot_page.get_height_mils() / actual.get_height_mils();
            let scale = scalex.min(scaley);

            plotter.state_mut().page_info = plot_page.clone();
            plotter.set_viewport(Vector2I::new(0, 0), ius_per_decimil(), scale, false);

            let page_no = path.page_number(&self.schematic);
            if i == 0 {
                plotter.start_plot(&page_no);
            } else {
                plotter.close_page();
                plotter.start_page(&page_no, "", "", "");
            }

            let mut warns =
                self.plot_sheet_contents(&mut plotter, *screen_idx, path, opts, color_mode);
            warnings.append(&mut warns);
        }

        plotter.end_plot();

        dedup_warnings(&mut warnings);
        self.warnings.append(&mut warnings);

        let out_path = self.output_path(opts, &fname, "pdf");
        self.last_output_file_path = Some(out_path.clone());

        Ok(vec![PlotOutput { path: out_path, bytes: plotter.into_output() }])
    }
}


/// Build the `(sheet KIID path, item uuid)` set of bus-connected connectable
/// items by running the `kicad-sch-conn` connection graph
/// (`CONNECTION_GRAPH::Recalculate`), mirroring the `connection->IsBus()`
/// layer switch in `SCH_LABEL_BASE::Plot` (`eeschema/sch_label.cpp:1452`).
fn compute_bus_items(
    schematic: &Schematic,
) -> std::collections::HashSet<(kicad_core::kiid::KiidPath, kicad_core::kiid::Kiid)> {
    use kicad_sch_conn::connection_graph::ConnectionGraph;

    let graph = ConnectionGraph::calculate(schematic);
    let mut set = std::collections::HashSet::new();

    let paths: Vec<kicad_core::kiid::KiidPath> =
        graph.sheets().paths.iter().map(|p| p.kiid_path()).collect();

    for (id, data) in graph.arena_items() {
        for (sheet_key, kiid_path) in paths.iter().enumerate() {
            if graph.item_connection_is_bus(id, sheet_key) {
                set.insert((kiid_path.clone(), data.uuid));
            }
        }
    }

    set
}


/// Collapse the per-sheet repetition of an identical drawing-sheet warning
/// into a single line (a 40-page hierarchy would otherwise repeat it 40×).
fn dedup_warnings(warnings: &mut Vec<String>) {
    let mut seen = std::collections::HashSet::new();
    warnings.retain(|w| seen.insert(w.clone()));
}
