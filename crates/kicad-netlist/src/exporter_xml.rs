//! `kicadxml` generic netlist (`netlist_exporter_xml.cpp`) and the shared
//! XNODE tree builder used by both XML and the s-expression writer.

use kicad_sch_conn::string_utils::unescape_string;

use crate::model::{NetlistModel, Net};
use crate::xnode::XNode;

/// Build the `<export version="E">` tree for the `GNL_OPT_KICAD` path.
///
/// `for_kicad == true` selects the s-expression flavour: net names stay
/// escaped (XML unescapes them).  Sections that the 9.0.2 oracle does not emit
/// (groups/variants/units/component_classes/net_chains) are omitted.
pub fn make_root(model: &NetlistModel, date: &str, tool: &str, for_kicad: bool) -> XNode {
    let mut root = XNode::new("export");
    root.attr("version", "E");

    root.child(make_design_header(model, date, tool));
    root.child(make_symbols(model));
    root.child(make_libparts(model));
    root.child(make_libraries(model));
    root.child(make_list_of_nets(model, for_kicad));

    root
}

fn make_design_header(model: &NetlistModel, date: &str, tool: &str) -> XNode {
    let mut design = XNode::new("design");
    design.child(XNode::with_text("source", &model.source));
    design.child(XNode::with_text("date", date));
    design.child(XNode::with_text("tool", tool));

    for sheet in &model.sheets {
        let mut xsheet = XNode::new("sheet");
        xsheet
            .attr("number", &sheet.number)
            .attr("name", &sheet.name)
            .attr("tstamps", &sheet.tstamps);

        let mut tb = XNode::new("title_block");
        tb.child(XNode::with_text("title", &sheet.title));
        tb.child(XNode::with_text("company", &sheet.company));
        tb.child(XNode::with_text("rev", &sheet.rev));
        tb.child(XNode::with_text("date", &sheet.date));
        tb.child(XNode::with_text("source", &sheet.source));

        for (i, comment) in sheet.comments.iter().enumerate() {
            let mut xc = XNode::new("comment");
            xc.attr("number", &format!("{}", i + 1)).attr("value", comment);
            tb.child(xc);
        }

        xsheet.child(tb);
        design.child(xsheet);
    }

    design
}

fn make_symbols(model: &NetlistModel) -> XNode {
    let mut xcomps = XNode::new("components");

    for comp in &model.components {
        let mut xcomp = XNode::new("comp");
        xcomp.attr("ref", &comp.reference);

        // value (always present, ~ when blank)
        if comp.value.is_empty() {
            xcomp.child(XNode::with_text("value", "~"));
        } else {
            xcomp.child(XNode::with_text("value", &comp.value));
        }

        if !comp.footprint.is_empty() {
            xcomp.child(XNode::with_text("footprint", &comp.footprint));
        }
        if !comp.datasheet.is_empty() {
            xcomp.child(XNode::with_text("datasheet", &comp.datasheet));
        }
        if !comp.description.is_empty() {
            xcomp.child(XNode::with_text("description", &comp.description));
        }

        // <fields>: user fields then Footprint/Datasheet/Description.
        let mut xfields = XNode::new("fields");
        for (name, value) in &comp.fields {
            let mut xf = XNode::with_text("field", value);
            xf.attr("name", name);
            xfields.child(xf);
        }
        // The mandatory triple is always present (value may be empty).
        for name in ["Footprint", "Datasheet", "Description"] {
            let value = match name {
                "Footprint" => &comp.footprint,
                "Datasheet" => &comp.datasheet,
                _ => &comp.description,
            };
            let mut xf = XNode::with_text("field", value);
            xf.attr("name", name);
            xfields.child(xf);
        }
        xcomp.child(xfields);

        // <libsource>
        let mut xlib = XNode::new("libsource");
        xlib
            .attr("lib", &comp.libsource_lib)
            .attr("part", &comp.libsource_part)
            .attr("description", &comp.libsource_description);
        xcomp.child(xlib);

        // <property> for user fields then sheet fields.
        for (name, value) in &comp.properties {
            let mut xp = XNode::new("property");
            xp.attr("name", name).attr("value", value);
            xcomp.child(xp);
        }

        if comp.excluded_from_bom {
            let mut xp = XNode::new("property");
            xp.attr("name", "exclude_from_bom");
            xcomp.child(xp);
        }
        if comp.excluded_from_board {
            let mut xp = XNode::new("property");
            xp.attr("name", "exclude_from_board");
            xcomp.child(xp);
        }
        if comp.excluded_from_pos_files {
            let mut xp = XNode::new("property");
            xp.attr("name", "exclude_from_pos_files");
            xcomp.child(xp);
        }
        if comp.dnp {
            let mut xp = XNode::new("property");
            xp.attr("name", "dnp");
            xcomp.child(xp);
        }

        if let Some(kw) = &comp.ki_keywords {
            let mut xp = XNode::new("property");
            xp.attr("name", "ki_keywords").attr("value", kw);
            xcomp.child(xp);
        }
        if let Some(fpf) = &comp.ki_fp_filters {
            let mut xp = XNode::new("property");
            xp.attr("name", "ki_fp_filters").attr("value", fpf);
            xcomp.child(xp);
        }

        let mut xsp = XNode::new("sheetpath");
        xsp
            .attr("names", &comp.sheetpath_names)
            .attr("tstamps", &comp.sheetpath_tstamps);
        xcomp.child(xsp);

        // component_classes (per-symbol), sorted distinct class names.
        if !comp.component_classes.is_empty() {
            let mut xcc = XNode::new("component_classes");
            for class in &comp.component_classes {
                xcc.child(XNode::with_text("class", class));
            }
            xcomp.child(xcc);
        }

        // tstamps: extra-unit UUIDs first (in collected order), primary last.
        let mut xts = XNode::new("tstamps");
        let mut tokens: Vec<String> = comp.extra_unit_uuids.clone();
        tokens.push(comp.uuid.clone());
        xts.text_tokens = Some(tokens);
        xcomp.child(xts);

        xcomps.child(xcomp);
    }

    xcomps
}

fn make_libparts(model: &NetlistModel) -> XNode {
    let mut xlibparts = XNode::new("libparts");

    for lp in &model.libparts {
        let mut xlibpart = XNode::new("libpart");
        xlibpart.attr("lib", &lp.lib).attr("part", &lp.part);

        if !lp.description.is_empty() {
            xlibpart.child(XNode::with_text("description", &lp.description));
        }
        if !lp.docs.is_empty() {
            xlibpart.child(XNode::with_text("docs", &lp.docs));
        }

        if !lp.footprints.is_empty() {
            let mut xfps = XNode::new("footprints");
            for fp in &lp.footprints {
                xfps.child(XNode::with_text("fp", fp));
            }
            xlibpart.child(xfps);
        }

        let mut xfields = XNode::new("fields");
        for (name, value) in &lp.fields {
            let mut xf = XNode::with_text("field", value);
            xf.attr("name", name);
            xfields.child(xf);
        }
        xlibpart.child(xfields);

        if !lp.pins.is_empty() {
            let mut xpins = XNode::new("pins");
            for pin in &lp.pins {
                let mut xpin = XNode::new("pin");
                xpin
                    .attr("num", &pin.num)
                    .attr("name", &pin.name)
                    .attr("type", &pin.pin_type);
                xpins.child(xpin);
            }
            xlibpart.child(xpins);
        }

        xlibparts.child(xlibpart);
    }

    xlibparts
}

fn make_libraries(model: &NetlistModel) -> XNode {
    let mut xlibs = XNode::new("libraries");
    for lib in &model.libraries {
        let mut xlib = XNode::new("library");
        xlib.attr("logical", &lib.logical);
        xlib.child(XNode::with_text("uri", &lib.uri));
        xlibs.child(xlib);
    }
    xlibs
}

fn make_list_of_nets(model: &NetlistModel, for_kicad: bool) -> XNode {
    let mut xnets = XNode::new("nets");

    // The XML netlist unescapes net names *before* sorting (the s-expr netlist
    // keeps them escaped), so the two formats can order — and therefore number
    // — nets differently.  Re-sort by the display name for the XML flavour.
    let order: Vec<&Net> = if for_kicad {
        model.nets.iter().collect()
    } else {
        let mut v: Vec<&Net> = model.nets.iter().collect();
        v.sort_by(|a, b| {
            kicad_sch_conn::string_utils::str_num_cmp(
                &unescape_string(&a.name),
                &unescape_string(&b.name),
            )
        });
        v
    };

    let mut code = 0;
    for net in order {
        code += 1;
        let net_node = make_net(net, code, for_kicad);
        if let Some(n) = net_node {
            xnets.child(n);
        }
    }

    xnets
}

fn make_net(net: &Net, code: usize, for_kicad: bool) -> Option<XNode> {
    // Determine "all pins stacked" (single-pin nets are implicitly stacked).
    let all_stacked = if net.nodes.len() > 1 {
        let first = &net.nodes[0];
        net.nodes[1..].iter().all(|n| {
            n.parent_symbol_key == first.parent_symbol_key
                && n.pin_position == first.pin_position
                && n.pin_name_for_stack == first.pin_name_for_stack
        })
    } else {
        true
    };

    let display_name = if for_kicad {
        net.name.clone()
    } else {
        unescape_string(&net.name)
    };

    let mut xnet: Option<XNode> = None;

    for node in &net.nodes {
        if node.reference.starts_with('#') {
            continue;
        }

        let xn = xnet.get_or_insert_with(|| {
            let mut n = XNode::new("net");
            n.attr("code", &format!("{}", code))
                .attr("name", &display_name)
                .attr("class", &net.class);
            n
        });

        for num in &node.stacked_nums {
            let mut xnode = XNode::new("node");
            xnode.attr("ref", &node.reference).attr("pin", num);

            // NOTE(kicad parity / 9.0.2): the pinfunction is the pin's shown
            // name verbatim (master adds a `_<num>` suffix for stacked pins;
            // 9.0.2 does not).
            if !node.pin_base_name.is_empty() {
                xnode.attr("pinfunction", &node.pin_base_name);
            }

            let mut type_attr = node.pin_type.clone();
            // NOTE(kicad parity / 9.0.2): the `+no_connect` suffix is only added
            // when the pin's intrinsic type is not already `no_connect` (a pin
            // that is itself a no-connect pin is left as plain `no_connect`).
            if net.has_no_connect
                && (net.nodes.len() == 1 || all_stacked)
                && node.pin_type != "no_connect"
            {
                type_attr.push_str("+no_connect");
            }
            xnode.attr("pintype", &type_attr);

            xn.child(xnode);
        }
    }

    xnet
}

/// Serialize the full `kicadxml` document.
pub fn write(model: &NetlistModel, date: &str, tool: &str) -> String {
    let root = make_root(model, date, tool, false);
    root.to_xml_document()
}
