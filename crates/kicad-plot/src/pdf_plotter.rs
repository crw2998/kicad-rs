//! `PDF_PLOTTER` — port of `common/plotters/PDF_plotter.cpp`.
//!
//! The PDF objects (xref table, page tree, content streams compressed with
//! zlib, annotations, outline) are hand-written like the C++.  Native text
//! (embedded stroke/outline fonts), images and the JavaScript hyperlink
//! menus are not ported: text falls back to stroked text via the base
//! plotter (`PLOT_TEXT_MODE::STROKE` behaviour), images are skipped, and
//! `hyperlink_menu` is a no-op.  See COVERAGE.md.

use std::fmt::Write as _;
use std::io::Write as _;

use kicad_core::kiround;
use kicad_math::{
    Box2I, EdaAngle, ShapeLineChain, ShapePolySet, ShapeRect, Vector2D, Vector2I, Vector2L,
};

use crate::format::{fmt_g, pdf_date_now};
use crate::plotter::{Plotter, PlotterState};
use crate::pslike;
use crate::types::{
    Color4D, FillType, LineStyle, PlotData, PlotFormat, DO_NOT_SET_LINE_WIDTH,
    USE_DEFAULT_LINE_WIDTH,
};

/// `PDF_PLOTTER::encodeStringForPlotter` (`PDF_plotter.cpp:67`).
pub fn encode_string_for_plotter(text: &str) -> String {
    // ASCII7-only strings are emitted between ( and ); others are encoded
    // using 16 bit hex (UTF-16BE with BOM) between < and >.
    let is_ascii7 = text.chars().all(|c| (c as u32) < 0x7F);

    if is_ascii7 {
        let mut result = String::with_capacity(text.len() + 2);
        result.push('(');

        for code in text.chars() {
            match code {
                '(' | ')' | '\\' => {
                    result.push('\\');
                    result.push(code);
                }
                _ => result.push(code),
            }
        }

        result.push(')');
        result
    } else {
        let mut result = String::from("<FEFF");

        for code in text.encode_utf16() {
            let _ = write!(result, "{:04X}", code);
        }

        result.push('>');
        result
    }
}

/// `PDF_PLOTTER::encodeDoubleForPlotter` (`PDF_plotter.cpp:129`): PDF syntax
/// does not allow exponent notation.
pub fn encode_double(value: f64) -> String {
    let mut buf = fmt_g(value);

    if buf.contains('e') || buf.contains('E') {
        buf = format!("{:.10}", value);
    }

    if buf.contains('.') {
        // Trim trailing zeros from fixed output while keeping at least one digit.
        while buf.len() > 1 && buf.ends_with('0') {
            buf.pop();
        }

        if buf.ends_with('.') {
            buf.pop();
        }
    }

    // Avoid emitting "-0" for tiny negative values that round to zero.
    if buf == "-0" {
        buf = "0".to_owned();
    }

    buf
}

/// `OUTLINE_NODE` (`plotters_pslike.h:464`).
struct OutlineNode {
    /// Handle to action (-1 = none).
    action_handle: i32,
    title: String,
    /// Allocated handle for this outline entry.
    entry_handle: i32,
    children: Vec<OutlineNode>,
}

impl OutlineNode {
    fn new() -> Self {
        OutlineNode { action_handle: -1, title: String::new(), entry_handle: -1, children: Vec::new() }
    }
}

/// `PDF_PLOTTER` (`plotters_pslike.h:250`).
pub struct PdfPlotter {
    st: PlotterState,
    /// The document output (the C++ `m_outputFile`).
    out: Vec<u8>,
    /// Current page content stream (the C++ `m_workFile`); `Some` while a
    /// page is open.
    work: Option<String>,

    pub plot_scale_adj_x: f64,
    pub plot_scale_adj_y: f64,

    page_tree_handle: i32,
    font_res_dict_handle: i32,
    img_res_dict_handle: i32,
    js_names_handle: i32,
    page_handles: Vec<i32>,
    page_stream_handle: i32,
    stream_length_handle: i32,

    page_name: String,
    parent_page_name: String,

    /// The PDF xref offset table.
    xref_table: Vec<u64>,

    /// User-space page numbers for resolving internal hyperlinks.
    page_numbers: Vec<String>,

    /// Hyperlinks in the current page.
    hyperlinks_in_page: Vec<(Box2I, String)>,
    /// Deferred hyperlink annotation objects.
    hyperlink_handles: Vec<(i32, (Vector2D, Vector2D, String))>,

    /// Bookmarks in current page: (group name, [(box, name)]).
    bookmarks_in_page: Vec<(String, Vec<(Box2I, String)>)>,

    outline_root: OutlineNode,
    total_outline_nodes: i32,
}

impl Default for PdfPlotter {
    fn default() -> Self {
        Self::new()
    }
}

impl PdfPlotter {
    pub fn new() -> Self {
        PdfPlotter {
            st: PlotterState::default(),
            out: Vec::new(),
            work: None,
            plot_scale_adj_x: 1.0,
            plot_scale_adj_y: 1.0,
            page_tree_handle: 0,
            font_res_dict_handle: 0,
            img_res_dict_handle: 0,
            js_names_handle: 0,
            page_handles: Vec::new(),
            page_stream_handle: -1,
            stream_length_handle: 0,
            page_name: String::new(),
            parent_page_name: String::new(),
            xref_table: Vec::new(),
            page_numbers: Vec::new(),
            hyperlinks_in_page: Vec::new(),
            hyperlink_handles: Vec::new(),
            bookmarks_in_page: Vec::new(),
            outline_root: OutlineNode::new(),
            total_outline_nodes: 0,
        }
    }

    pub fn get_default_file_extension() -> &'static str {
        "pdf"
    }

    pub fn set_scale_adjust(&mut self, scale_x: f64, scale_y: f64) {
        self.plot_scale_adj_x = scale_x;
        self.plot_scale_adj_y = scale_y;
    }

    pub fn output(&self) -> &[u8] {
        &self.out
    }

    pub fn into_output(self) -> Vec<u8> {
        self.out
    }

    fn workbuf(&mut self) -> &mut String {
        // The C++ asserts m_workFile; creating an empty buffer on misuse
        // keeps this panic-free.
        self.work.get_or_insert_with(String::new)
    }

    /// `PDF_PLOTTER::allocPdfObject` (`PDF_plotter.cpp:700`).
    fn alloc_pdf_object(&mut self) -> i32 {
        self.xref_table.push(0);
        (self.xref_table.len() - 1) as i32
    }

    /// `PDF_PLOTTER::startPdfObject` (`PDF_plotter.cpp:707`).
    fn start_pdf_object(&mut self, a_handle: i32) -> i32 {
        let handle = if a_handle < 0 { self.alloc_pdf_object() } else { a_handle };

        self.xref_table[handle as usize] = self.out.len() as u64;
        let _ = writeln!(self.out, "{} 0 obj", handle);
        handle
    }

    /// `PDF_PLOTTER::closePdfObject` (`PDF_plotter.cpp:721`).
    fn close_pdf_object(&mut self) {
        let _ = writeln!(self.out, "endobj");
    }

    /// `PDF_PLOTTER::startPdfStream` (`PDF_plotter.cpp:729`).
    fn start_pdf_stream(&mut self) -> i32 {
        let handle = self.start_pdf_object(-1);

        // This is guaranteed to be handle+1 but needs to be allocated since
        // more objects could be allocated during stream preparation.
        self.stream_length_handle = self.alloc_pdf_object();

        let _ = write!(
            self.out,
            "<< /Length {} 0 R /Filter /FlateDecode >>\nstream\n",
            self.stream_length_handle
        );

        // Open the in-memory buffer to accumulate the stream.
        self.work = Some(String::new());
        handle
    }

    /// `PDF_PLOTTER::closePdfStream` (`PDF_plotter.cpp:760`).
    fn close_pdf_stream(&mut self) {
        let Some(stream) = self.work.take() else { return };

        // DEFLATE the stream: the PDF spec says DEFLATE but really wants a
        // ZLIB stream (zlib header), which flate2's ZlibEncoder produces.
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        let _ = encoder.write_all(stream.as_bytes());
        let compressed = encoder.finish().unwrap_or_default();

        let out_count = compressed.len();
        self.out.extend_from_slice(&compressed);

        let _ = write!(self.out, "\nendstream\n");
        self.close_pdf_object();

        // Writing the deferred length as an indirect object
        self.start_pdf_object(self.stream_length_handle);
        let _ = writeln!(self.out, "{}", out_count);
        self.close_pdf_object();
    }

    /// `PDF_PLOTTER::StartPage` (`PDF_plotter.cpp:827`).
    pub fn start_page(
        &mut self,
        page_number: &str,
        page_name: &str,
        parent_page_number: &str,
        parent_page_name: &str,
    ) {
        self.page_numbers.push(page_number.to_owned());
        self.page_name = if page_name.is_empty() {
            format!("Page {}", page_number)
        } else {
            format!("{} (Page {})", page_name, page_number)
        };
        self.parent_page_name = if parent_page_name.is_empty() {
            format!("Page {}", parent_page_number)
        } else {
            format!("{} (Page {})", parent_page_name, parent_page_number)
        };

        // Compute the paper size in IUs
        let size_mils = self.st.page_info.get_size_mils();
        self.st.paper_size = Vector2I::new(
            (size_mils.x * 10.0 / self.st.iu_per_device_unit) as i32,
            (size_mils.y * 10.0 / self.st.iu_per_device_unit) as i32,
        );

        // Set m_currentPenWidth to an unused value to ensure the pen width
        // will be set on the first plotted item.
        self.st.current_pen_width = 0;

        // Open the content stream; the page object will go later
        self.page_stream_handle = self.start_pdf_stream();

        // Default graphic settings (coordinate system, default color and
        // line style)
        let default_pen_width = self.st.render_settings.default_pen_width;
        let pen_w = self.st.user_to_device_size(default_pen_width as f64);
        let cm_x = encode_double(0.0072 * self.plot_scale_adj_x);
        let cm_y = encode_double(0.0072 * self.plot_scale_adj_y);
        let work = self.workbuf();
        let _ = writeln!(
            work,
            "{} 0 0 {} 0 0 cm 1 J 1 j 0 0 0 rg 0 0 0 RG {} w",
            cm_x,
            cm_y,
            encode_double(pen_w)
        );
    }

    /// `iuToPdfUserSpace` (`PDF_plotter.cpp:961`).
    fn iu_to_pdf_user_space(&self, coord: Vector2I) -> Vector2D {
        const PTS_PER_MIL: f64 = 0.072;
        let ps_paper_size = self.st.page_info.get_size_mils() * PTS_PER_MIL;

        let pos = Vector2D::new(
            coord.x as f64 * PTS_PER_MIL / (self.st.ius_per_decimil * 10.0),
            coord.y as f64 * PTS_PER_MIL / (self.st.ius_per_decimil * 10.0),
        );

        // PDF y=0 is at bottom of page, invert coordinate
        let mut retval = Vector2D::new(pos.x, ps_paper_size.y - pos.y);

        if self.st.plot_mirror {
            if self.st.mirror_is_horizontal {
                retval.x = ps_paper_size.x - pos.x;
            } else {
                retval.y = pos.y;
            }
        }

        retval
    }

    /// `PDF_PLOTTER::ClosePage` (`PDF_plotter.cpp:944`).
    pub fn close_page(&mut self) {
        if self.page_stream_handle != -1 {
            // Close the page stream (and compress it)
            self.close_pdf_stream();
        }

        const PTS_PER_MIL: f64 = 0.072;
        let ps_paper_size = self.st.page_info.get_size_mils() * PTS_PER_MIL;

        // Handle annotations (at the moment only "link" type objects)
        let mut annot_handles: Vec<i32> = Vec::new();

        for (link_box, url) in self.hyperlinks_in_page.clone() {
            let bottom_left = self.iu_to_pdf_user_space(link_box.get_origin());
            let top_right = self.iu_to_pdf_user_space(
                link_box.get_origin()
                    + Vector2I::new(link_box.get_size().x as i32, link_box.get_size().y as i32),
            );

            let handle = self.alloc_pdf_object();
            annot_handles.push(handle);
            self.hyperlink_handles.push((handle, (bottom_left, top_right, url)));
        }

        let mut annot_array_handle = -1;

        // If we have added any annotation links, create an array of them
        if !annot_handles.is_empty() {
            annot_array_handle = self.start_pdf_object(-1);
            let mut is_first = true;

            let _ = write!(self.out, "[");

            for handle in &annot_handles {
                if is_first {
                    is_first = false;
                } else {
                    let _ = write!(self.out, " ");
                }

                let _ = write!(self.out, "{} 0 R", handle);
            }

            let _ = writeln!(self.out, "]");
            self.close_pdf_object();
        }

        // Emit the page object and put it in the page list for later
        let page_handle = self.start_pdf_object(-1);
        self.page_handles.push(page_handle);

        let _ = write!(
            self.out,
            "<<\n/Type /Page\n/Parent {} 0 R\n/Resources <<\n    \
/ProcSet [/PDF /Text /ImageC /ImageB]\n    /Font {} 0 R\n    /XObject {} 0 R >>\n/MediaBox [0 0 {} {}]\n",
            self.page_tree_handle,
            self.font_res_dict_handle,
            self.img_res_dict_handle,
            encode_double(ps_paper_size.x),
            encode_double(ps_paper_size.y)
        );

        if self.page_stream_handle != -1 {
            let _ = writeln!(self.out, "/Contents {} 0 R", self.page_stream_handle);
        }

        if !annot_handles.is_empty() {
            let _ = write!(self.out, "/Annots {} 0 R", annot_array_handle);
        }

        let _ = writeln!(self.out, ">>");

        self.close_pdf_object();

        // Mark the page stream as idle
        self.page_stream_handle = -1;

        let action_handle = self.emit_goto_action_fit(page_handle);

        // Find the parent node (iteratively in the C++; recursion is fine
        // for our shallow trees).
        fn find_parent<'a>(node: &'a mut OutlineNode, title: &str) -> Option<&'a mut OutlineNode> {
            if node.title == title {
                return Some(node);
            }

            for child in node.children.iter_mut() {
                if let Some(found) = find_parent(child, title) {
                    return Some(found);
                }
            }

            None
        }

        let page_name = self.page_name.clone();
        let parent_page_name = self.parent_page_name.clone();

        // addOutlineNode allocates a pdf object handle.
        let entry_handle = self.alloc_pdf_object();
        self.total_outline_nodes += 1;

        {
            let parent_node = if !parent_page_name.is_empty() {
                find_parent(&mut self.outline_root, &parent_page_name)
            } else {
                None
            };

            let parent = match parent_node {
                Some(p) => p,
                None => &mut self.outline_root,
            };

            parent.children.push(OutlineNode {
                action_handle,
                title: page_name,
                entry_handle,
                children: Vec::new(),
            });
        }

        // Reorganize the symbol bookmarks under the page outline node.
        let bookmarks = std::mem::take(&mut self.bookmarks_in_page);

        for (group_name, group_vector) in bookmarks {
            let group_entry = self.alloc_pdf_object();
            self.total_outline_nodes += 1;

            let mut group_node = OutlineNode {
                action_handle,
                title: group_name,
                entry_handle: group_entry,
                children: Vec::new(),
            };

            for (bbox, reference) in group_vector {
                let bottom_left = self.iu_to_pdf_user_space(bbox.get_origin());
                let top_right = self.iu_to_pdf_user_space(
                    bbox.get_origin()
                        + Vector2I::new(bbox.get_size().x as i32, bbox.get_size().y as i32),
                );

                let goto_handle = self.emit_goto_action_fitr(
                    page_handle,
                    Vector2I::new(bottom_left.x as i32, bottom_left.y as i32),
                    Vector2I::new(top_right.x as i32, top_right.y as i32),
                );

                let entry = self.alloc_pdf_object();
                self.total_outline_nodes += 1;
                group_node.children.push(OutlineNode {
                    action_handle: goto_handle,
                    title: reference,
                    entry_handle: entry,
                    children: Vec::new(),
                });
            }

            group_node.children.sort_by(|a, b| a.title.cmp(&b.title));

            // attach the group node under the page node we just created
            if let Some(page_node) = last_added_page_node(&mut self.outline_root, entry_handle) {
                page_node.children.push(group_node);
            }
        }

        // Clean up
        self.hyperlinks_in_page.clear();
    }

    /// `PDF_PLOTTER::emitGoToAction` (FitR variant, `PDF_plotter.cpp:1227`).
    fn emit_goto_action_fitr(
        &mut self,
        page_handle: i32,
        bottom_left: Vector2I,
        top_right: Vector2I,
    ) -> i32 {
        let action_handle = self.alloc_pdf_object();
        self.start_pdf_object(action_handle);

        let _ = write!(
            self.out,
            "<</S /GoTo /D [{} 0 R /FitR {} {} {} {}]\n>>\n",
            page_handle, bottom_left.x, bottom_left.y, top_right.x, top_right.y
        );

        self.close_pdf_object();

        action_handle
    }

    /// `PDF_PLOTTER::emitGoToAction` (Fit variant, `PDF_plotter.cpp:1247`).
    fn emit_goto_action_fit(&mut self, page_handle: i32) -> i32 {
        let action_handle = self.alloc_pdf_object();
        self.start_pdf_object(action_handle);

        let _ = write!(self.out, "<</S /GoTo /D [{} 0 R /Fit]\n>>\n", page_handle);

        self.close_pdf_object();

        action_handle
    }

    /// `PDF_PLOTTER::emitOutlineNode` (`PDF_plotter.cpp:1263`).
    fn emit_outline_node(&mut self, node_index: Vec<usize>, parent_handle: i32, next_node: i32, prev_node: i32) {
        let (node_handle, action_handle, title, child_entries): (i32, i32, String, Vec<i32>) = {
            let node = outline_node_at(&self.outline_root, &node_index);
            (
                node.entry_handle,
                node.action_handle,
                node.title.clone(),
                node.children.iter().map(|c| c.entry_handle).collect(),
            )
        };

        let child_count = child_entries.len();
        let mut prev_handle = -1;

        for (i, _child) in child_entries.iter().enumerate() {
            let next_handle = if i + 1 >= child_count { -1 } else { child_entries[i + 1] };

            let mut child_index = node_index.clone();
            child_index.push(i);
            self.emit_outline_node(child_index, node_handle, next_handle, prev_handle);

            prev_handle = child_entries[i];
        }

        // -1 for parentHandle is the outline root itself, handled elsewhere.
        if parent_handle != -1 {
            self.start_pdf_object(node_handle);

            let _ = write!(
                self.out,
                "<<\n/Title {}\n/Parent {} 0 R\n",
                encode_string_for_plotter(&title),
                parent_handle
            );

            if next_node > 0 {
                let _ = writeln!(self.out, "/Next {} 0 R", next_node);
            }

            if prev_node > 0 {
                let _ = writeln!(self.out, "/Prev {} 0 R", prev_node);
            }

            if child_count > 0 {
                let count = -(child_count as i32);
                let _ = writeln!(self.out, "/Count {}", count);
                let _ = writeln!(self.out, "/First {} 0 R", child_entries[0]);
                let _ = writeln!(self.out, "/Last {} 0 R", child_entries[child_count - 1]);
            }

            if action_handle != -1 {
                let _ = writeln!(self.out, "/A {} 0 R", action_handle);
            }

            let _ = writeln!(self.out, ">>");
            self.close_pdf_object();
        }
    }

    /// `PDF_PLOTTER::emitOutline` (`PDF_plotter.cpp:1326`).
    fn emit_outline(&mut self) -> i32 {
        if !self.outline_root.children.is_empty() {
            // declare the outline object
            self.outline_root.entry_handle = self.alloc_pdf_object();

            self.emit_outline_node(Vec::new(), -1, -1, -1);

            let entry_handle = self.outline_root.entry_handle;
            let first = self.outline_root.children[0].entry_handle;
            let last = self.outline_root.children[self.outline_root.children.len() - 1].entry_handle;
            let total = self.total_outline_nodes;

            self.start_pdf_object(entry_handle);

            let _ = write!(
                self.out,
                "<< /Type /Outlines\n   /Count {}\n   /First {} 0 R\n   /Last {} 0 R\n>>\n",
                total, first, last
            );

            self.close_pdf_object();

            return entry_handle;
        }

        -1
    }

    /// `PDF_PLOTTER::endPlotEmitResources` (`PDF_plotter.cpp:1530`), without
    /// fonts/images (the dictionaries are emitted empty).
    fn end_plot_emit_resources(&mut self) {
        self.start_pdf_object(self.font_res_dict_handle);
        let _ = writeln!(self.out, "<<");
        let _ = writeln!(self.out, ">>");
        self.close_pdf_object();

        // Named image dictionary (was allocated, now we emit it)
        self.start_pdf_object(self.img_res_dict_handle);
        let _ = write!(self.out, "<<\n\n");
        let _ = writeln!(self.out, ">>");
        self.close_pdf_object();

        // Hyperlink annotations
        for (link_handle, (bottom_left, top_right, url)) in self.hyperlink_handles.clone() {
            self.start_pdf_object(link_handle);

            let _ = write!(
                self.out,
                "<<\n/Type /Annot\n/Subtype /Link\n/Rect [{} {} {} {}]\n/Border [16 16 0]\n",
                encode_double(bottom_left.x.min(top_right.x)),
                encode_double(bottom_left.y.min(top_right.y)),
                encode_double(bottom_left.x.max(top_right.x)),
                encode_double(bottom_left.y.max(top_right.y))
            );

            // `EDA_TEXT::IsGotoPageHref`: "#page" → internal destination.
            let mut page_found = false;

            if let Some(page_number) = url.strip_prefix('#') {
                for (ii, num) in self.page_numbers.iter().enumerate() {
                    if num == page_number {
                        let page = self.page_handles[ii];
                        let _ = write!(self.out, "/Dest [{} 0 R /FitB]\n>>\n", page);
                        page_found = true;
                        break;
                    }
                }

                if !page_found {
                    // destination page is not being plotted
                    let _ = write!(self.out, "/A << /Type /Action /S /NOP >>\n>>\n");
                }
            } else {
                let _ = write!(
                    self.out,
                    "/A << /Type /Action /S /URI /URI {} >>\n>>\n",
                    encode_string_for_plotter(&url)
                );
            }

            self.close_pdf_object();
        }

        // JavaScript /Names dictionary (the ShM popup helper).
        {
            self.start_pdf_object(self.js_names_handle);

            const JS: &str = r#"
function ShM(aEntries) {
    var aParams = [];
    for (var i = 0; i < aEntries.length; ++i) {
        aParams.push({
            cName: aEntries[i][0],
            cReturn: aEntries[i].length > 1 ? aEntries[i][1] : ''
        })
    }

    var cChoice = app.popUpMenuEx.apply(app, aParams);
    if (cChoice == null || cChoice == '') return;

    if (cChoice.substring(0, 1) == '#') {
        this.pageNum = parseInt(cChoice.slice(1));
        return;
    }

    // Fallback: some viewers return cName instead of cReturn
    var url = cChoice;
    if (url.substring(0, 4) != 'http' && url.substring(0, 4) != 'file') {
        var idx = url.indexOf('http');
        if (idx < 0) idx = url.indexOf('file:');
        if (idx >= 0) url = url.substring(idx);
        else return;
    }

    if (url.substring(0, 8) == 'file:///') app.openDoc(url.substring(7));
    else if (url.substring(0, 7) == 'file://') app.openDoc('//' + url.substring(7));
    else app.launchURL(url);
}
"#;

            let _ = write!(
                self.out,
                "<< /JavaScript\n << /Names\n    [ (JSInit) << /Type /Action /S /JavaScript /JS {} >> ]\n >>\n>>\n",
                encode_string_for_plotter(JS)
            );

            self.close_pdf_object();
        }
    }
}

fn outline_node_at<'a>(root: &'a OutlineNode, index: &[usize]) -> &'a OutlineNode {
    let mut node = root;

    for &i in index {
        node = &node.children[i];
    }

    node
}

/// Find the outline node with the given entry handle (used to attach
/// bookmark groups to the page node).
fn last_added_page_node(node: &mut OutlineNode, entry_handle: i32) -> Option<&mut OutlineNode> {
    if node.entry_handle == entry_handle {
        return Some(node);
    }

    for child in node.children.iter_mut() {
        if let Some(found) = last_added_page_node(child, entry_handle) {
            return Some(found);
        }
    }

    None
}

impl Plotter for PdfPlotter {
    fn state(&self) -> &PlotterState {
        &self.st
    }

    fn state_mut(&mut self) -> &mut PlotterState {
        &mut self.st
    }

    fn as_plotter_mut(&mut self) -> &mut dyn Plotter {
        self
    }

    fn plotter_type(&self) -> PlotFormat {
        PlotFormat::Pdf
    }

    /// `PDF_PLOTTER::SetViewport` (`PDF_plotter.cpp:201`).
    fn set_viewport(&mut self, offset: Vector2I, ius_per_decimil: f64, scale: f64, mirror: bool) {
        self.st.plot_mirror = mirror;
        self.st.plot_offset = offset;
        self.st.plot_scale = scale;
        self.st.ius_per_decimil = ius_per_decimil;

        // The CTM is set to 1 user unit per decimil
        self.st.iu_per_device_unit = 1.0 / ius_per_decimil;
    }

    /// `PDF_PLOTTER::SetCurrentLineWidth` (`PDF_plotter.cpp:216`).
    fn set_current_line_width(&mut self, a_width: i32, _data: Option<&PlotData>) {
        let width = if a_width == DO_NOT_SET_LINE_WIDTH {
            return;
        } else if a_width == USE_DEFAULT_LINE_WIDTH {
            self.st.render_settings.default_pen_width
        } else {
            a_width
        };

        let width = if width == 0 { 1 } else { width };

        if width != self.st.current_pen_width {
            let w = encode_double(self.st.user_to_device_size(width as f64));
            let work = self.workbuf();
            let _ = writeln!(work, "{} w", w);
        }

        self.st.current_pen_width = width;
    }

    fn set_color(&mut self, color: Color4D) {
        let (r, g, b, a) =
            pslike::pslike_color_args(color, self.st.color_mode, self.st.negative_mode);

        // `PDF_PLOTTER::emitSetRGBColor` (`PDF_plotter.cpp:237`): blend
        // alpha against white paper.
        let (r, g, b) = if a < 1.0 {
            ((r * a) + (1.0 - a), (g * a) + (1.0 - a), (b * a) + (1.0 - a))
        } else {
            (r, g, b)
        };

        let rs = encode_double(r);
        let gs = encode_double(g);
        let bs = encode_double(b);
        let work = self.workbuf();
        let _ = writeln!(work, "{} {} {} rg {} {} {} RG", rs, gs, bs, rs, gs, bs);
    }

    /// `PDF_PLOTTER::SetDash` (`PDF_plotter.cpp:256`).
    fn set_dash(&mut self, line_width: i32, line_style: LineStyle) {
        let dash = self.get_dash_mark_len_iu(line_width) as i32;
        let gap = self.get_dash_gap_len_iu(line_width) as i32;
        let dot = self.get_dot_mark_len_iu(line_width) as i32;
        let work = self.workbuf();

        match line_style {
            LineStyle::Dash => {
                let _ = writeln!(work, "[{} {}] 0 d", dash, gap);
            }
            LineStyle::Dot => {
                let _ = writeln!(work, "[{} {}] 0 d", dot, gap);
            }
            LineStyle::DashDot => {
                let _ = writeln!(work, "[{} {} {} {}] 0 d", dash, gap, dot, gap);
            }
            LineStyle::DashDotDot => {
                let _ = writeln!(work, "[{} {} {} {} {} {}] 0 d", dash, gap, dot, gap, dot, gap);
            }
            _ => {
                let _ = writeln!(work, "[] 0 d\n");
            }
        }
    }

    /// `PDF_PLOTTER::Rect` (`PDF_plotter.cpp:298`).
    fn rect(&mut self, p1: Vector2I, p2: Vector2I, fill: FillType, width: i32, corner_radius: i32) {
        if fill == FillType::NoFill && width == 0 {
            return;
        }

        self.set_current_line_width(width, None);

        if corner_radius > 0 {
            let mut box2 = Box2I::new(
                p1,
                Vector2L::new((p2.x - p1.x) as i64, (p2.y - p1.y) as i64),
            );
            box2.normalize();
            let mut rect = ShapeRect::from_box(&box2);
            rect.set_radius(corner_radius);
            let outline = rect.outline();
            self.plot_poly_chain(&outline, fill, width, None);
            return;
        }

        let size = p2 - p1;

        if size.x == 0 && size.y == 0 {
            // Can't draw zero-sized rectangles
            self.move_to(Vector2I::new(p1.x, p1.y));
            self.finish_to(Vector2I::new(p1.x, p1.y));

            return;
        }

        if size.x.abs().min(size.y.abs()) < width {
            // Too thick stroked rectangles are buggy, draw as polygon
            let corner_list = [
                Vector2I::new(p1.x, p1.y),
                Vector2I::new(p2.x, p1.y),
                Vector2I::new(p2.x, p2.y),
                Vector2I::new(p1.x, p2.y),
                Vector2I::new(p1.x, p1.y),
            ];

            self.plot_poly(&corner_list, fill, width, None);

            return;
        }

        let p1_dev = self.st.user_to_device_coordinates(p1);
        let p2_dev = self.st.user_to_device_coordinates(p2);

        let paint_op = if fill == FillType::NoFill {
            'S'
        } else if width > 0 {
            'B'
        } else {
            'f'
        };

        let x = encode_double(p1_dev.x);
        let y = encode_double(p1_dev.y);
        let w = encode_double(p2_dev.x - p1_dev.x);
        let h = encode_double(p2_dev.y - p1_dev.y);
        let work = self.workbuf();
        let _ = writeln!(work, "{} {} {} {} re {}", x, y, w, h, paint_op);
    }

    /// `PDF_PLOTTER::Circle` (`PDF_plotter.cpp:363`).
    fn circle(&mut self, pos: Vector2I, diametre: i32, a_fill: FillType, width: i32) {
        if a_fill == FillType::NoFill && width == 0 {
            return;
        }

        self.set_current_line_width(width, None);

        let pos_dev = self.st.user_to_device_coordinates(pos);
        let mut radius = self.st.user_to_device_size(diametre as f64 / 2.0);
        let mut fill = a_fill;

        // If diameter is less than width, switch to filled mode
        if fill == FillType::NoFill && diametre < self.get_current_line_width() {
            fill = FillType::FilledShape;
            radius = self
                .st
                .user_to_device_size(diametre as f64 / 2.0 + width as f64 / 2.0);
        }

        // PDF supports only cubic beziers; use the standard 0.551784
        // approximation of a circle.
        let magic = radius * 0.551784;

        let e = |v: f64| encode_double(v);
        let line = format!(
            "{} {} m {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c {}",
            e(pos_dev.x - radius),
            e(pos_dev.y),
            e(pos_dev.x - radius),
            e(pos_dev.y + magic),
            e(pos_dev.x - magic),
            e(pos_dev.y + radius),
            e(pos_dev.x),
            e(pos_dev.y + radius),
            e(pos_dev.x + magic),
            e(pos_dev.y + radius),
            e(pos_dev.x + radius),
            e(pos_dev.y + magic),
            e(pos_dev.x + radius),
            e(pos_dev.y),
            e(pos_dev.x + radius),
            e(pos_dev.y - magic),
            e(pos_dev.x + magic),
            e(pos_dev.y - radius),
            e(pos_dev.x),
            e(pos_dev.y - radius),
            e(pos_dev.x - magic),
            e(pos_dev.y - radius),
            e(pos_dev.x - radius),
            e(pos_dev.y - magic),
            e(pos_dev.x - radius),
            e(pos_dev.y),
            if fill == FillType::NoFill { 's' } else { 'b' }
        );
        // NOTE(kicad parity): the C++ writes the four `c` operators on one
        // (very long) line; we keep that.
        let work = self.workbuf();
        let _ = writeln!(work, "{}", line);
    }

    /// `PDF_PLOTTER::Arc` (`PDF_plotter.cpp:457`) — polygonized via
    /// `arcPath` (`PDF_plotter.cpp:419`).
    fn arc(
        &mut self,
        center: Vector2D,
        a_start_angle: EdaAngle,
        a_angle: EdaAngle,
        radius: f64,
        fill: FillType,
        width: i32,
    ) {
        self.set_current_line_width(width, None);

        if radius <= 0.0 {
            let center_i = Vector2I::new(kiround(center.x), kiround(center.y));
            let pen = self.get_current_line_width();
            self.circle(center_i, pen, FillType::FilledShape, 0);
            return;
        }

        // arcPath()
        let mut path: Vec<Vector2D> = Vec::new();
        {
            let mut start_angle = -a_start_angle;
            let mut end_angle = start_angle - a_angle;
            let delta = EdaAngle::from_degrees(5.0);

            if start_angle > end_angle {
                std::mem::swap(&mut start_angle, &mut end_angle);
            }

            let start = Vector2I::new(
                kiround(center.x + radius * (-start_angle).cos()),
                kiround(center.y + radius * (-start_angle).sin()),
            );
            path.push(self.st.user_to_device_coordinates(start));

            let mut ii = start_angle + delta;

            while ii < end_angle {
                let end = Vector2I::new(
                    kiround(center.x + radius * (-ii).cos()),
                    kiround(center.y + radius * (-ii).sin()),
                );
                path.push(self.st.user_to_device_coordinates(end));
                ii += delta;
            }

            let end = Vector2I::new(
                kiround(center.x + radius * (-end_angle).cos()),
                kiround(center.y + radius * (-end_angle).sin()),
            );
            path.push(self.st.user_to_device_coordinates(end));
        }

        if path.len() >= 2 {
            let mut buf = String::new();
            let _ = write!(buf, "{} {} m ", encode_double(path[0].x), encode_double(path[0].y));

            for pt in &path[1..] {
                let _ = write!(buf, "{} {} l ", encode_double(pt.x), encode_double(pt.y));
            }

            let work = self.workbuf();
            let _ = write!(work, "{}", buf);
        }

        // If not filled we stroke it, otherwise we finish closing the pie at
        // the center
        if fill == FillType::NoFill {
            let work = self.workbuf();
            let _ = writeln!(work, "S");
        } else {
            let center_i = Vector2I::new(kiround(center.x), kiround(center.y));
            let pos_dev = self.st.user_to_device_coordinates(center_i);
            let x = encode_double(pos_dev.x);
            let y = encode_double(pos_dev.y);
            let work = self.workbuf();
            let _ = writeln!(work, "{} {} l b", x, y);
        }
    }

    /// `PDF_PLOTTER::PlotPoly` (`PDF_plotter.cpp:499`).
    fn plot_poly(
        &mut self,
        corner_list: &[Vector2I],
        fill: FillType,
        width: i32,
        _data: Option<&PlotData>,
    ) {
        if corner_list.len() <= 1 {
            return;
        }

        if fill == FillType::NoFill && width == 0 {
            return;
        }

        self.set_current_line_width(width, None);

        let pos = self.st.user_to_device_coordinates(corner_list[0]);
        let mut buf = String::new();
        let _ = write!(buf, "{:.6} {:.6} m ", pos.x, pos.y);

        for corner in &corner_list[1..] {
            let pos = self.st.user_to_device_coordinates(*corner);
            let _ = write!(buf, "{:.6} {:.6} l ", pos.x, pos.y);
        }

        // Close path and stroke and/or fill
        if fill == FillType::NoFill {
            let _ = writeln!(buf, "S");
        } else if width == 0 {
            let _ = writeln!(buf, "h f");
        } else {
            let _ = writeln!(buf, "b");
        }

        let work = self.workbuf();
        let _ = write!(work, "{}", buf);
    }

    /// `PDF_PLOTTER::PlotPoly( const SHAPE_LINE_CHAIN&, ... )`
    /// (`PDF_plotter.cpp:531`).
    fn plot_poly_chain(
        &mut self,
        line_chain: &ShapeLineChain,
        fill: FillType,
        width: i32,
        _data: Option<&PlotData>,
    ) {
        self.set_current_line_width(width, None);

        let mut handled_arcs: Vec<i32> = Vec::new();
        let mut path: Vec<Vector2D> = Vec::new();

        for ii in 0..line_chain.segment_count() {
            if line_chain.is_arc_segment(ii) {
                let arc_index = line_chain.arc_index(ii);

                if !handled_arcs.contains(&arc_index) {
                    handled_arcs.push(arc_index);
                    let arc = line_chain.arc(arc_index as usize).clone();
                    let center = arc.get_center();

                    // arcPath() again, with reversed output
                    let mut arc_path: Vec<Vector2D> = Vec::new();
                    {
                        let mut start_angle = -arc.get_start_angle();
                        let mut end_angle = start_angle - arc.get_central_angle();
                        let delta = EdaAngle::from_degrees(5.0);
                        let radius = arc.get_radius();
                        let center_d = Vector2D::new(center.x as f64, center.y as f64);

                        if start_angle > end_angle {
                            std::mem::swap(&mut start_angle, &mut end_angle);
                        }

                        let start = Vector2I::new(
                            kiround(center_d.x + radius * (-start_angle).cos()),
                            kiround(center_d.y + radius * (-start_angle).sin()),
                        );
                        arc_path.push(self.st.user_to_device_coordinates(start));

                        let mut a = start_angle + delta;

                        while a < end_angle {
                            let end = Vector2I::new(
                                kiround(center_d.x + radius * (-a).cos()),
                                kiround(center_d.y + radius * (-a).sin()),
                            );
                            arc_path.push(self.st.user_to_device_coordinates(end));
                            a += delta;
                        }

                        let end = Vector2I::new(
                            kiround(center_d.x + radius * (-end_angle).cos()),
                            kiround(center_d.y + radius * (-end_angle).sin()),
                        );
                        arc_path.push(self.st.user_to_device_coordinates(end));
                    }

                    for pt in arc_path.iter().rev() {
                        path.push(*pt);
                    }
                }
            } else {
                let seg = line_chain.segment(ii);
                path.push(self.st.user_to_device_coordinates(seg.a));
                path.push(self.st.user_to_device_coordinates(seg.b));
            }
        }

        if path.len() <= 1 {
            return;
        }

        let mut buf = String::new();
        let _ = write!(buf, "{} {} m ", encode_double(path[0].x), encode_double(path[0].y));

        for pt in &path[1..] {
            let _ = write!(buf, "{} {} l ", encode_double(pt.x), encode_double(pt.y));
        }

        // Close path and stroke and/or fill
        if fill == FillType::NoFill {
            let _ = writeln!(buf, "S");
        } else if width == 0 {
            let _ = writeln!(buf, "h f");
        } else {
            let _ = writeln!(buf, "b");
        }

        let work = self.workbuf();
        let _ = write!(work, "{}", buf);
    }

    /// `PDF_PLOTTER::PenTo` (`PDF_plotter.cpp:585`).
    fn pen_to(&mut self, pos: Vector2I, plume: u8) {
        if plume == b'Z' {
            if self.st.pen_state != b'Z' {
                let work = self.workbuf();
                let _ = writeln!(work, "S");
                self.st.pen_state = b'Z';
                self.st.pen_lastpos = Vector2I::new(-1, -1);
            }

            return;
        }

        if self.st.pen_state != plume || pos != self.st.pen_lastpos {
            let pos_dev = self.st.user_to_device_coordinates(pos);
            let work = self.workbuf();
            let _ = writeln!(
                work,
                "{:.6} {:.6} {}",
                pos_dev.x,
                pos_dev.y,
                if plume == b'D' { 'l' } else { 'm' }
            );
        }

        self.st.pen_state = plume;
        self.st.pen_lastpos = pos;
    }

    /// `PDF_PLOTTER::StartPlot` (`PDF_plotter.cpp:1177`).
    fn start_plot(&mut self, page_number: &str) -> bool {
        self.out.clear();

        // First things first: the customary null object
        self.xref_table.clear();
        self.xref_table.push(0);
        self.hyperlinks_in_page.clear();
        self.hyperlink_handles.clear();
        self.bookmarks_in_page.clear();
        self.total_outline_nodes = 0;
        self.page_handles.clear();
        self.page_numbers.clear();
        self.outline_root = OutlineNode::new();

        // The header. The second line is binary junk required to make the
        // file binary from the beginning.
        self.out.extend_from_slice(b"%PDF-1.5\n%\x80\x81\x82\x83\n");

        // Allocate an entry for the page tree root and the resource
        // dictionaries used by every page.
        self.page_tree_handle = self.alloc_pdf_object();
        self.font_res_dict_handle = self.alloc_pdf_object();
        self.img_res_dict_handle = self.alloc_pdf_object();
        self.js_names_handle = self.alloc_pdf_object();

        // The PDF is read from the end, (more or less)... so we start with
        // the page stream for page 1.
        self.start_page(page_number, "", "", "");
        true
    }

    /// `PDF_PLOTTER::EndPlot` (`PDF_plotter.cpp:1951`).
    fn end_plot(&mut self) -> bool {
        // Close the current page (often the only one)
        self.close_page();

        self.end_plot_emit_resources();

        // The page tree: a B-tree but luckily we only have few pages, so an
        // array is used.
        self.start_pdf_object(self.page_tree_handle);
        let _ = write!(self.out, "<<\n/Type /Pages\n/Kids [\n");

        for handle in &self.page_handles {
            let _ = writeln!(self.out, "{} 0 R", handle);
        }

        let _ = write!(self.out, "]\n/Count {}\n>>\n", self.page_handles.len());
        self.close_pdf_object();

        let info_dict_handle = self.start_pdf_object(-1);

        let dt = pdf_date_now();

        if self.st.title.is_empty() {
            // Windows uses '\' and other platforms use '/' as separator
            self.st.title = self
                .st
                .filename
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or("")
                .to_owned();
        }

        let _ = write!(
            self.out,
            "<<\n/Producer (KiCad PDF)\n/CreationDate ({})\n/Creator {}\n/Title {}\n/Author {}\n/Subject {}\n",
            dt,
            encode_string_for_plotter(&self.st.creator),
            encode_string_for_plotter(&self.st.title),
            encode_string_for_plotter(&self.st.author),
            encode_string_for_plotter(&self.st.subject)
        );

        let _ = writeln!(self.out, ">>");
        self.close_pdf_object();

        // Let's dump in the outline
        let outline_handle = self.emit_outline();

        // The catalog, at last
        let catalog_handle = self.start_pdf_object(-1);

        if outline_handle > 0 {
            let _ = writeln!(
                self.out,
                "<<\n/Type /Catalog\n/Pages {} 0 R\n/Version /1.5\n/PageMode /UseOutlines\n\
/Outlines {} 0 R\n/Names {} 0 R\n/PageLayout /SinglePage\n>>",
                self.page_tree_handle, outline_handle, self.js_names_handle
            );
        } else {
            let _ = writeln!(
                self.out,
                "<<\n/Type /Catalog\n/Pages {} 0 R\n/Version /1.5\n/PageMode /UseNone\n\
/PageLayout /SinglePage\n>>",
                self.page_tree_handle
            );
        }

        self.close_pdf_object();

        // Emit the xref table (each entry must be 20 bytes long, and object
        // zero must be done in that way).
        let xref_start = self.out.len();
        let _ = write!(
            self.out,
            "xref\n0 {}\n0000000000 65535 f \n",
            self.xref_table.len()
        );

        for offset in self.xref_table.iter().skip(1) {
            let _ = writeln!(self.out, "{:010} 00000 n ", offset);
        }

        // Done the xref, go for the trailer
        let _ = write!(
            self.out,
            "trailer\n<< /Size {} /Root {} 0 R /Info {} 0 R >>\nstartxref\n{}\n%%EOF\n",
            self.xref_table.len(),
            catalog_handle,
            info_dict_handle,
            xref_start
        );

        true
    }

    /// `PDF_PLOTTER::HyperlinkBox` (`PDF_plotter.cpp:2765`).
    fn hyperlink_box(&mut self, bbox: &Box2I, destination_url: &str) {
        self.hyperlinks_in_page.push((*bbox, destination_url.to_owned()));
    }

    /// `PDF_PLOTTER::Bookmark` (`PDF_plotter.cpp:2777`).
    fn bookmark(&mut self, bbox: &Box2I, name: &str, group_name: &str) {
        if let Some((_, group)) = self
            .bookmarks_in_page
            .iter_mut()
            .find(|(g, _)| g == group_name)
        {
            group.push((*bbox, name.to_owned()));
        } else {
            self.bookmarks_in_page
                .push((group_name.to_owned(), vec![(*bbox, name.to_owned())]));
        }
    }

    // PSLIKE pad flashes

    fn flash_pad_circle(&mut self, pad_pos: Vector2I, diameter: i32, _data: Option<&PlotData>) {
        pslike::flash_pad_circle(self, pad_pos, diameter);
    }

    fn flash_pad_oval(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        pslike::flash_pad_oval(self, pad_pos, size, pad_orient, data);
    }

    fn flash_pad_rect(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        pslike::flash_pad_rect(self, pad_pos, size, pad_orient, data);
    }

    fn flash_pad_round_rect(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        corner_radius: i32,
        orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        pslike::flash_pad_round_rect(self, pad_pos, size, corner_radius, orient, data);
    }

    fn flash_pad_custom(
        &mut self,
        _pad_pos: Vector2I,
        _size: Vector2I,
        _pad_orient: EdaAngle,
        polygons: &ShapePolySet,
        data: Option<&PlotData>,
    ) {
        pslike::flash_pad_custom(self, polygons, data);
    }

    fn flash_pad_trapez(
        &mut self,
        pad_pos: Vector2I,
        corners: &[Vector2I; 4],
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        pslike::flash_pad_trapez(self, pad_pos, corners, pad_orient, data);
    }

    fn flash_regular_polygon(
        &mut self,
        _shape_pos: Vector2I,
        _diameter: i32,
        _corner_count: i32,
        _orient: EdaAngle,
        _data: Option<&PlotData>,
    ) {
        // `PSLIKE_PLOTTER::FlashRegularPolygon`: do nothing (wxASSERT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_double_encoding() {
        assert_eq!(encode_double(0.0), "0");
        assert_eq!(encode_double(1.5), "1.5");
        assert_eq!(encode_double(0.0072), "0.0072");
        // exponent fallback
        assert_eq!(encode_double(1e-7), "0.0000001");
        assert_eq!(encode_double(-1e-12), "0");
    }

    #[test]
    fn pdf_string_encoding() {
        assert_eq!(encode_string_for_plotter("abc"), "(abc)");
        assert_eq!(encode_string_for_plotter("a(b)"), "(a\\(b\\))");
        assert_eq!(encode_string_for_plotter("é"), "<FEFF00E9>");
    }
}
