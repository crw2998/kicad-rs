"""KiCad 9.0.2 enum values exposed by the pcbnew Python API.

These are the numeric values of the C++ enums named in each section
(KiCad 9.0.2, layer_ids.h / footprint.h / plotter.h / plotprint_opts.h /
eda_angle.h / padstack.h). ``tests/test_constants_oracle.py`` checks every
value against the official KiCad 9.0.2 module in a separate interpreter.
"""

# --- PCB_LAYER_ID (layer_ids.h) ---
UNDEFINED_LAYER = -1
UNSELECTED_LAYER = -2
F_Cu = 0
F_Mask = 1
B_Cu = 2
B_Mask = 3
In1_Cu = 4
F_SilkS = 5
In2_Cu = 6
B_SilkS = 7
In3_Cu = 8
F_Adhes = 9
In4_Cu = 10
B_Adhes = 11
In5_Cu = 12
F_Paste = 13
In6_Cu = 14
B_Paste = 15
In7_Cu = 16
Dwgs_User = 17
In8_Cu = 18
Cmts_User = 19
In9_Cu = 20
Eco1_User = 21
In10_Cu = 22
Eco2_User = 23
In11_Cu = 24
Edge_Cuts = 25
In12_Cu = 26
Margin = 27
In13_Cu = 28
B_CrtYd = 29
In14_Cu = 30
F_CrtYd = 31
In15_Cu = 32
B_Fab = 33
In16_Cu = 34
F_Fab = 35
In17_Cu = 36
Rescue = 37
In18_Cu = 38
User_1 = 39
In19_Cu = 40
User_2 = 41
In20_Cu = 42
User_3 = 43
In21_Cu = 44
User_4 = 45
In22_Cu = 46
User_5 = 47
In23_Cu = 48
User_6 = 49
In24_Cu = 50
User_7 = 51
In25_Cu = 52
User_8 = 53
In26_Cu = 54
User_9 = 55
In27_Cu = 56
User_10 = 57
In28_Cu = 58
User_11 = 59
In29_Cu = 60
User_12 = 61
In30_Cu = 62
User_13 = 63
User_14 = 65
User_15 = 67
User_16 = 69
User_17 = 71
User_18 = 73
User_19 = 75
User_20 = 77
User_21 = 79
User_22 = 81
User_23 = 83
User_24 = 85
User_25 = 87
User_26 = 89
User_27 = 91
User_28 = 93
User_29 = 95
User_30 = 97
User_31 = 99
User_32 = 101
User_33 = 103
User_34 = 105
User_35 = 107
User_36 = 109
User_37 = 111
User_38 = 113
User_39 = 115
User_40 = 117
User_41 = 119
User_42 = 121
User_43 = 123
User_44 = 125
User_45 = 127
PCB_LAYER_ID_COUNT = 128
PCBNEW_LAYER_ID_START = 0

# --- FOOTPRINT_ATTR_T (footprint.h) ---
FP_THROUGH_HOLE = 1
FP_SMD = 2
FP_EXCLUDE_FROM_POS_FILES = 4
FP_EXCLUDE_FROM_BOM = 8
FP_BOARD_ONLY = 16
FP_JUST_ADDED = 32
FP_ALLOW_SOLDERMASK_BRIDGES = 64
FP_ALLOW_MISSING_COURTYARD = 128
FP_DNP = 256

# --- PLOT_FORMAT (plotter.h) ---
PLOT_FORMAT_UNDEFINED = -1
PLOT_FORMAT_FIRST_FORMAT = 0
PLOT_FORMAT_HPGL = 0
PLOT_FORMAT_GERBER = 1
PLOT_FORMAT_POST = 2
PLOT_FORMAT_DXF = 3
PLOT_FORMAT_PDF = 4
PLOT_FORMAT_SVG = 5
PLOT_FORMAT_LAST_FORMAT = 5

# --- DRILL_MARKS (plotprint_opts.h) ---
DRILL_MARKS_NO_DRILL_SHAPE = 0
DRILL_MARKS_SMALL_DRILL_SHAPE = 1
DRILL_MARKS_FULL_DRILL_SHAPE = 2

# --- EDA_ANGLE_T (eda_angle.h) ---
TENTHS_OF_A_DEGREE_T = 0
DEGREES_T = 1
RADIANS_T = 2

# --- PAD_ATTRIB / PAD_DRILL_SHAPE (padstack.h) ---
PAD_ATTRIB_PTH = 0
PAD_ATTRIB_SMD = 1
PAD_ATTRIB_CONN = 2
PAD_ATTRIB_NPTH = 3
PAD_DRILL_SHAPE_UNDEFINED = 0
PAD_DRILL_SHAPE_CIRCLE = 1
PAD_DRILL_SHAPE_OBLONG = 2
