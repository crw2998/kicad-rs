//! Oracle harness: load a board and emit a fabrication output to stdout/files.
//!
//! Usage:
//!   fabgen drill-excellon <board> <outdir> <units mm|in> <zeros> <origin abs|aux> <mirror 0|1> <minheader 0|1> <merge 0|1> <oval route|alt>
//!   fabgen drill-gerber   <board> <outdir> <precision 5|6> <origin abs|aux>
//!   fabgen pos            <board> <outfile> <ascii|csv> <units mm|in> <side front|back|both> <smd 0|1> <exth 0|1> <dnp 0|1> <negx 0|1> <auxorg 0|1>
//!   fabgen d356           <board> <outfile>

use std::fs;
use std::path::Path;

use kicad_fab::export_d356::Ipc356dWriter;
use kicad_fab::gendrill_excellon_writer::ExcellonWriter;
use kicad_fab::gendrill_gerber_writer::GerberDrillWriter;
use kicad_fab::gendrill_writer_base::ZerosFmt;
use kicad_fab::place_file_exporter::PlaceFileExporter;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("");
    let board_path = &args[2];
    let bytes = fs::read(board_path).expect("read board");
    let mut board = parse_board_bytes(&bytes, board_path).expect("parse board");
    // Preserve the original filename for output naming.
    board.file_name = board_path.clone();

    match cmd {
        "drill-excellon" => {
            let outdir = &args[3];
            let units_mm = args[4] == "mm";
            let zeros = match args[5].as_str() {
                "suppressleading" => ZerosFmt::SuppressLeading,
                "suppresstrailing" => ZerosFmt::SuppressTrailing,
                "keep" => ZerosFmt::KeepZeros,
                _ => ZerosFmt::Decimal,
            };
            let aux = args[6] == "aux";
            let mirror = args[7] == "1";
            let minheader = args[8] == "1";
            let merge = args[9] == "1";
            let oval_route = args[10] == "route";

            let (lhs, rhs) = if units_mm { (3, 3) } else { (2, 4) };
            let offset = if aux {
                board.design_settings.aux_origin
            } else {
                Vector2I::new(0, 0)
            };

            let mut w = ExcellonWriter::new(&board);
            w.set_format(units_mm, zeros, lhs, rhs);
            w.set_options(mirror, minheader, offset, merge);
            w.set_route_mode_for_oval_holes(oval_route);
            for f in w.create_drill_files() {
                let p = Path::new(outdir).join(&f.filename);
                fs::write(&p, f.contents).expect("write drill");
                println!("{}", p.display());
            }
        }
        "drill-gerber" => {
            let outdir = &args[3];
            let precision: i32 = args[4].parse().unwrap_or(6);
            let aux = args[5] == "aux";
            let offset = if aux {
                board.design_settings.aux_origin
            } else {
                Vector2I::new(0, 0)
            };
            let mut w = GerberDrillWriter::new(&board);
            w.set_format(precision);
            w.set_options(offset);
            for f in w.create_drill_files() {
                let p = Path::new(outdir).join(&f.filename);
                fs::write(&p, f.contents).expect("write drill");
                println!("{}", p.display());
            }
        }
        "pos" => {
            let outfile = &args[3];
            let csv = args[4] == "csv";
            let units_mm = args[5] == "mm";
            let (front, back) = match args[6].as_str() {
                "front" => (true, false),
                "back" => (false, true),
                _ => (true, true),
            };
            let smd = args[7] == "1";
            let exth = args[8] == "1";
            let dnp = args[9] == "1";
            let negx = args[10] == "1";
            let auxorg = args[11] == "1";

            let exp = PlaceFileExporter::new(
                &board, units_mm, smd, exth, dnp, false, front, back, csv, auxorg, negx,
            );
            fs::write(outfile, exp.gen_position_data()).expect("write pos");
            println!("{}", outfile);
        }
        "d356" => {
            let outfile = &args[3];
            let w = Ipc356dWriter::new(&board);
            fs::write(outfile, w.write()).expect("write d356");
            println!("{}", outfile);
        }
        other => {
            eprintln!("unknown command: {}", other);
            std::process::exit(2);
        }
    }
}
