#!/usr/bin/env python3
"""Generate the Fabrication Toolkit differential fixtures.

Run with the *official* KiCad 9.0.2 Python (``/usr/bin/python3`` with the
system ``pcbnew``): each board is written as KiCad 9 s-expressions, then
loaded and re-saved by official pcbnew so the committed file is canonical
KiCad 9.0.2 output (and its ``.kicad_pro`` is the one KiCad writes).

    /usr/bin/python3 crates/kicad-python/tests/fixtures/generate_fixtures.py

Fixtures:

* ``fab_basic`` — 4-layer board, nonzero aux origin, top/bottom footprints
  at 0/90/180/270/37 degrees, asymmetric pads, courtyard/body offset from
  pad bounds, a padless footprint, THT + slotted + NPTH holes, DNP /
  exclusion combinations, duplicate designators, supplier-field precedence,
  origin/rotation/position/layer overrides, Unicode and CSV quoting, User.1
  (V-cut) and User.2 (alternative outline) graphics, tracks, vias and
  *filled* zones, project text variables.
* ``fab_stale_zones`` — the same board with every zone unfilled, for
  ``--autoFill`` (a refill must recreate the copper).
* ``fab_bad_override`` — a board whose "FT Rotation Offset" is not a number
  (the plugin must log a failure).
"""

import json
import os
import shutil
import sys
import tempfile
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
NS = uuid.UUID("6f1d8a52-3a4e-4a53-9d7a-5f0b7c3e2a10")


def uid(*parts):
    return str(uuid.uuid5(NS, "/".join(str(p) for p in parts)))


def q(s):
    return '"' + str(s).replace("\\", "\\\\").replace('"', '\\"') + '"'


def fmt(v):
    s = f"{v:.6f}".rstrip("0").rstrip(".")
    return "0" if s in ("-0", "") else s


LAYERS = """	(layers
		(0 "F.Cu" signal)
		(4 "In1.Cu" signal)
		(6 "In2.Cu" signal)
		(2 "B.Cu" signal)
		(9 "F.Adhes" user "F.Adhesive")
		(11 "B.Adhes" user "B.Adhesive")
		(13 "F.Paste" user)
		(15 "B.Paste" user)
		(5 "F.SilkS" user "F.Silkscreen")
		(7 "B.SilkS" user "B.Silkscreen")
		(1 "F.Mask" user)
		(3 "B.Mask" user)
		(17 "Dwgs.User" user "User.Drawings")
		(19 "Cmts.User" user "User.Comments")
		(21 "Eco1.User" user "User.Eco1")
		(23 "Eco2.User" user "User.Eco2")
		(25 "Edge.Cuts" user)
		(27 "Margin" user)
		(31 "F.CrtYd" user "F.Courtyard")
		(29 "B.CrtYd" user "B.Courtyard")
		(35 "F.Fab" user)
		(33 "B.Fab" user)
		(39 "User.1" user "V-Cut")
		(41 "User.2" user)
	)"""

NETS = ["", "GND", "+3V3", "SIG_A", "SIG_B", "VBUS"]


def net_id(name):
    return NETS.index(name)


class Pad:
    def __init__(self, num, kind, shape, x, y, w, h, rot=0.0, drill=None, oval_drill=None,
                 net=None, layers=None, rratio=None):
        self.num, self.kind, self.shape = num, kind, shape
        self.x, self.y, self.w, self.h, self.rot = x, y, w, h, rot
        self.drill, self.oval_drill, self.net = drill, oval_drill, net
        self.layers, self.rratio = layers, rratio

    def sexpr(self, fp_rot, side, key):
        if self.layers is not None:
            layers = self.layers
        elif self.kind == "smd":
            layers = ["F.Cu", "F.Mask", "F.Paste"] if side == "F" else ["B.Cu", "B.Mask", "B.Paste"]
        else:
            layers = ["*.Cu", "*.Mask"]
        out = f'(pad {q(self.num)} {self.kind} {self.shape} (at {fmt(self.x)} {fmt(self.y)} {fmt(fp_rot + self.rot)}) (size {fmt(self.w)} {fmt(self.h)})'
        if self.oval_drill:
            out += f" (drill oval {fmt(self.oval_drill[0])} {fmt(self.oval_drill[1])})"
        elif self.drill:
            out += f" (drill {fmt(self.drill)})"
        out += " (layers " + " ".join(q(l) for l in layers) + ")"
        if self.rratio is not None:
            out += f" (roundrect_rratio {self.rratio})"
        if self.net:
            out += f" (net {net_id(self.net)} {q(self.net)})"
        out += f" (uuid {q(uid(key, 'pad', self.num, self.x, self.y))}))"
        return out


def two_pad_smd(pitch, w, h, net1="GND", net2="SIG_A"):
    return [Pad("1", "smd", "roundrect", -pitch / 2, 0, w, h, net=net1, rratio=0.25),
            Pad("2", "smd", "roundrect", pitch / 2, 0, w, h, net=net2, rratio=0.25)]


class Fp:
    def __init__(self, ref, fpid, side, x, y, rot, value, attrs=("smd",), fields=None, pads=None,
                 courtyard=None, silk=None, edge=None):
        self.ref, self.fpid, self.side = ref, fpid, side
        self.x, self.y, self.rot, self.value = x, y, rot, value
        self.attrs = list(attrs)
        self.fields = fields or []
        self.pads = pads if pads is not None else []
        self.courtyard = courtyard  # (x1, y1, x2, y2) local
        self.silk = silk
        self.edge = edge
        self.key = f"{ref}@{x},{y}"

    def text_layer(self, kind):
        side = self.side
        return {"silk": f"{side}.SilkS", "fab": f"{side}.Fab"}[kind]

    def prop(self, name, value, layer, hide, dy):
        mirror = " (justify mirror)" if self.side == "B" else ""
        hide_s = " (hide yes)" if hide else ""
        return (f'(property {q(name)} {q(value)} (at 0 {fmt(dy)} {fmt(self.rot)}) (layer {q(layer)}){hide_s} '
                f'(uuid {q(uid(self.key, "prop", name))}) (effects (font (size 1 1) (thickness 0.15)){mirror}))')

    def sexpr(self):
        lines = [f"(footprint {q(self.fpid)}",
                 f"(layer {q(self.side + '.Cu')})",
                 f"(uuid {q(uid(self.key, 'fp'))})",
                 f"(at {fmt(self.x)} {fmt(self.y)} {fmt(self.rot)})"]
        lines.append(self.prop("Reference", self.ref, self.text_layer("silk"), False, -2))
        lines.append(self.prop("Value", self.value, self.text_layer("fab"), False, 2))
        lines.append(self.prop("Datasheet", "", self.text_layer("fab"), True, 0))
        lines.append(self.prop("Description", "", self.text_layer("fab"), True, 0))
        for name, value in self.fields:
            lines.append(self.prop(name, value, self.text_layer("fab"), True, 0))
        if self.attrs:
            lines.append("(attr " + " ".join(self.attrs) + ")")
        if self.courtyard:
            x1, y1, x2, y2 = self.courtyard
            lines.append(f'(fp_rect (start {fmt(x1)} {fmt(y1)}) (end {fmt(x2)} {fmt(y2)}) (stroke (width 0.05) (type solid)) '
                         f'(fill no) (layer {q(self.side + ".CrtYd")}) (uuid {q(uid(self.key, "crtyd"))}))')
        if self.silk:
            x1, y1, x2, y2 = self.silk
            lines.append(f'(fp_line (start {fmt(x1)} {fmt(y1)}) (end {fmt(x2)} {fmt(y2)}) (stroke (width 0.12) (type solid)) '
                         f'(layer {q(self.side + ".SilkS")}) (uuid {q(uid(self.key, "silk"))}))')
        if self.edge:
            cx, cy, r = self.edge
            lines.append(f'(fp_circle (center {fmt(cx)} {fmt(cy)}) (end {fmt(cx + r)} {fmt(cy)}) (stroke (width 0.1) (type solid)) '
                         f'(fill no) (layer "Edge.Cuts") (uuid {q(uid(self.key, "edge"))}))')
        for p in self.pads:
            lines.append(p.sexpr(self.rot, self.side, self.key))
        return "\t" + "\n\t\t".join(lines) + "\n\t)"


def soic8(w_net="SIG_B"):
    pads = []
    for i in range(4):
        pads.append(Pad(str(i + 1), "smd", "roundrect", -2.475, -1.905 + i * 1.27, 1.95, 0.6, net=w_net if i == 1 else "GND", rratio=0.25))
        pads.append(Pad(str(8 - i), "smd", "roundrect", 2.475, -1.905 + i * 1.27, 1.95, 0.6, net="+3V3", rratio=0.25))
    return pads


def sot23_5():
    # Asymmetric: three pads on the bottom row, two on the top row.
    return [Pad("1", "smd", "roundrect", -0.95, 1.1, 0.6, 1.1, net="VBUS", rratio=0.25),
            Pad("2", "smd", "roundrect", 0, 1.1, 0.6, 1.1, net="GND", rratio=0.25),
            Pad("3", "smd", "roundrect", 0.95, 1.1, 0.6, 1.1, net="VBUS", rratio=0.25),
            Pad("4", "smd", "roundrect", 0.95, -1.1, 0.6, 1.1, net="SIG_A", rratio=0.25),
            Pad("5", "smd", "roundrect", -0.95, -1.1, 0.6, 1.1, net="+3V3", rratio=0.25)]


def footprints():
    fps = []
    # Resistors on top at the five test angles (same part → one BOM row).
    for i, rot in enumerate([0, 90, 180, 270, 37]):
        fps.append(Fp(f"R{i + 1}", "Resistor_SMD:R_0402_1005Metric", "F", 106 + i * 5, 106, rot, "10k",
                      fields=[("LCSC", "C25744")], pads=two_pad_smd(1.02, 0.54, 0.64),
                      courtyard=(-0.93, -0.47, 0.93, 0.47)))
    # Capacitors on the bottom at the same angles.
    for i, rot in enumerate([0, 90, 180, 270, 37]):
        fps.append(Fp(f"C{i + 1}", "Capacitor_SMD:C_0603_1608Metric", "B", 106 + i * 5, 112, rot, "100nF",
                      fields=[("LCSC Part #", "C14663")], pads=two_pad_smd(1.55, 0.9, 0.95, "GND", "+3V3"),
                      courtyard=(-1.48, -0.73, 1.48, 0.73)))
    # Asymmetric SOT-23-5 (rule "^SOT-23" 180) top 0 and bottom 90.
    fps.append(Fp("U1", "Package_TO_SOT_SMD:SOT-23-5", "F", 110, 120, 0, "AP2112K-3.3",
                  fields=[("JLCPCB Part", "C51118")], pads=sot23_5(), courtyard=(-2.05, -1.8, 2.05, 1.8)))
    fps.append(Fp("U4", "Package_TO_SOT_SMD:SOT-23-5", "B", 116, 120, 90, "AP2112K-3.3",
                  fields=[("JLCPCB Part", "C51118")], pads=sot23_5(), courtyard=(-2.05, -1.8, 2.05, 1.8)))
    # SOIC-8 with an off-centre courtyard/body; Center origin at 37 degrees
    # (duplicate + rotate path), rule "^SOIC-" (first match) 270.
    fps.append(Fp("U2", "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm", "F", 125, 121, 37, "LM358",
                  fields=[("FT Origin", "Center"), ("LCSC", "C7950")], pads=soic8(),
                  courtyard=(-3.7, -2.7, 4.5, 3.1), silk=(-1.0, -2.6, 2.5, -2.6)))
    # Bottom SOIC-8 at 123 degrees with manual rotation + position offsets.
    extra = soic8()
    extra.append(Pad("9", "smd", "rect", 0.4, 0.3, 2.4, 3.1, net="GND"))  # exposed pad off-centre
    fps.append(Fp("U3", "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm", "B", 135, 121, 123, "LM358",
                  fields=[("FT Origin", " center "), ("FT Rotation Offset", "90"),
                          ("FT Position Offset", "0.1,-0.2"), ("LCSC", "C7950")],
                  pads=extra, courtyard=(-3.7, -2.7, 3.7, 2.7)))
    # VSSOP-8_ rule appears twice (180 then 270): the first match must win.
    fps.append(Fp("U5", "Package_SO:VSSOP-8_2.3x2mm_P0.5mm", "F", 145, 121, 0, "TMP117",
                  fields=[("LCSC", "C1352")],
                  pads=[Pad(str(i + 1), "smd", "rect", -1.0 if i < 4 else 1.0, -0.75 + (i % 4) * 0.5, 0.6, 0.25, net="SIG_B") for i in range(8)]))
    # Name matches no rule, library nickname does ("^SOT-23" → 180).
    fps.append(Fp("Q1", "SOT-23-Parts:MyMosfet", "F", 150, 106, 90, "AO3400A",
                  fields=[("LCSC", "C20917")],
                  pads=[Pad("1", "smd", "rect", -0.95, 1.0, 0.6, 1.0, net="GND"),
                        Pad("2", "smd", "rect", 0.95, 1.0, 0.6, 1.0, net="SIG_A"),
                        Pad("3", "smd", "rect", 0, -1.0, 0.6, 1.0, net="VBUS")]))
    # THT header (Center origin by default), rotated 90.
    fps.append(Fp("J1", "Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Vertical", "F", 108, 135, 90, "Conn_01x04",
                  attrs=("through_hole",), fields=[("LCSC", "C2337")],
                  pads=[Pad("1", "thru_hole", "rect", 0, 0, 1.7, 1.7, drill=1.0, net="VBUS")] +
                       [Pad(str(i + 1), "thru_hole", "oval", 0, i * 2.54, 1.7, 1.7, drill=1.0, net=["GND", "SIG_A", "SIG_B"][i - 1]) for i in range(1, 4)],
                  courtyard=(-1.8, -1.8, 1.8, 9.4)))
    # USB-C style: SMD lands + plated oval slots + NPTH pegs (Anchor override).
    usb = [Pad(f"A{i}", "smd", "rect", -1.75 + i * 0.5, -3.3, 0.3, 1.1, net="VBUS" if i % 3 == 0 else "SIG_A") for i in range(8)]
    usb += [Pad("S1", "thru_hole", "oval", -4.32, -2.8, 1.0, 2.1, oval_drill=(0.6, 1.7), net="GND"),
            Pad("S1", "thru_hole", "oval", 4.32, -2.8, 1.0, 2.1, oval_drill=(0.6, 1.7), net="GND"),
            Pad("S1", "thru_hole", "oval", -4.32, 1.0, 1.0, 1.8, oval_drill=(0.6, 1.4), net="GND"),
            Pad("S1", "thru_hole", "oval", 4.32, 1.0, 1.0, 1.8, oval_drill=(0.6, 1.4), net="GND"),
            Pad("", "np_thru_hole", "circle", -2.89, -2.3, 0.65, 0.65, drill=0.65, layers=["*.Cu", "*.Mask"]),
            Pad("", "np_thru_hole", "circle", 2.89, -2.3, 0.65, 0.65, drill=0.65, layers=["*.Cu", "*.Mask"])]
    fps.append(Fp("J2", "Connector_USB:USB_C_Receptacle_GCT_USB4105-xx-A_16P_TopMnt_Horizontal", "F", 130, 141, 180, "USB_C",
                  fields=[("FT Origin", "anchor"), ("LCSC Part", "C2765186")], pads=usb))
    # Mounting holes: NPTH, excluded from BOM and position files (board_only).
    for i, (hx, hy) in enumerate([(103.5, 103.5), (156.5, 146.5)]):
        fps.append(Fp(f"H{i + 1}", "MountingHole:MountingHole_3.2mm_M3", "F", hx, hy, 0, "MountingHole",
                      attrs=("exclude_from_pos_files", "exclude_from_bom", "board_only"),
                      pads=[Pad("", "np_thru_hole", "circle", 0, 0, 3.2, 3.2, drill=3.2, layers=["*.Cu", "*.Mask"])]))
    # Padless footprint (no attributes → Center origin, falls back to anchor).
    fps.append(Fp("LOGO1", "Symbol:Padless_Logo", "F", 150, 135, 30, "LOGO", attrs=(),
                  fields=[("LCSC", "C0000")], silk=(-3, 0, 3, 0)))
    # DNP variants: attribute, "dnp" field, "DNP" value.
    fps.append(Fp("D1", "LED_SMD:LED_0603_1608Metric", "F", 120, 128, 180, "RED", attrs=("smd", "dnp"),
                  fields=[("LCSC", "C2286")], pads=two_pad_smd(1.575, 0.8, 0.95)))
    fps.append(Fp("D2", "LED_SMD:LED_0603_1608Metric", "F", 125, 128, 0, "GREEN",
                  fields=[("dnp", ""), ("LCSC", "C72043")], pads=two_pad_smd(1.575, 0.8, 0.95)))
    fps.append(Fp("D3", "LED_SMD:LED_0603_1608Metric", "F", 130, 128, 0, "dnp",
                  fields=[("LCSC", "C72041")], pads=two_pad_smd(1.575, 0.8, 0.95)))
    # Duplicate reference designators.
    fps.append(Fp("R10", "Resistor_SMD:R_0603_1608Metric", "F", 140, 128, 0, "1k",
                  fields=[("LCSC", "C21190")], pads=two_pad_smd(1.65, 0.8, 0.95)))
    fps.append(Fp("R10", "Resistor_SMD:R_0603_1608Metric", "F", 145, 128, 90, "1k",
                  fields=[("LCSC", "C21190")], pads=two_pad_smd(1.65, 0.8, 0.95)))
    # Exclusion combinations.
    fps.append(Fp("R11", "Resistor_SMD:R_0603_1608Metric", "F", 140, 133, 0, "2k2", attrs=("smd", "exclude_from_bom"),
                  fields=[("LCSC", "C4190")], pads=two_pad_smd(1.65, 0.8, 0.95)))
    fps.append(Fp("R12", "Resistor_SMD:R_0603_1608Metric", "F", 145, 133, 0, "2k2", attrs=("smd", "exclude_from_pos_files"),
                  fields=[("LCSC", "C4190")], pads=two_pad_smd(1.65, 0.8, 0.95)))
    # Supplier-field precedence, Unicode and CSV quoting.
    fps.append(Fp("R13", "Resistor_SMD:R_0603_1608Metric", "F", 140, 138, 0, "4.7kΩ",
                  fields=[("LCSC", ""), ("MPN", "RC0603FR-074K7L")], pads=two_pad_smd(1.65, 0.8, 0.95)))
    fps.append(Fp("R14", "Resistor_SMD:R_0603_1608Metric", "F", 145, 138, 0, 'x, "q"',
                  fields=[("JLCPCB Part #", "C23162"), ("LCSC", "C99999")], pads=two_pad_smd(1.65, 0.8, 0.95)))
    # Layer overrides: explicit "bottom" on a top part; blank override ignored.
    fps.append(Fp("R15", "Resistor_SMD:R_0603_1608Metric", "F", 140, 143, 45, "22R",
                  fields=[("Layer Override", "bottom"), ("LCSC", "C23345")], pads=two_pad_smd(1.65, 0.8, 0.95)))
    fps.append(Fp("R16", "Resistor_SMD:R_0603_1608Metric", "B", 145, 143, 0, "22R",
                  fields=[("FT Layer Override", ""), ("FT Rotation Offset", ""), ("LCSC", "C23345")],
                  pads=two_pad_smd(1.65, 0.8, 0.95)))
    # Coordinates near half-nanometre / 6-decimal boundaries.
    fps.append(Fp("R17", "Resistor_SMD:R_0402_1005Metric", "F", 112.3456785, 131.0000005, 12.5, "10k",
                  fields=[("LCSC", "C25744")], pads=two_pad_smd(1.02, 0.54, 0.64)))
    return fps


def tracks():
    out = []
    segs = [((106, 106), (111, 106), "GND", "F.Cu"), ((111, 106), (116, 106), "SIG_A", "F.Cu"),
            ((110, 120), (125, 121), "SIG_A", "In2.Cu"), ((108, 135), (130, 141), "VBUS", "B.Cu")]
    for i, ((x1, y1), (x2, y2), net, layer) in enumerate(segs):
        out.append(f'\t(segment (start {fmt(x1)} {fmt(y1)}) (end {fmt(x2)} {fmt(y2)}) (width 0.25) (layer {q(layer)}) '
                   f'(net {net_id(net)}) (uuid {q(uid("seg", i))}))')
    vias = [((118, 108), "GND"), ((122, 116), "+3V3"), ((133, 131), "SIG_B"), ((148, 112), "VBUS")]
    for i, ((x, y), net) in enumerate(vias):
        out.append(f'\t(via (at {fmt(x)} {fmt(y)}) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net {net_id(net)}) (uuid {q(uid("via", i))}))')
    return out


def zones():
    out = []
    specs = [("GND", "B.Cu", [(101, 101), (159, 101), (159, 149), (101, 149)], 0),
             ("+3V3", "In1.Cu", [(101, 101), (159, 101), (159, 149), (101, 149)], 0),
             ("GND", "F.Cu", [(135, 101), (159, 101), (159, 115), (135, 115)], 1)]
    for i, (net, layer, pts, prio) in enumerate(specs):
        pts_s = " ".join(f"(xy {fmt(x)} {fmt(y)})" for x, y in pts)
        out.append(f'\t(zone (net {net_id(net)}) (net_name {q(net)}) (layer {q(layer)}) (uuid {q(uid("zone", i))}) '
                   f'(hatch edge 0.5) (priority {prio}) (connect_pads (clearance 0.3)) (min_thickness 0.25) '
                   f'(filled_areas_thickness no) (fill yes (thermal_gap 0.4) (thermal_bridge_width 0.4)) '
                   f'(polygon (pts {pts_s})))')
    return out


def graphics():
    return [
        f'\t(gr_rect (start 100 100) (end 160 150) (stroke (width 0.1) (type default)) (fill no) (layer "Edge.Cuts") (uuid {q(uid("edge"))}))',
        f'\t(gr_line (start 130 100) (end 130 150) (stroke (width 0.1) (type default)) (layer "User.1") (uuid {q(uid("vcut"))}))',
        f'\t(gr_rect (start 99 99) (end 161 151) (stroke (width 0.1) (type default)) (fill no) (layer "User.2") (uuid {q(uid("alt-edge"))}))',
        f'\t(gr_text "${{TITLE}} rev ${{REVISION}}" (at 115 146 0) (layer "F.SilkS") (uuid {q(uid("silk-text"))}) (effects (font (size 1.5 1.5) (thickness 0.2))))',
        f'\t(gr_text "BACK" (at 145 146 0) (layer "B.SilkS") (uuid {q(uid("silk-text-b"))}) (effects (font (size 1.5 1.5) (thickness 0.2)) (justify mirror)))',
    ]


def board_text(fps, title="Fab Fixture ${VARIANT}", rev="B"):
    head = f"""(kicad_pcb
	(version 20241229)
	(generator "pcbnew")
	(generator_version "9.0")
	(general (thickness 1.6) (legacy_teardrops no))
	(paper "A4")
	(title_block (title {q(title)}) (date "2026-09-30") (rev {q(rev)}) (company "Acme ÅB") (comment 1 "fixture") (comment 9 "ninth"))
{LAYERS}
	(setup
		(pad_to_mask_clearance 0.05)
		(solder_mask_min_width 0.1)
		(allow_soldermask_bridges_in_footprints no)
		(aux_axis_origin 100 150)
		(grid_origin 100 150)
	)
"""
    nets = "\n".join(f"\t(net {i} {q(n)})" for i, n in enumerate(NETS))
    body = "\n".join(fp.sexpr() for fp in fps)
    return head + nets + "\n" + body + "\n" + "\n".join(tracks() + zones() + graphics()) + "\n)\n"


def canonicalize(raw_text, out_dir, name, fill, text_vars):
    import pcbnew  # official KiCad 9.0.2

    os.makedirs(out_dir, exist_ok=True)
    tmp = tempfile.mkdtemp()
    raw_path = os.path.join(tmp, name + ".kicad_pcb")
    with open(raw_path, "w", encoding="utf-8") as f:
        f.write(raw_text)
    board = pcbnew.LoadBoard(raw_path)
    if board is None:
        raise SystemExit(f"official pcbnew could not load the generated {name}")
    if fill:
        pcbnew.ZONE_FILLER(board).Fill(board.Zones())
    out = os.path.join(out_dir, name + ".kicad_pcb")
    if not pcbnew.SaveBoard(out, board):
        raise SystemExit(f"SaveBoard failed for {name}")
    pro = os.path.join(out_dir, name + ".kicad_pro")
    with open(pro, encoding="utf-8") as f:
        doc = json.load(f)
    doc["text_variables"] = text_vars
    with open(pro, "w", encoding="utf-8") as f:
        json.dump(doc, f, indent=2, sort_keys=True)
        f.write("\n")
    for extra in os.listdir(out_dir):
        if extra.endswith((".kicad_prl", "-backups")) or extra == "fp-info-cache":
            p = os.path.join(out_dir, extra)
            shutil.rmtree(p) if os.path.isdir(p) else os.remove(p)
    shutil.rmtree(tmp)


def main():
    fps = footprints()
    tv = {"VARIANT": "proto"}
    canonicalize(board_text(fps), os.path.join(HERE, "fab_basic"), "fab_basic", True, tv)
    canonicalize(board_text(fps), os.path.join(HERE, "fab_stale_zones"), "fab_stale_zones", False, tv)
    bad = [fp for fp in fps if fp.ref in ("R1", "R2")]
    bad[1].fields = bad[1].fields + [("FT Rotation Offset", "ninety")]
    canonicalize(board_text(bad, title="Bad Override", rev="1"), os.path.join(HERE, "fab_bad_override"),
                 "fab_bad_override", True, {})
    print("fixtures written under", HERE)


if __name__ == "__main__":
    sys.exit(main())
