//! Port of `common/jobs/job_registry.{h,cpp}` and the `REGISTER_JOB` /
//! `REGISTER_DEPRECATED_JOB` table scattered across `common/jobs/job_*.cpp`.
//!
//! The C++ registry maps a job *type* string (e.g. `"pcb_export_drill"`) onto a
//! factory plus the `KIWAY::FACE_T` that should process it. In the headless CLI
//! port we do not have kifaces; instead we keep the *kiface kind* so the runner
//! can dispatch to the right sibling handler family (PCB / SCH / GERBVIEW) or
//! recognise a "special" job (copyfiles / execute) handled inline. The exact
//! per-job parameter sets are preserved opaquely as JSON (see `jobset.rs`), so
//! the registry only needs the dispatch metadata, not a typed factory.

/// Which engine family processes a job. Mirrors `KIWAY::FACE_T` for the subset
/// of faces the job registry uses, plus the sentinel used for special jobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kiface {
    /// `KIWAY::FACE_SCH`
    Sch,
    /// `KIWAY::FACE_PCB`
    Pcb,
    /// `KIWAY::FACE_GERBVIEW`
    Gerbview,
    /// `KIWAY::KIWAY_FACE_COUNT` — i.e. a "special" job run inline by the runner.
    Special,
}

/// One row of the C++ job registry (`JOB_REGISTRY_ENTRY`).
#[derive(Debug, Clone, Copy)]
pub struct JobRegistryEntry {
    pub kiface: Kiface,
    pub title: &'static str,
    pub deprecated: bool,
}

/// `JOB_REGISTRY::GetKifaceType` + the registration table.
///
/// Returns `None` when the type is unknown (C++ returns `KIWAY_FACE_COUNT` and
/// `CreateInstance` returns nullptr, leaving the job unhandled).
pub fn lookup(job_type: &str) -> Option<JobRegistryEntry> {
    // Order/content copied verbatim from the `REGISTER_JOB` macros in
    // common/jobs/job_*.cpp (see also `git grep REGISTER_JOB`).
    use Kiface::*;
    let (kiface, title, deprecated) = match job_type {
        // gerbview
        "gerber_diff" => (Gerbview, "Gerber: Diff", false),
        "gerber_export_png" => (Gerbview, "Gerber: Export PNG", false),
        "gerber_info" => (Gerbview, "Gerber: Info", false),
        // pcb
        "pcb_drc" => (Pcb, "PCB: Perform DRC", false),
        "pcb_export_3d" => (Pcb, "PCB: Export 3D Model", false),
        "pcb_export_drill" => (Pcb, "PCB: Export Drill Data", false),
        "pcb_export_dxf" => (Pcb, "PCB: Export DXF", false),
        "pcb_export_gencad" => (Pcb, "PCB: Export GenCAD", false),
        "pcb_export_gerbers" => (Pcb, "PCB: Export Gerbers", false),
        "pcb_export_hpgl" => (Pcb, "PCB: Export HPGL", true), // deprecated
        "pcb_export_ipc2581" => (Pcb, "PCB: Export IPC-2581", false),
        "pcb_export_ipcd356" => (Pcb, "PCB: Export IPC-D-356", false),
        "pcb_export_odb" => (Pcb, "PCB: Export ODB++", false),
        "pcb_export_pdf" => (Pcb, "PCB: Export PDF", false),
        "pcb_export_png" => (Pcb, "PCB: Export PNG", false),
        "pcb_export_pos" => (Pcb, "PCB: Export Position Data", false),
        "pcb_export_ps" => (Pcb, "PCB: Export Postscript", false),
        "pcb_export_stats" => (Pcb, "PCB: Export Board Statistics", false),
        "pcb_export_svg" => (Pcb, "PCB: Export SVG", false),
        "pcb_render" => (Pcb, "PCB: Render", false),
        // sch
        "sch_erc" => (Sch, "Schematic: Perform ERC", false),
        "sch_export_bom" => (Sch, "Schematic: Generate Bill of Materials", false),
        "sch_export_netlist" => (Sch, "Schematic: Export Netlist", false),
        "sch_export_plot_dxf" => (Sch, "Schematic: Export DXF", false),
        "sch_export_plot_hpgl" => (Sch, "Schematic: Export HPGL", true), // deprecated
        "sch_export_plot_pdf" => (Sch, "Schematic: Export PDF", false),
        "sch_export_plot_png" => (Sch, "Schematic: Export PNG", false),
        "sch_export_plot_ps" => (Sch, "Schematic: Export Postscript", false),
        "sch_export_plot_svg" => (Sch, "Schematic: Export SVG", false),
        // special (KIWAY_FACE_COUNT)
        "special_copyfiles" => (Special, "Special: Copy Files", false),
        "special_execute" => (Special, "Special: Execute Command", false),
        _ => return None,
    };

    Some(JobRegistryEntry {
        kiface,
        title,
        deprecated,
    })
}

/// `GetKifaceType`.
pub fn kiface_type(job_type: &str) -> Option<Kiface> {
    lookup(job_type).map(|e| e.kiface)
}

/// `JOB::GetDefaultDescription()` per job type — the string used in the runner's
/// banner when a job's stored `description` is empty (jobset.cpp:178). Most are
/// static; the netlist and render jobs interpolate their `format`. `settings`
/// is the job's opaque settings blob (used only for the format-dependent ones).
///
/// Returns the empty string for the base `JOB` (which is what the C++ does for
/// any job whose subclass doesn't override it — none in the registered set, but
/// the fallback is kept for forward-compat).
pub fn default_description(job_type: &str, settings: &serde_json::Value) -> String {
    let fmt = || {
        settings
            .get("format")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };

    let s = match job_type {
        "gerber_diff" => "Gerber Diff",
        "gerber_export_png" => "Gerber Export PNG",
        "gerber_info" => "Gerber Info",
        "pcb_drc" => "Perform DRC",
        "pcb_export_3d" => "3D model export",
        "pcb_export_drill" => "Export drill data",
        "pcb_export_dxf" => "Export DXF",
        "pcb_export_gencad" => "Export GenCAD File",
        "pcb_export_gerber" => "Export single Gerber",
        "pcb_export_gerbers" => "Export Gerbers",
        "pcb_export_hpgl" => "Export HPGL",
        "pcb_export_ipc2581" => "Export IPC-2581",
        "pcb_export_ipcd356" => "Export IPC-D-356",
        "pcb_export_odb" => "Export ODB++",
        "pcb_export_pdf" => "Export PDF",
        "pcb_export_png" => "Export PNG",
        "pcb_export_pos" => "Export position data",
        "pcb_export_ps" => "Export Postscript",
        "pcb_export_stats" => "Export board statistics",
        "pcb_export_svg" => "Export SVG",
        // JOB_PCB_RENDER: "Render %s" with the format name.
        "pcb_render" => {
            let name = match fmt().as_str() {
                "jpeg" => "JPEG",
                "png" => "PNG",
                _ => "",
            };
            return format!("Render {name}");
        }
        "sch_erc" => "Perform ERC",
        "sch_export_bom" => "Generate bill of materials",
        // JOB_EXPORT_SCH_NETLIST: "Export %s netlist" with the format name.
        "sch_export_netlist" => {
            let name = match fmt().as_str() {
                "kicad" => "KiCad",
                "xml" => "XML",
                "orcadpcb2" => "OrcadPCB2",
                "allegro" => "Allegro",
                "pads" => "PADS",
                "cadstar" => "CadStar",
                "spice" => "SPICE",
                "spicemodel" => "SPICE Model",
                _ => "",
            };
            return format!("Export {name} netlist");
        }
        "sch_export_plot_dxf" => "Export DXF",
        "sch_export_plot_hpgl" => "Export HPGL",
        "sch_export_plot_pdf" => "Export PDF",
        "sch_export_plot_png" => "Export PNG",
        "sch_export_plot_ps" => "Export Postscript",
        "sch_export_plot_svg" => "Export SVG",
        "special_copyfiles" => "Copy files",
        "special_execute" => "Execute command",
        _ => "",
    };
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_and_unknown_types() {
        assert_eq!(kiface_type("pcb_export_drill"), Some(Kiface::Pcb));
        assert_eq!(kiface_type("sch_export_netlist"), Some(Kiface::Sch));
        assert_eq!(kiface_type("special_execute"), Some(Kiface::Special));
        assert_eq!(kiface_type("gerber_info"), Some(Kiface::Gerbview));
        assert_eq!(kiface_type("nonexistent_job"), None);
    }

    #[test]
    fn deprecated_flag() {
        assert!(lookup("pcb_export_hpgl").unwrap().deprecated);
        assert!(lookup("sch_export_plot_hpgl").unwrap().deprecated);
        assert!(!lookup("pcb_export_pdf").unwrap().deprecated);
    }
}
