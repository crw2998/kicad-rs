//! `PCB_PLOT_PARAMS` (`pcbnew/pcb_plot_params.h`, `pcb_plot_params.cpp`) —
//! the `(setup (pcbplotparams ...))` data model.
//!
//! Constructor defaults mirror `PCB_PLOT_PARAMS::PCB_PLOT_PARAMS()` exactly.
//! `Format()` is the writer's job and is not ported here; the runtime color
//! settings (`m_colors` / `m_default_colors`) are UI state and not modeled.

use kicad_settings::color4d::{Color4d, UNSPECIFIED as COLOR4D_UNSPECIFIED};

use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;

/// `PLOT_FORMAT` (`include/plotters/plotter.h:63`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum PlotFormat {
    Undefined = -1,
    /// `FIRST_FORMAT == HPGL` (no longer supported, kept for file compat).
    Hpgl = 0,
    #[default]
    Gerber = 1,
    Post = 2,
    Dxf = 3,
    Pdf = 4,
    Svg = 5,
    /// `LAST_FORMAT == PNG`.
    Png = 6,
}

impl PlotFormat {
    pub const FIRST_FORMAT: i32 = PlotFormat::Hpgl as i32;
    pub const LAST_FORMAT: i32 = PlotFormat::Png as i32;

    pub fn from_i32(v: i32) -> Option<PlotFormat> {
        Some(match v {
            -1 => PlotFormat::Undefined,
            0 => PlotFormat::Hpgl,
            1 => PlotFormat::Gerber,
            2 => PlotFormat::Post,
            3 => PlotFormat::Dxf,
            4 => PlotFormat::Pdf,
            5 => PlotFormat::Svg,
            6 => PlotFormat::Png,
            _ => return None,
        })
    }
}

/// `DRILL_MARKS` (`pcbnew/plotprint_opts.h:28`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum DrillMarks {
    NoDrillShape = 0,
    #[default]
    SmallDrillShape = 1,
    FullDrillShape = 2,
}

impl DrillMarks {
    pub fn from_i32(v: i32) -> Option<DrillMarks> {
        Some(match v {
            0 => DrillMarks::NoDrillShape,
            1 => DrillMarks::SmallDrillShape,
            2 => DrillMarks::FullDrillShape,
            _ => return None,
        })
    }
}

/// `DXF_OUTLINE_MODE` (`include/plotters/plotter.h:80`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum DxfOutlineMode {
    Sketch = 0,
    #[default]
    Filled = 1,
}

/// `DXF_UNITS` (`include/plotters/plotter.h:51`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum DxfUnits {
    #[default]
    Inch = 0,
    Mm = 1,
}

/// `PLOT_TEXT_MODE` (`include/plotters/plotter.h:98`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum PlotTextMode {
    Stroke = 0,
    Native = 1,
    Phantom = 2,
    #[default]
    Default = 3,
}

/// `DEFAULT_PNG_DPI` / `MIN_PNG_DPI` / `MAX_PNG_DPI`
/// (`include/plotters/plotter_png.h`).
pub const DEFAULT_PNG_DPI: i32 = 300;
pub const MIN_PNG_DPI: i32 = 72;
pub const MAX_PNG_DPI: i32 = 2400;

/// `SVG_PRECISION_MIN` / `MAX` / `DEFAULT` (`pcb_plot_params.cpp:40`).
pub const SVG_PRECISION_MIN: u32 = 3;
pub const SVG_PRECISION_MAX: u32 = 6;
pub const SVG_PRECISION_DEFAULT: u32 = 4;

/// `gbrDefaultPrecision` (`pcb_plot_params.cpp:47`).
pub const GBR_DEFAULT_PRECISION: i32 = 6;

/// `PCB_PLOT_PARAMS` (`pcbnew/pcb_plot_params.h:47`).
#[derive(Debug, Clone, PartialEq)]
pub struct PcbPlotParams {
    /// `m_layerSelection`.
    pub layer_selection: Lset,
    /// `m_plotOnAllLayersSequence` (an `LSEQ` in stackup-for-plotting order).
    pub plot_on_all_layers_sequence: Vec<PcbLayerId>,
    /// `m_skipNPTH_Pads` (runtime "local" parameter; never serialized).
    pub skip_npth_pads: bool,
    /// `m_drillMarks`.
    pub drill_marks: DrillMarks,
    /// `m_textMode`.
    pub text_mode: PlotTextMode,
    /// `m_DXFPlotMode`.
    pub dxf_plot_mode: DxfOutlineMode,
    /// `m_DXFPolygonMode`.
    pub dxf_polygon_mode: bool,
    /// `m_DXFUnits`.
    pub dxf_units: DxfUnits,
    /// `m_DXFExportAsMultiLayeredFile`.
    pub dxf_export_as_multi_layered_file: bool,
    /// `m_autoScale`.
    pub auto_scale: bool,
    /// `m_scale`.
    pub scale: f64,
    /// `m_mirror`.
    pub mirror: bool,
    /// `m_blackAndWhite`.
    pub black_and_white: bool,
    /// `m_plotDrawingSheet` (`plotframeref`).
    pub plot_drawing_sheet: bool,
    /// `m_plotViaOnMaskLayer` — deprecated; only read from legacy files.
    pub legacy_plot_via_on_mask_layer: Option<bool>,
    /// `m_format`.
    pub format: PlotFormat,
    /// `m_useGerberProtelExtensions`.
    pub use_gerber_protel_extensions: bool,
    /// `m_useGerberX2format`.
    pub use_gerber_x2_format: bool,
    /// `m_includeGerberNetlistInfo`.
    pub include_gerber_netlist_info: bool,
    /// `m_createGerberJobFile`.
    pub create_gerber_job_file: bool,
    /// `m_gerberPrecision`.
    pub gerber_precision: i32,
    /// `m_dashedLineDashRatio`.
    pub dashed_line_dash_ratio: f64,
    /// `m_dashedLineGapRatio`.
    pub dashed_line_gap_ratio: f64,
    /// `m_gerberDisableApertMacros`.
    pub gerber_disable_apert_macros: bool,
    /// `m_svgPrecision`.
    pub svg_precision: u32,
    /// `m_svgFitPageToBoard`.
    pub svg_fit_page_to_board: bool,
    /// `m_pngDPI`.
    pub png_dpi: i32,
    /// `m_pngAntialias`.
    pub png_antialias: bool,
    /// `m_useAuxOrigin`.
    pub use_aux_origin: bool,
    /// `m_scaleSelection` (1:1 by default).
    pub scale_selection: i32,
    /// `m_outputDirectory`.
    pub output_directory: String,
    /// `m_negative` (`psnegative`).
    pub negative: bool,
    /// `m_A4Output` (`psa4output`).
    pub a4_output: bool,
    /// `m_plotReference`.
    pub plot_reference: bool,
    /// `m_plotValue`.
    pub plot_value: bool,
    /// `m_plotFPText`.
    pub plot_fp_text: bool,
    /// `m_sketchPadsOnFabLayers`.
    pub sketch_pads_on_fab_layers: bool,
    /// `m_plotPadNumbers`.
    pub plot_pad_numbers: bool,
    /// `m_sketchPadLineWidth`.
    pub sketch_pad_line_width: i32,
    /// `m_hideDNPFPsOnFabLayers`.
    pub hide_dnp_fps_on_fab_layers: bool,
    /// `m_sketchDNPFPsOnFabLayers`.
    pub sketch_dnp_fps_on_fab_layers: bool,
    /// `m_crossoutDNPFPsOnFabLayers`.
    pub crossout_dnp_fps_on_fab_layers: bool,
    /// `m_subtractMaskFromSilk`.
    pub subtract_mask_from_silk: bool,
    /// `m_fineScaleAdjustX` / `m_fineScaleAdjustY`.
    pub fine_scale_adjust_x: f64,
    pub fine_scale_adjust_y: f64,
    /// `m_widthAdjust`.
    pub width_adjust: f64,
    /// `m_PDFFrontFPPropertyPopups` / `m_PDFBackFPPropertyPopups`.
    pub pdf_front_fp_property_popups: bool,
    pub pdf_back_fp_property_popups: bool,
    /// `m_PDFMetadata`.
    pub pdf_metadata: bool,
    /// `m_PDFSingle`.
    pub pdf_single: bool,
    /// `m_PDFBackgroundColor`.
    pub pdf_background_color: Color4d,
}

impl Default for PcbPlotParams {
    /// `PCB_PLOT_PARAMS::PCB_PLOT_PARAMS()` (`pcb_plot_params.cpp:59`).
    fn default() -> Self {
        let layer_selection = Lset::from_layers(&[
            PcbLayerId::FSilkS,
            PcbLayerId::BSilkS,
            PcbLayerId::FMask,
            PcbLayerId::BMask,
            PcbLayerId::FPaste,
            PcbLayerId::BPaste,
            PcbLayerId::EdgeCuts,
        ]) | Lset::all_cu();

        PcbPlotParams {
            layer_selection,
            plot_on_all_layers_sequence: Vec::new(),
            skip_npth_pads: false,
            drill_marks: DrillMarks::SmallDrillShape,
            text_mode: PlotTextMode::Default,
            dxf_plot_mode: DxfOutlineMode::Filled,
            dxf_polygon_mode: true,
            dxf_units: DxfUnits::Inch,
            dxf_export_as_multi_layered_file: false,
            auto_scale: false,
            scale: 1.0,
            mirror: false,
            black_and_white: true,
            plot_drawing_sheet: false,
            legacy_plot_via_on_mask_layer: None,
            format: PlotFormat::Gerber,
            use_gerber_protel_extensions: false,
            use_gerber_x2_format: true,
            include_gerber_netlist_info: true,
            create_gerber_job_file: true,
            gerber_precision: GBR_DEFAULT_PRECISION,
            dashed_line_dash_ratio: 12.0, // From ISO 128-2
            dashed_line_gap_ratio: 3.0,   // From ISO 128-2
            gerber_disable_apert_macros: false,
            svg_precision: SVG_PRECISION_DEFAULT,
            svg_fit_page_to_board: false,
            png_dpi: DEFAULT_PNG_DPI,
            png_antialias: true,
            use_aux_origin: false,
            scale_selection: 1,
            output_directory: String::new(),
            negative: false,
            a4_output: false,
            plot_reference: true,
            plot_value: true,
            plot_fp_text: true,
            sketch_pads_on_fab_layers: false,
            plot_pad_numbers: false,
            sketch_pad_line_width: kicad_core::base_units::PCB_IU_SCALE.mm_to_iu(0.1),
            hide_dnp_fps_on_fab_layers: false,
            sketch_dnp_fps_on_fab_layers: true,
            crossout_dnp_fps_on_fab_layers: true,
            subtract_mask_from_silk: false,
            fine_scale_adjust_x: 1.0,
            fine_scale_adjust_y: 1.0,
            width_adjust: 0.0,
            pdf_front_fp_property_popups: true,
            pdf_back_fp_property_popups: true,
            pdf_metadata: true,
            pdf_single: false,
            pdf_background_color: COLOR4D_UNSPECIFIED,
        }
    }
}

impl PcbPlotParams {
    /// `PCB_PLOT_PARAMS::Format( OUTPUTFORMATTER* )`
    /// (`pcbnew/pcb_plot_params.cpp:145`).
    pub fn format(&self, f: &mut dyn kicad_sexpr::richio::OutputFormatter) {
        use kicad_eda::kicad_io_utils::format_bool;
        use kicad_sexpr::format_double_2_str;

        f.write_str("(pcbplotparams");

        f.write_str(&format!("(layerselection 0x{})", self.layer_selection.fmt_hex()));

        let mut common_layers = Lset::new();

        for layer in &self.plot_on_all_layers_sequence {
            common_layers.set(*layer);
        }

        f.write_str(&format!(
            "(plot_on_all_layers_selection 0x{})",
            common_layers.fmt_hex()
        ));

        format_bool(f, "disableapertmacros", self.gerber_disable_apert_macros);
        format_bool(f, "usegerberextensions", self.use_gerber_protel_extensions);
        format_bool(f, "usegerberattributes", self.use_gerber_x2_format);
        format_bool(f, "usegerberadvancedattributes", self.include_gerber_netlist_info);
        format_bool(f, "creategerberjobfile", self.create_gerber_job_file);

        // save this option only if it is not the default value, to avoid
        // incompatibility with older Pcbnew version
        if self.gerber_precision != GBR_DEFAULT_PRECISION {
            f.write_str(&format!("(gerberprecision {})", self.gerber_precision));
        }

        f.write_str(&format!(
            "(dashed_line_dash_ratio {})",
            format_double_2_str(self.dashed_line_dash_ratio)
        ));
        f.write_str(&format!(
            "(dashed_line_gap_ratio {})",
            format_double_2_str(self.dashed_line_gap_ratio)
        ));

        // SVG options
        f.write_str(&format!("(svgprecision {})", self.svg_precision));

        // PNG options
        f.write_str(&format!("(pngdpi {})", self.png_dpi));
        format_bool(f, "pngantialias", self.png_antialias);

        format_bool(f, "plotframeref", self.plot_drawing_sheet);
        f.write_str(&format!(
            "(mode {})",
            if self.dxf_plot_mode == DxfOutlineMode::Sketch { 2 } else { 1 }
        ));
        format_bool(f, "useauxorigin", self.use_aux_origin);

        // PDF options
        format_bool(f, "pdf_front_fp_property_popups", self.pdf_front_fp_property_popups);
        format_bool(f, "pdf_back_fp_property_popups", self.pdf_back_fp_property_popups);
        format_bool(f, "pdf_metadata", self.pdf_metadata);
        format_bool(f, "pdf_single_document", self.pdf_single);

        // DXF options
        format_bool(f, "dxfpolygonmode", self.dxf_polygon_mode);
        format_bool(f, "dxfimperialunits", self.dxf_units == DxfUnits::Inch);
        format_bool(f, "dxfusepcbnewfont", self.text_mode != PlotTextMode::Native);

        format_bool(f, "psnegative", self.negative);
        format_bool(f, "psa4output", self.a4_output);

        format_bool(f, "plot_black_and_white", self.black_and_white);

        format_bool(f, "sketchpadsonfab", self.sketch_pads_on_fab_layers);
        format_bool(f, "plotpadnumbers", self.plot_pad_numbers);
        format_bool(f, "hidednponfab", self.hide_dnp_fps_on_fab_layers);
        format_bool(f, "sketchdnponfab", self.sketch_dnp_fps_on_fab_layers);
        format_bool(f, "crossoutdnponfab", self.crossout_dnp_fps_on_fab_layers);
        format_bool(f, "subtractmaskfromsilk", self.subtract_mask_from_silk);
        f.write_str(&format!("(outputformat {})", self.format as i32));
        format_bool(f, "mirror", self.mirror);
        f.write_str(&format!("(drillshape {})", self.drill_marks as i32));
        f.write_str(&format!("(scaleselection {})", self.scale_selection));
        f.write_str(&format!(
            "(outputdirectory {})",
            f.quotes(&self.output_directory)
        ));
        f.write_str(")");
    }

    /// `SetGerberPrecision` (`pcb_plot_params.cpp:127`): only 5 or 6 are
    /// accepted; anything else snaps to 6.
    pub fn set_gerber_precision(&mut self, precision: i32) {
        self.gerber_precision = if precision == GBR_DEFAULT_PRECISION - 1 {
            GBR_DEFAULT_PRECISION - 1
        } else {
            GBR_DEFAULT_PRECISION
        };
    }

    /// `SetSvgPrecision` (`pcb_plot_params.cpp:139`).
    pub fn set_svg_precision(&mut self, precision: u32) {
        self.svg_precision = precision.clamp(SVG_PRECISION_MIN, SVG_PRECISION_MAX);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pcb_plot_params.cpp:59` ctor defaults.
    #[test]
    fn defaults_match_cpp() {
        let p = PcbPlotParams::default();
        assert!(!p.use_gerber_protel_extensions);
        assert!(!p.gerber_disable_apert_macros);
        assert!(p.use_gerber_x2_format);
        assert!(p.include_gerber_netlist_info);
        assert!(p.create_gerber_job_file);
        assert_eq!(p.gerber_precision, 6);
        assert_eq!(p.dashed_line_dash_ratio, 12.0);
        assert_eq!(p.dashed_line_gap_ratio, 3.0);
        assert_eq!(p.svg_precision, 4);
        assert_eq!(p.png_dpi, 300);
        assert!(p.png_antialias);
        assert!(!p.plot_drawing_sheet);
        assert_eq!(p.dxf_plot_mode, DxfOutlineMode::Filled);
        assert!(p.dxf_polygon_mode);
        assert_eq!(p.dxf_units, DxfUnits::Inch);
        assert!(!p.use_aux_origin && !p.negative && !p.a4_output);
        assert!(p.plot_reference && p.plot_value && p.plot_fp_text);
        assert!(!p.sketch_pads_on_fab_layers && !p.plot_pad_numbers);
        assert!(!p.hide_dnp_fps_on_fab_layers);
        assert!(p.sketch_dnp_fps_on_fab_layers && p.crossout_dnp_fps_on_fab_layers);
        assert!(!p.subtract_mask_from_silk);
        assert_eq!(p.format, PlotFormat::Gerber);
        assert!(!p.mirror);
        assert_eq!(p.drill_marks, DrillMarks::SmallDrillShape);
        assert!(!p.auto_scale);
        assert_eq!(p.scale, 1.0);
        assert_eq!(p.scale_selection, 1);
        assert_eq!(p.fine_scale_adjust_x, 1.0);
        assert_eq!(p.fine_scale_adjust_y, 1.0);
        assert_eq!(p.width_adjust, 0.0);
        assert_eq!(p.text_mode, PlotTextMode::Default);
        assert!(p.output_directory.is_empty());
        assert!(p.pdf_front_fp_property_popups && p.pdf_back_fp_property_popups);
        assert!(p.pdf_metadata && !p.pdf_single);
        assert!(!p.skip_npth_pads);
        assert_eq!(p.sketch_pad_line_width, 100_000); // 0.1 mm
        assert!(p.black_and_white);
        assert!(!p.dxf_export_as_multi_layered_file);
        assert_eq!(p.legacy_plot_via_on_mask_layer, None);

        // layer selection: silk + mask + paste + edge cuts + all copper
        assert!(p.layer_selection.test(PcbLayerId::FSilkS));
        assert!(p.layer_selection.test(PcbLayerId::EdgeCuts));
        assert!(p.layer_selection.test(PcbLayerId::In30Cu));
        assert!(!p.layer_selection.test(PcbLayerId::FFab));
        assert_eq!(p.layer_selection.count(), 7 + 32);
    }

    #[test]
    fn precision_setters() {
        let mut p = PcbPlotParams::default();
        p.set_gerber_precision(5);
        assert_eq!(p.gerber_precision, 5);
        p.set_gerber_precision(4);
        assert_eq!(p.gerber_precision, 6);
        p.set_svg_precision(9);
        assert_eq!(p.svg_precision, 6);
        p.set_svg_precision(1);
        assert_eq!(p.svg_precision, 3);
    }
}
