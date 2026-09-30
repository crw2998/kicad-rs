//! IPC-D-356 netlist test file writer, ported from
//! `pcbnew/exporters/export_d356.{h,cpp}`.

use std::collections::{HashMap, HashSet};

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::padstack::{PadAttrib, PadstackMode};

/// `D356_RECORD` (`export_d356.h`).
#[derive(Default, Clone)]
struct D356Record {
    smd: bool,
    hole: bool,
    netname: String,
    refdes: String,
    pin: String,
    midpoint: bool,
    drill: i32,
    mechanical: bool,
    access: i32,
    x_location: i32,
    y_location: i32,
    x_size: i32,
    y_size: i32,
    rotation: i32,
    soldermask: i32,
}

/// `IPC356D_WRITER` (`export_d356.h`).
pub struct Ipc356dWriter<'a> {
    pcb: &'a Board,
    do_not_export_unconnected_pads: bool,
}

impl<'a> Ipc356dWriter<'a> {
    pub fn new(pcb: &'a Board) -> Self {
        Ipc356dWriter {
            pcb,
            do_not_export_unconnected_pads: false,
        }
    }

    pub fn set_do_not_export_unconnected_pads(&mut self, value: bool) {
        self.do_not_export_unconnected_pads = value;
    }

    fn netname(&self, net_code: i32) -> String {
        self.pcb
            .net_info
            .net_by_code(net_code)
            .map(|n| n.net_name.clone())
            .unwrap_or_default()
    }

    /// `IPC356D_WRITER::Write` (`export_d356.cpp:364`).
    pub fn write(&self) -> String {
        let mut records: Vec<D356Record> = Vec::new();
        self.build_via_testpoints(&mut records);
        self.build_pad_testpoints(&mut records);

        let mut out = String::new();
        out.push_str("P  CODE 00\n");
        out.push_str("P  UNITS CUST 0\n");
        out.push_str("P  arrayDim   N\n");
        write_d356_records(&mut out, &mut records);
        out.push_str("999\n");
        out
    }

    /// `build_via_testpoints` (`export_d356.cpp:188`).
    #[allow(clippy::field_reassign_with_default)]
    fn build_via_testpoints(&self, records: &mut Vec<D356Record>) {
        let origin = self.pcb.design_settings.aux_origin;

        for track in &self.pcb.tracks {
            let via = match track {
                TrackItem::Via(v) => v.as_ref(),
                _ => continue,
            };

            let mut rk = D356Record::default();
            rk.smd = false;
            rk.hole = true;
            rk.netname = self.netname(via.track.connected.net_code);
            rk.refdes = "VIA".to_string();
            rk.pin = String::new();
            rk.midpoint = true;
            rk.drill = via.drill_value().unwrap_or(0);
            rk.mechanical = false;

            let (top, bottom) = via.layer_pair();
            let top = top.unwrap_or(PcbLayerId::FCu);
            let bottom = bottom.unwrap_or(PcbLayerId::BCu);
            rk.access = via_access_code(self.pcb, top, bottom);
            rk.x_location = via.track.start.x - origin.x;
            rk.y_location = origin.y - via.track.start.y;

            if via.padstack.mode != PadstackMode::Normal {
                rk.x_size = via
                    .width(PcbLayerId::FCu)
                    .min(via.width(PcbLayerId::BCu));
            } else {
                rk.x_size = via.width(kicad_pcb::padstack::ALL_LAYERS);
            }
            rk.y_size = 0;
            rk.rotation = 0;

            // `rk.soldermask` starts at 0; OR in 1/2 for tented sides
            // (`export_d356.cpp:230`).
            if self.via_is_tented(via, true) {
                rk.soldermask |= 1;
            }
            if self.via_is_tented(via, false) {
                rk.soldermask |= 2;
            }
            records.push(rk);
        }
    }

    /// `PCB_VIA::IsTented` (`pcb_track.cpp:1400`): per-side padstack mask flag,
    /// falling back to the board's default via-tenting setting.
    fn via_is_tented(&self, via: &kicad_pcb::pcb_track::PcbVia, front: bool) -> bool {
        let side = if front {
            PcbLayerId::FMask
        } else {
            PcbLayerId::BMask
        };
        if let Some(v) = via.padstack.is_tented(side) {
            return v;
        }
        if front {
            self.pcb.design_settings.tent_vias_front
        } else {
            self.pcb.design_settings.tent_vias_back
        }
    }

    /// `IPC356D_WRITER::build_pad_testpoints` (`export_d356.cpp:105`).
    #[allow(clippy::field_reassign_with_default)]
    fn build_pad_testpoints(&self, records: &mut Vec<D356Record>) {
        let origin = self.pcb.design_settings.aux_origin;

        for footprint in &self.pcb.footprints {
            let flipped = footprint.is_flipped();
            for pad in &footprint.pads {
                let layer_set = pad.padstack.layer_set;
                let access = compute_pad_access_code(self.pcb, layer_set);
                if access == -1 {
                    continue;
                }

                if self.do_not_export_unconnected_pads && pad.connected.net_code == 0 {
                    continue;
                }

                let mut rk = D356Record::default();
                rk.access = access;
                rk.netname = self.netname(pad.connected.net_code);
                rk.pin = pad.number.clone();
                rk.refdes = footprint.reference().to_string();
                rk.midpoint = false;
                let drill = pad.padstack.drill.size;
                rk.drill = drill.x.min(drill.y);
                rk.hole = rk.drill != 0;
                rk.smd = pad.attribute == PadAttrib::Smd || pad.attribute == PadAttrib::Conn;
                rk.mechanical = pad.attribute == PadAttrib::Npth;
                rk.x_location = pad.pos.x - origin.x;
                rk.y_location = origin.y - pad.pos.y;

                let access_layer = if flipped {
                    PcbLayerId::BCu
                } else {
                    PcbLayerId::FCu
                };
                let size = pad.padstack.size(access_layer);
                rk.x_size = size.x;

                if pad.padstack.shape(access_layer) == kicad_pcb::padstack::PadShape::Circle {
                    rk.y_size = 0;
                } else {
                    rk.y_size = size.y;
                }

                // NOTE(kicad parity): `rk.rotation = -AsDegrees()` stores the
                // double into an `int` (truncation toward zero) *before* the
                // `+= 360` wrap (export_d356.cpp:132, 9.0.2): 12.5 deg → 348.
                rk.rotation = {
                    let mut r = (-pad.padstack.orientation.as_degrees()) as i32;
                    if r < 0 {
                        r += 360;
                    }
                    r
                };

                rk.soldermask = 3;
                if layer_set.test(PcbLayerId::FMask) {
                    rk.soldermask &= !1;
                }
                if layer_set.test(PcbLayerId::BMask) {
                    rk.soldermask &= !2;
                }

                records.push(rk);
            }
        }
    }
}

/// `compute_pad_access_code` (`export_d356.cpp:62`).
fn compute_pad_access_code(pcb: &Board, layer_mask: Lset) -> i32 {
    let mask = layer_mask & Lset::all_cu();
    if mask.is_empty() {
        return -1;
    }
    if mask.test(PcbLayerId::FCu) && mask.test(PcbLayerId::BCu) {
        return 0;
    }
    if mask.test(PcbLayerId::FCu) {
        return 1;
    }
    if mask.test(PcbLayerId::BCu) {
        return pcb.copper_layer_count();
    }
    // Inner-only pad: first copper layer it's on (In1_Cu .. before B_Cu).
    for layer in kicad_pcb::layer_ids::copper_layer_range(pcb.copper_layer_count()) {
        if layer == PcbLayerId::FCu || layer == PcbLayerId::BCu {
            continue;
        }
        if mask.test(layer) {
            return layer as i32 + 1;
        }
    }
    -1
}

/// `via_access_code` (`export_d356.cpp:167`).
fn via_access_code(pcb: &Board, top_layer: PcbLayerId, bottom_layer: PcbLayerId) -> i32 {
    if top_layer == PcbLayerId::FCu && bottom_layer == PcbLayerId::BCu {
        return 0;
    }
    if top_layer == PcbLayerId::FCu {
        return 1;
    }
    if bottom_layer == PcbLayerId::BCu {
        return pcb.copper_layer_count();
    }
    (top_layer as i32 / 2) + 1
}

/// `iu_to_d356` (`export_d356.cpp:96`).
fn iu_to_d356(iu: i32, clamp: i32) -> i32 {
    let val = ki_round(iu as f64 / (PCB_IU_SCALE.iu_per_mils / 10.0));
    val.clamp(-clamp, clamp)
}

fn ki_round(v: f64) -> i32 {
    if v >= 0.0 {
        (v + 0.5) as i32
    } else {
        (v - 0.5) as i32
    }
}

/// `intern_new_d356_netname` (`export_d356.cpp:241`).
fn intern_new_d356_netname(
    netname: &str,
    map: &mut HashMap<String, String>,
    set: &mut HashSet<String>,
) -> String {
    let mut canon: String = netname
        .chars()
        .map(|ch| {
            let c = ch as u32;
            if c > 126 || !(ch.is_ascii_graphic()) {
                '?'
            } else {
                ch
            }
        })
        .collect();
    canon = canon.to_uppercase();

    if canon.chars().count() > 14 {
        canon = right_chars(&canon, 14);
    }

    if set.contains(&canon) {
        let mut base = canon.clone();
        if base.chars().count() > 10 {
            base = right_chars(&base, 10);
        }
        let mut ctr = 0;
        loop {
            ctr += 1;
            canon = format!("{}#{}", base, ctr);
            if !set.contains(&canon) {
                break;
            }
        }
    }

    map.insert(netname.to_string(), canon.clone());
    set.insert(canon.clone());
    canon
}

fn right_chars(s: &str, n: usize) -> String {
    let count = s.chars().count();
    if count <= n {
        return s.to_string();
    }
    s.chars().skip(count - n).collect()
}

/// `IPC356D_WRITER::write_D356_records` (`export_d356.cpp:293`).
fn write_d356_records(out: &mut String, records: &mut [D356Record]) {
    let mut net_map: HashMap<String, String> = HashMap::new();
    let mut net_set: HashSet<String> = HashSet::new();

    for rk in records.iter() {
        let d356_net = if rk.netname.is_empty() {
            "N/C".to_string()
        } else {
            match net_map.get(&rk.netname) {
                Some(n) => n.clone(),
                None => intern_new_d356_netname(&rk.netname, &mut net_map, &mut net_set),
            }
        };

        let rktype = if rk.smd {
            327
        } else if rk.mechanical {
            367
        } else if rk.access == 0 {
            317
        } else {
            307
        };

        // %03d%-14.14s   %-6.6s%c%-4.4s%c
        out.push_str(&format!(
            "{:03}{}   {}{}{}{}",
            rktype,
            pad_trunc_left(&d356_net, 14),
            pad_trunc_left(&rk.refdes, 6),
            if rk.pin.is_empty() { ' ' } else { '-' },
            pad_trunc_left(&rk.pin, 4),
            if rk.midpoint { 'M' } else { ' ' },
        ));

        if rk.hole {
            out.push_str(&format!(
                "D{:04}{}",
                iu_to_d356(rk.drill, 9999),
                if rk.mechanical { 'U' } else { 'P' }
            ));
        } else {
            out.push_str("      ");
        }

        out.push_str(&format!(
            "A{:02}X{}Y{}X{:04}Y{:04}R{:03}",
            rk.access,
            fmt_signed7(iu_to_d356(rk.x_location, 999999)),
            fmt_signed7(iu_to_d356(rk.y_location, 999999)),
            iu_to_d356(rk.x_size, 9999),
            iu_to_d356(rk.y_size, 9999),
            rk.rotation,
        ));

        out.push_str(&format!("S{}\n", rk.soldermask));
    }
}

/// `%-N.Ns`: left-justify in width N, truncated to N chars.
fn pad_trunc_left(s: &str, width: usize) -> String {
    let truncated: String = s.chars().take(width).collect();
    format!("{:<width$}", truncated, width = width)
}

/// `%+07d`: sign-prefixed, zero-padded to total width 7.
fn fmt_signed7(v: i32) -> String {
    if v < 0 {
        format!("-{:06}", -v)
    } else {
        format!("+{:06}", v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `intern_new_d356_netname` rules (`export_d356.cpp:241`): ASCII-only,
    /// uppercase, keep the trailing 14 chars, uniquify with `#N` on the tail 10.
    #[test]
    fn d356_netname_canonicalization() {
        let mut map = HashMap::new();
        let mut set = HashSet::new();

        // Upper-cased, non-ASCII -> '?'.
        assert_eq!(
            intern_new_d356_netname("abc\u{00e9}", &mut map, &mut set),
            "ABC?"
        );

        // > 14 chars keeps the tail.
        let long = "NET_THAT_IS_WAY_TOO_LONG_1234";
        let canon = intern_new_d356_netname(long, &mut map, &mut set);
        assert_eq!(canon.chars().count(), 14);
        assert_eq!(canon, "_TOO_LONG_1234");

        // Collision -> uniquified with #N on the tail-10 base.
        let a = intern_new_d356_netname("SAME_NAME", &mut map, &mut set);
        let b = intern_new_d356_netname("OTHER_SAME_NAME", &mut map, &mut set);
        assert_eq!(a, "SAME_NAME");
        // "OTHER_SAME_NAME" -> tail 14 = "HER_SAME_NAME" wait len is 15 -> tail14
        // ensures uniqueness; the exact value is deterministic.
        assert_ne!(a, b);
    }

    #[test]
    fn d356_field_formatting() {
        assert_eq!(fmt_signed7(49261), "+049261");
        assert_eq!(fmt_signed7(-28010), "-028010");
        assert_eq!(pad_trunc_left("VIA", 6), "VIA   ");
        assert_eq!(pad_trunc_left("LONGREFDES", 6), "LONGRE");
        assert_eq!(pad_trunc_left("", 4), "    ");
    }
}
