//! Sanity: every view bbox of a real demo board stays within the i32-safe
//! range the VIEW R-tree can index (guards the exact-bbox ports against
//! degenerate geometry blowing up rstar's area math).

use std::collections::BTreeSet;
use std::rc::Rc;

use kicad_pcb::lset::Lset;
use kicad_pcb_painter::draw_panel::gal_set_default_visible;
use kicad_pcb_painter::items::{BoardCtx, ItemRef, PcbItem};
use kicad_view::view_item::ViewItem;

const DEMO: &str = "/usr/share/kicad/demos/interf_u/interf_u.kicad_pcb";

fn load_ctx() -> Rc<BoardCtx> {
    let data = std::fs::read(DEMO).expect("demo board exists");
    let board = kicad_pcb::load_board_bytes(&data, DEMO).expect("board parses");
    let mut all = Lset::new();
    all.parse_hex("ffffffff_ffffffff_ffffffff_ffffffff");
    let elements: BTreeSet<i32> = gal_set_default_visible();
    BoardCtx::new(board, all, elements, None)
}

#[test]
fn view_bboxes_are_indexable() {
    let ctx = load_ctx();
    let limit = 1_500_000_000i64; // < i32::MAX, sane board coordinate range

    let mut refs: Vec<ItemRef> = Vec::new();
    for i in 0..ctx.board.drawings.len() {
        refs.push(ItemRef::BoardDrawing(i));
    }
    for i in 0..ctx.board.tracks.len() {
        refs.push(ItemRef::BoardTrack(i));
    }
    for (f, fp) in ctx.board.footprints.iter().enumerate() {
        refs.push(ItemRef::Footprint(f));
        for i in 0..fp.fields.len() {
            refs.push(ItemRef::FpField(f, i));
        }
        for i in 0..fp.pads.len() {
            refs.push(ItemRef::FpPad(f, i));
        }
        for i in 0..fp.drawings.len() {
            refs.push(ItemRef::FpDrawing(f, i));
        }
    }
    for i in 0..ctx.board.zones.len() {
        refs.push(ItemRef::BoardZone(i));
    }

    for r in refs {
        let item = PcbItem::new(ctx.clone(), r);
        let b = item.view_bbox();
        assert!(
            i64::from(b.get_left()).abs() < limit
                && i64::from(b.get_right()).abs() < limit
                && i64::from(b.get_top()).abs() < limit
                && i64::from(b.get_bottom()).abs() < limit,
            "monster bbox for {r:?}: ({}, {}) - ({}, {})",
            b.get_left(),
            b.get_top(),
            b.get_right(),
            b.get_bottom()
        );
    }
}
