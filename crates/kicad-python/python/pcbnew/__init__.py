"""pcbnew — KiCad 9 pcbnew Python API compatibility layer backed by kicad-rs.

This package implements a *targeted* subset of KiCad 9.0's SWIG ``pcbnew``
module on top of the kicad-rs Rust board model, plotter, drill/map writers,
IPC-D-356 writer and zone filler (the native ``pcbnew._pcbnew_rs`` module).
It never imports KiCad's own ``_pcbnew`` extension and never runs
``kicad-cli``.

* ``__backend__ == 'kicad-rs'`` identifies this implementation.
* ``GetBuildVersion()`` reports ``9.0.2+kicad-rs.<crate version>``: the
  numeric prefix selects the KiCad 9 code paths in version-sniffing plugins.
* ``__kicad_rs_version__`` / ``__kicad_rs_revision__`` name the Rust build.

Anything not implemented is *absent* (``AttributeError``) rather than a
silent stub; see COMPATIBILITY.md for the supported surface.
"""

from __future__ import annotations

import math as _math
import threading as _threading

from . import _pcbnew_rs as _rs
from ._constants import *  # noqa: F401,F403  (KiCad 9.0.2 enum values)
from . import _constants as _c

__backend__ = "kicad-rs"
__kicad_compat_version__ = _rs.compat_version()
__kicad_rs_version__ = _rs.rust_version()
__kicad_rs_revision__ = _rs.rust_revision()


# ---------------------------------------------------------------------------
# Version / units
# ---------------------------------------------------------------------------

def GetBuildVersion():
    """``GetBuildVersion()`` — ``9.0.2+kicad-rs.<version>``."""
    return _rs.build_version()


def GetMajorMinorVersion():
    return ".".join(__kicad_compat_version__.split(".")[:2])


def GetMajorMinorPatchVersion():
    return __kicad_compat_version__


class EDA_IU_SCALE:
    """``EDA_IU_SCALE`` for pcbnew (1 IU = 1 nm)."""

    def __init__(self, iu_per_mm):
        self.IU_PER_MM = iu_per_mm
        self.IU_PER_MILS = iu_per_mm * 0.0254
        self.MM_PER_IU = 1.0 / iu_per_mm

    def mmToIU(self, mm):
        return _kiround(mm * self.IU_PER_MM)

    def MilsToIU(self, mils):
        return _kiround(mils * self.IU_PER_MILS)


pcbIUScale = EDA_IU_SCALE(1e6)


def _kiround(v):
    """``KiROUND`` (round half away from zero) to a Python int."""
    return int(v + 0.5) if v >= 0 else int(v - 0.5)


def FromMM(mm):
    if type(mm) in [int, float]:
        return int(float(mm) * float(pcbIUScale.IU_PER_MM))
    elif type(mm) in [VECTOR2I, VECTOR2L]:
        return tuple(map(FromMM, mm))
    else:
        raise TypeError("FromMM() expects int, float, VECTOR2I or VECTOR2L, instead got type " + str(type(mm)))


def ToMM(iu):
    if type(iu) in [int, float]:
        return float(iu) / float(pcbIUScale.IU_PER_MM)
    elif type(iu) in [VECTOR2I, VECTOR2L]:
        return tuple(map(ToMM, iu))
    else:
        raise TypeError("ToMM() expects int, float, VECTOR2I or VECTOR2L, instead got type " + str(type(iu)))


def FromMils(mils):
    if type(mils) in [int, float]:
        return int(float(mils) * float(pcbIUScale.IU_PER_MILS))
    elif type(mils) in [VECTOR2I, VECTOR2L]:
        return tuple(map(FromMils, mils))
    else:
        raise TypeError("FromMils() expects int, float, VECTOR2I or VECTOR2L, instead got type " + str(type(mils)))


def ToMils(iu):
    if type(iu) in [int, float]:
        return float(iu) / float(pcbIUScale.IU_PER_MILS)
    elif type(iu) in [VECTOR2I, VECTOR2L]:
        return tuple(map(ToMils, iu))
    else:
        raise TypeError("ToMils() expects int, float, VECTOR2I or VECTOR2L, instead got type " + str(type(iu)))


# ---------------------------------------------------------------------------
# Value types
# ---------------------------------------------------------------------------

_I32_MIN, _I32_MAX = -(2 ** 31), 2 ** 31 - 1
_I64_MIN, _I64_MAX = -(2 ** 63), 2 ** 63 - 1


def _check_range(v, lo, hi, what):
    if isinstance(v, bool) or not isinstance(v, int):
        if isinstance(v, float) and v.is_integer():
            v = int(v)
        else:
            raise TypeError(f"{what} coordinates must be integers, got {type(v).__name__}")
    if not lo <= v <= hi:
        raise OverflowError(f"{what} coordinate {v} out of range")
    return v


class _Vector2:
    _lo = _I32_MIN
    _hi = _I32_MAX

    __slots__ = ("x", "y")

    def __init__(self, *args):
        if len(args) == 0:
            x, y = 0, 0
        elif len(args) == 1:
            other = args[0]
            if isinstance(other, _Vector2):
                x, y = other.x, other.y
            else:
                x, y = other
        elif len(args) == 2:
            x, y = args
        else:
            raise TypeError(f"{type(self).__name__}() takes 0, 1 or 2 arguments")
        name = type(self).__name__
        object.__setattr__(self, "x", _check_range(x, self._lo, self._hi, name))
        object.__setattr__(self, "y", _check_range(y, self._lo, self._hi, name))

    def __setattr__(self, key, value):
        if key not in ("x", "y"):
            raise AttributeError(f"'{type(self).__name__}' object has no attribute '{key}'")
        object.__setattr__(self, key, _check_range(value, self._lo, self._hi, type(self).__name__))

    def Get(self):
        return (self.x, self.y)

    def Set(self, x, y):
        self.x = x
        self.y = y

    def __len__(self):
        return 2

    def __getitem__(self, index):
        return self.Get()[index]

    def __setitem__(self, index, value):
        if index == 0:
            self.x = value
        elif index == 1:
            self.y = value
        else:
            raise IndexError("index out of range")

    def __iter__(self):
        return iter(self.Get())

    def __eq__(self, other):
        if isinstance(other, _Vector2):
            return self.Get() == other.Get()
        return NotImplemented

    def __ne__(self, other):
        r = self.__eq__(other)
        return r if r is NotImplemented else not r

    def __hash__(self):
        return hash((type(self).__name__, self.x, self.y))

    def __add__(self, other):
        return type(self)(self.x + other[0], self.y + other[1])

    def __sub__(self, other):
        return type(self)(self.x - other[0], self.y - other[1])

    def __neg__(self):
        return type(self)(-self.x, -self.y)

    def __repr__(self):
        return f"{type(self).__name__}{self.Get()}"

    def __str__(self):
        return str(self.Get())

    def __reduce__(self):
        return (type(self), self.Get())


class VECTOR2I(_Vector2):
    """``VECTOR2I`` (32-bit integer vector), value semantics."""


class VECTOR2L(_Vector2):
    """``VECTOR2L`` (64-bit integer vector), value semantics."""
    _lo = _I64_MIN
    _hi = _I64_MAX


def _cdiv(a, b):
    """C++ integer division (truncation toward zero)."""
    q = abs(a) // abs(b)
    return q if (a >= 0) == (b >= 0) else -q


class BOX2I:
    """``BOX2I`` (``BOX2<VECTOR2I>``), a detached value: ``Merge`` only
    changes this box. Mirrors KiCad 9.0.2 ``box2.h`` including the
    ``m_init`` flag of a default-constructed box."""

    def __init__(self, *args):
        if len(args) == 0:
            self._pos = [0, 0]
            self._size = [0, 0]
            self._init = False
            return
        pos = args[0]
        size = args[1] if len(args) > 1 else (0, 0)
        self._pos = [_check_range(pos[0], _I32_MIN, _I32_MAX, "BOX2I"),
                     _check_range(pos[1], _I32_MIN, _I32_MAX, "BOX2I")]
        self._size = [_check_range(size[0], _I64_MIN, _I64_MAX, "BOX2I"),
                      _check_range(size[1], _I64_MIN, _I64_MAX, "BOX2I")]
        self._init = True
        self.Normalize()

    @staticmethod
    def ByCorners(c1, c2):
        return BOX2I(VECTOR2I(c1), VECTOR2L(c2[0] - c1[0], c2[1] - c1[1]))

    def _copy(self):
        b = BOX2I()
        b._pos = list(self._pos)
        b._size = list(self._size)
        b._init = self._init
        return b

    def Normalize(self):
        if self._size[1] < 0:
            self._size[1] = -self._size[1]
            self._pos[1] = self._pos[1] - self._size[1]
        if self._size[0] < 0:
            self._size[0] = -self._size[0]
            self._pos[0] = self._pos[0] - self._size[0]
        return self

    def GetX(self):
        return self._pos[0]

    def GetY(self):
        return self._pos[1]

    def GetWidth(self):
        return self._size[0]

    def GetHeight(self):
        return self._size[1]

    def GetPosition(self):
        return VECTOR2I(*self._pos)

    GetOrigin = GetPosition

    def GetSize(self):
        return VECTOR2L(*self._size)

    def GetEnd(self):
        return VECTOR2I(self._pos[0] + self._size[0], self._pos[1] + self._size[1])

    def GetRight(self):
        return self._pos[0] + self._size[0]

    def GetBottom(self):
        return self._pos[1] + self._size[1]

    def GetLeft(self):
        return self._pos[0]

    def GetTop(self):
        return self._pos[1]

    def Centre(self):
        return VECTOR2I(self._pos[0] + _cdiv(self._size[0], 2), self._pos[1] + _cdiv(self._size[1], 2))

    GetCenter = Centre

    def SetOrigin(self, *args):
        p = args[0] if len(args) == 1 else args
        self._pos = [p[0], p[1]]
        self._init = True

    SetPosition = SetOrigin

    def SetSize(self, *args):
        s = args[0] if len(args) == 1 else args
        self._size = [s[0], s[1]]
        self._init = True

    def SetEnd(self, *args):
        e = args[0] if len(args) == 1 else args
        self.SetSize(e[0] - self._pos[0], e[1] - self._pos[1])

    def Offset(self, *args):
        d = args[0] if len(args) == 1 else args
        self._pos[0] += d[0]
        self._pos[1] += d[1]

    def Move(self, d):
        self.Offset(d)

    def Contains(self, *args):
        if len(args) == 1 and isinstance(args[0], BOX2I):
            other = args[0]
            return self.Contains(other.GetPosition()) and self.Contains(other.GetEnd())
        p = args[0] if len(args) == 1 else args
        rel_x = p[0] - self._pos[0]
        rel_y = p[1] - self._pos[1]
        size_x, size_y = self._size
        if size_x < 0:
            size_x = -size_x
            rel_x += size_x
        if size_y < 0:
            size_y = -size_y
            rel_y += size_y
        return 0 <= rel_x <= size_x and 0 <= rel_y <= size_y

    def Inflate(self, dx, dy=None):
        if dy is None:
            dy = dx
        self._pos[0] -= dx
        self._pos[1] -= dy
        self._size[0] += 2 * dx
        self._size[1] += 2 * dy
        return self

    def Merge(self, other):
        """``BOX2::Merge`` for a box or a point (box2.h:658, 9.0.2)."""
        if isinstance(other, BOX2I):
            if not self._init:
                if other._init:
                    self._pos = list(other._pos)
                    self._size = list(other._size)
                    self._init = True
                return self
            self.Normalize()
            rect = other._copy().Normalize()
            end = [self._pos[0] + self._size[0], self._pos[1] + self._size[1]]
            rect_end = [rect._pos[0] + rect._size[0], rect._pos[1] + rect._size[1]]
            self._pos[0] = min(self._pos[0], rect._pos[0])
            self._pos[1] = min(self._pos[1], rect._pos[1])
            end[0] = max(end[0], rect_end[0])
            end[1] = max(end[1], rect_end[1])
            self.SetEnd(end)
            return self
        p = other
        if not self._init:
            self._pos = [p[0], p[1]]
            self._size = [0, 0]
            self._init = True
            return self
        self.Normalize()
        end = [self._pos[0] + self._size[0], self._pos[1] + self._size[1]]
        self._pos[0] = min(self._pos[0], p[0])
        self._pos[1] = min(self._pos[1], p[1])
        end[0] = max(end[0], p[0])
        end[1] = max(end[1], p[1])
        self.SetEnd(end)
        return self

    def GetArea(self):
        return self._size[0] * self._size[1]

    def __eq__(self, other):
        if isinstance(other, BOX2I):
            return self._pos == other._pos and self._size == other._size
        return NotImplemented

    def __repr__(self):
        return f"BOX2I({tuple(self._pos)}, {tuple(self._size)})"


class EDA_ANGLE:
    """``EDA_ANGLE`` — a double number of degrees (eda_angle.h, 9.0.2)."""

    __slots__ = ("_deg",)

    def __init__(self, value=0.0, unit=None):
        if isinstance(value, EDA_ANGLE):
            self._deg = value._deg
            return
        if isinstance(value, _Vector2) or (isinstance(value, tuple) and unit is None and len(value) == 2):
            x, y = value[0], value[1]
            self._deg = _vector_angle_degrees(x, y)
            return
        if unit is None:
            raise TypeError("EDA_ANGLE(value, unit): the unit (DEGREES_T, RADIANS_T, TENTHS_OF_A_DEGREE_T) is required")
        value = float(value)
        if unit == _c.DEGREES_T:
            self._deg = value
        elif unit == _c.RADIANS_T:
            self._deg = value / (_math.pi / 180.0)
        elif unit == _c.TENTHS_OF_A_DEGREE_T:
            self._deg = value / 10.0
        else:
            raise ValueError(f"invalid EDA_ANGLE_T {unit}")

    def AsDegrees(self):
        return self._deg

    def AsTenthsOfADegree(self):
        return _kiround(self._deg * 10.0)

    def AsRadians(self):
        return self._deg * (_math.pi / 180.0)

    def Normalize(self):
        while self._deg < -0.0:
            self._deg += 360.0
        while self._deg >= 360.0:
            self._deg -= 360.0
        return self

    def Normalize180(self):
        while self._deg <= -180.0:
            self._deg += 360.0
        while self._deg > 180.0:
            self._deg -= 360.0
        return self

    def Normalized(self):
        return EDA_ANGLE(self._deg, _c.DEGREES_T).Normalize()

    def IsZero(self):
        return self._deg == 0.0

    def IsCardinal(self):
        test = self._deg
        while test < 0.0:
            test += 90.0
        while test >= 90.0:
            test -= 90.0
        return test == 0.0

    def Sin(self):
        return _math.sin(self.AsRadians())

    def Cos(self):
        return _math.cos(self.AsRadians())

    def __add__(self, other):
        return EDA_ANGLE(self._deg + other._deg, _c.DEGREES_T)

    def __sub__(self, other):
        return EDA_ANGLE(self._deg - other._deg, _c.DEGREES_T)

    def __neg__(self):
        return EDA_ANGLE(-self._deg, _c.DEGREES_T)

    def __eq__(self, other):
        if isinstance(other, EDA_ANGLE):
            return self._deg == other._deg
        return NotImplemented

    def __lt__(self, other):
        return self._deg < other._deg

    def __le__(self, other):
        return self._deg <= other._deg

    def __gt__(self, other):
        return self._deg > other._deg

    def __ge__(self, other):
        return self._deg >= other._deg

    def __hash__(self):
        return hash(self._deg)

    def __repr__(self):
        return f"EDA_ANGLE({self._deg!r}, DEGREES_T)"


def _vector_angle_degrees(x, y):
    # EDA_ANGLE( const VECTOR2D& ) (eda_angle.h:72, 9.0.2).
    x, y = float(x), float(y)
    if x == 0.0 and y == 0.0:
        return 0.0
    if y == 0.0:
        return 0.0 if x >= 0 else -180.0
    if x == 0.0:
        return 90.0 if y >= 0.0 else -90.0
    if x == y:
        return 45.0 if x >= 0.0 else -180.0 + 45.0
    if x == -y:
        return -45.0 if x >= 0.0 else 180.0 - 45.0
    return _math.atan2(y, x) / (_math.pi / 180.0)


ANGLE_0 = EDA_ANGLE(0, _c.DEGREES_T)
ANGLE_45 = EDA_ANGLE(45, _c.DEGREES_T)
ANGLE_90 = EDA_ANGLE(90, _c.DEGREES_T)
ANGLE_135 = EDA_ANGLE(135, _c.DEGREES_T)
ANGLE_180 = EDA_ANGLE(180, _c.DEGREES_T)
ANGLE_270 = EDA_ANGLE(270, _c.DEGREES_T)
ANGLE_360 = EDA_ANGLE(360, _c.DEGREES_T)
ANGLE_HORIZONTAL = EDA_ANGLE(0, _c.DEGREES_T)
ANGLE_VERTICAL = EDA_ANGLE(90, _c.DEGREES_T)


class LSEQ(list):
    """``LSEQ`` (``std::vector<PCB_LAYER_ID>``)."""

    def push_back(self, layer):
        self.append(int(layer))

    def size(self):
        return len(self)

    def empty(self):
        return len(self) == 0

    def front(self):
        return self[0]

    def back(self):
        return self[-1]


class LSET:
    """``LSET`` — a layer set (subset of the C++ API)."""

    def __init__(self, layers=()):
        self._layers = set(int(l) for l in layers)

    def Contains(self, layer):
        return int(layer) in self._layers

    def Seq(self):
        return LSEQ(sorted(self._layers))

    def CuStack(self):
        cu = [l for l in self._layers if l == _c.F_Cu or l == _c.B_Cu or (l >= _c.In1_Cu and l % 2 == 0)]
        inner = sorted(l for l in cu if l not in (_c.F_Cu, _c.B_Cu))
        seq = ([_c.F_Cu] if _c.F_Cu in cu else []) + inner + ([_c.B_Cu] if _c.B_Cu in cu else [])
        return LSEQ(seq)

    def count(self):
        return len(self._layers)

    def size(self):
        return _c.PCB_LAYER_ID_COUNT

    def set(self, layer, value=True):
        if value:
            self._layers.add(int(layer))
        else:
            self._layers.discard(int(layer))
        return self

    def reset(self, layer):
        self._layers.discard(int(layer))
        return self

    def __contains__(self, layer):
        return self.Contains(layer)

    def __iter__(self):
        return iter(sorted(self._layers))

    def __len__(self):
        return len(self._layers)

    def __eq__(self, other):
        return isinstance(other, LSET) and self._layers == other._layers


class UTF8(str):
    """``UTF8`` strings are returned as Python ``str``."""


class LIB_ID:
    """``LIB_ID`` value (nickname + item name). KiCad 9 has no
    ``GetFootprintName``; use ``GetLibItemName``."""

    def __init__(self, lib_nickname="", item_name=""):
        self._lib = str(lib_nickname)
        self._item = str(item_name)

    def GetLibNickname(self):
        return UTF8(self._lib)

    def GetLibItemName(self):
        return UTF8(self._item)

    def GetUniStringLibId(self):
        return self.Format()

    def Format(self):
        return UTF8(f"{self._lib}:{self._item}" if self._lib else self._item)

    def GetUniStringLibItemName(self):
        return self._item

    def GetUniStringLibNickname(self):
        return self._lib

    def SetLibNickname(self, name):
        self._lib = str(name)
        return -1

    def SetLibItemName(self, name):
        self._item = str(name)
        return -1

    def IsValid(self):
        return bool(self._item)

    def empty(self):
        return not self._lib and not self._item

    def __eq__(self, other):
        return isinstance(other, LIB_ID) and (self._lib, self._item) == (other._lib, other._item)

    def __repr__(self):
        return f"LIB_ID({self._lib!r}, {self._item!r})"


# ---------------------------------------------------------------------------
# Board items
# ---------------------------------------------------------------------------

class _Handle:
    """Common identity semantics for wrappers of Rust-owned items: two
    wrappers compare equal when they refer to the same item."""

    __slots__ = ("_r", "__dict__")

    def __eq__(self, other):
        if isinstance(other, _Handle) and type(other._r) is type(self._r):
            return self._r.identity() == other._r.identity()
        return NotImplemented

    def __ne__(self, other):
        r = self.__eq__(other)
        return r if r is NotImplemented else not r

    def __hash__(self):
        return hash((type(self._r).__name__, self._r.identity()))


class EDA_ITEM(_Handle):
    pass


class BOARD_ITEM(EDA_ITEM):
    def Cast(self):
        """Downcast to the concrete wrapper (already concrete here)."""
        return self


def Cast_to_FOOTPRINT(item):
    if isinstance(item, FOOTPRINT):
        return item
    raise TypeError(f"Cast_to_FOOTPRINT(): not a FOOTPRINT ({type(item).__name__})")


def Cast_to_PAD(item):
    if isinstance(item, PAD):
        return item
    raise TypeError(f"Cast_to_PAD(): not a PAD ({type(item).__name__})")


def Cast_to_ZONE(item):
    if isinstance(item, ZONE):
        return item
    raise TypeError(f"Cast_to_ZONE(): not a ZONE ({type(item).__name__})")


def Cast_to_BOARD(item):
    if isinstance(item, BOARD):
        return item
    raise TypeError(f"Cast_to_BOARD(): not a BOARD ({type(item).__name__})")


class PCB_FIELD(BOARD_ITEM):
    def __init__(self, native):
        self._r = native

    def GetText(self):
        return self._r.text()

    def SetText(self, text):
        self._r.set_text(str(text))

    def GetName(self, aUseDefaultName=True):
        return self._r.name()

    def GetCanonicalName(self):
        return self._r.canonical_name()

    def IsVisible(self):
        return self._r.is_visible()

    def IsMandatory(self):
        return self._r.is_mandatory()

    def GetLayer(self):
        return self._r.layer()

    def GetParentFootprint(self):
        return FOOTPRINT._wrap(self._r.parent_footprint())

    GetParent = GetParentFootprint

    def __repr__(self):
        return f"<pcbnew.PCB_FIELD {self._r.name()!r}={self._r.text()!r}>"


class PAD(BOARD_ITEM):
    def __init__(self, native):
        self._r = native

    def GetNumber(self):
        return self._r.number()

    def GetPosition(self):
        return VECTOR2I(*self._r.position())

    def GetOrientation(self):
        return EDA_ANGLE(self._r.orientation_degrees(), _c.DEGREES_T)

    def GetOrientationDegrees(self):
        return self._r.orientation_degrees()

    def GetBoundingBox(self):
        x, y, w, h = self._r.bounding_box()
        return BOX2I(VECTOR2I(x, y), VECTOR2L(w, h))

    def GetAttribute(self):
        return self._r.attribute()

    def GetDrillSize(self):
        return VECTOR2I(*self._r.drill_size())

    def GetDrillShape(self):
        return self._r.drill_shape()

    def GetNetCode(self):
        return self._r.net_code()

    def GetLayerSet(self):
        return LSET(self._r.layers())

    def GetParentFootprint(self):
        return FOOTPRINT._wrap(self._r.parent_footprint())

    GetParent = GetParentFootprint

    def __repr__(self):
        return f"<pcbnew.PAD {self._r.number()!r} at {self._r.position()}>"


class FOOTPRINT(BOARD_ITEM):
    """``FOOTPRINT``. Wrappers keep their item alive through the owning
    ``BOARD`` state; a removed footprint raises ``ReferenceError``."""

    def __init__(self, *args):
        raise TypeError("creating FOOTPRINTs from Python is not supported by the kicad-rs backend; "
                        "use board.GetFootprints() or FOOTPRINT.Duplicate()")

    @classmethod
    def _wrap(cls, native):
        obj = object.__new__(cls)
        obj._r = native
        return obj

    # identity / ownership
    def GetBoard(self):
        b = self._r.board()
        return BOARD._wrap(b) if b is not None else None

    GetParent = GetBoard

    def Duplicate(self, *args):
        """``Duplicate()`` — independent copy (fresh KIIDs, not in the
        board's footprint list). Accepts KiCad 10's ``Duplicate(False)``."""
        return FOOTPRINT._wrap(self._r.duplicate())

    # text fields
    def GetReference(self):
        return self._r.reference()

    def SetReference(self, text):
        self._r.set_reference(str(text))

    def GetValue(self):
        return self._r.value()

    def SetValue(self, text):
        self._r.set_value(str(text))

    def Reference(self):
        return self.GetFieldByName("Reference")

    def Value(self):
        return self.GetFieldByName("Value")

    def HasFieldByName(self, name):
        return self._r.has_field_by_name(str(name))

    def GetFieldByName(self, name):
        f = self._r.field_by_name(str(name))
        return PCB_FIELD(f) if f is not None else None

    def GetFieldText(self, name):
        return self._r.field_text(str(name))

    def GetFields(self, aVisibleOnly=False):
        fields = [PCB_FIELD(f) for f in self._r.fields()]
        if aVisibleOnly:
            fields = [f for f in fields if f.IsVisible()]
        return fields

    def GetFieldsText(self):
        return {f.GetName(): f.GetText() for f in self.GetFields()}

    # library id
    def GetFPID(self):
        lib, item = self._r.fpid()
        return LIB_ID(lib, item)

    def SetFPID(self, lib_id):
        self._r.set_fpid(lib_id._lib, lib_id._item)

    def GetFPIDAsString(self):
        return self.GetFPID().Format()

    # attributes (KiCad 9 FOOTPRINT_ATTR_T bits)
    def GetAttributes(self):
        return self._r.attributes()

    def SetAttributes(self, attrs):
        self._r.set_attributes(int(attrs))

    def IsDNP(self):
        return bool(self._r.attributes() & _c.FP_DNP)

    def IsExcludedFromBOM(self):
        return bool(self._r.attributes() & _c.FP_EXCLUDE_FROM_BOM)

    def IsExcludedFromPosFiles(self):
        return bool(self._r.attributes() & _c.FP_EXCLUDE_FROM_POS_FILES)

    def IsBoardOnly(self):
        return bool(self._r.attributes() & _c.FP_BOARD_ONLY)

    def _set_attr_bit(self, bit, on):
        a = self._r.attributes()
        self._r.set_attributes((a | bit) if on else (a & ~bit))

    def SetDNP(self, dnp=True):
        self._set_attr_bit(_c.FP_DNP, dnp)

    def SetExcludedFromBOM(self, exclude=True):
        self._set_attr_bit(_c.FP_EXCLUDE_FROM_BOM, exclude)

    def SetExcludedFromPosFiles(self, exclude=True):
        self._set_attr_bit(_c.FP_EXCLUDE_FROM_POS_FILES, exclude)

    # placement
    def GetLayer(self):
        return self._r.layer()

    def IsFlipped(self):
        return self._r.is_flipped()

    def GetPosition(self):
        return VECTOR2I(*self._r.position())

    def SetPosition(self, pos):
        self._r.set_position(int(pos[0]), int(pos[1]))

    def GetX(self):
        return self._r.position()[0]

    def GetY(self):
        return self._r.position()[1]

    def GetOrientation(self):
        return EDA_ANGLE(self._r.orientation_degrees(), _c.DEGREES_T)

    def GetOrientationDegrees(self):
        return self._r.orientation_degrees()

    def SetOrientation(self, angle):
        if not isinstance(angle, EDA_ANGLE):
            raise TypeError("SetOrientation() expects an EDA_ANGLE")
        self._r.set_orientation_degrees(angle.AsDegrees())

    def SetOrientationDegrees(self, degrees):
        self._r.set_orientation_degrees(float(degrees))

    # children
    def Pads(self):
        return [PAD(p) for p in self._r.pads()]

    def GetPadCount(self, *args):
        return len(self._r.pads())

    def FindPadByNumber(self, number, aSearchAfterMe=None):
        for p in self.Pads():
            if p.GetNumber() == number:
                return p
        return None

    def __repr__(self):
        try:
            return f"<pcbnew.FOOTPRINT {self._r.reference()!r}>"
        except ReferenceError:
            return "<pcbnew.FOOTPRINT (removed)>"


class ZONE(BOARD_ITEM):
    def __init__(self, *args):
        raise TypeError("creating ZONEs from Python is not supported by the kicad-rs backend")

    @classmethod
    def _wrap(cls, native):
        obj = object.__new__(cls)
        obj._r = native
        return obj

    def GetNetCode(self):
        return self._r.net_code()

    def GetNetname(self):
        return self._r.net_name()

    def GetZoneName(self):
        return self._r.zone_name()

    def GetLayerSet(self):
        return LSET(self._r.layers())

    def GetIsRuleArea(self):
        return self._r.is_rule_area()

    def IsFilled(self):
        return self._r.is_filled()

    def GetAssignedPriority(self):
        return self._r.priority()

    def UnFill(self):
        self._r.unfill()
        return True

    def GetBoard(self):
        return BOARD._wrap(self._r.board())

    GetParent = GetBoard

    def __repr__(self):
        return f"<pcbnew.ZONE net={self._r.net_name()!r}>"


class TITLE_BLOCK:
    """Live view of ``BOARD::GetTitleBlock()``."""

    def __init__(self, board_native):
        self._b = board_native

    def GetTitle(self):
        return self._b.title_block_get("title")

    def SetTitle(self, v):
        self._b.title_block_set("title", str(v))

    def GetDate(self):
        return self._b.title_block_get("date")

    def SetDate(self, v):
        self._b.title_block_set("date", str(v))

    def GetRevision(self):
        return self._b.title_block_get("revision")

    def SetRevision(self, v):
        self._b.title_block_set("revision", str(v))

    def GetCompany(self):
        return self._b.title_block_get("company")

    def SetCompany(self, v):
        self._b.title_block_set("company", str(v))

    def GetComment(self, idx):
        return self._b.title_block_comment(int(idx))

    def SetComment(self, idx, v):
        self._b.title_block_set_comment(int(idx), str(v))


def _ds_int_property(name):
    def fget(self):
        return self._b.ds_get_int(name)

    def fset(self, value):
        self._b.ds_set_int(name, int(value))

    return property(fget, fset)


class BOARD_DESIGN_SETTINGS:
    """Live view of ``BOARD::GetDesignSettings()``.

    Like a SWIG proxy, assigning an attribute that is not a C++ member (for
    example KiCad 8's ``m_SolderMaskMargin``) only stores it on this Python
    object and has no effect on the board."""

    def __init__(self, board_native):
        self._b = board_native

    m_SolderMaskExpansion = _ds_int_property("m_SolderMaskExpansion")
    m_SolderMaskMinWidth = _ds_int_property("m_SolderMaskMinWidth")
    m_SolderMaskToCopperClearance = _ds_int_property("m_SolderMaskToCopperClearance")
    m_SolderPasteMargin = _ds_int_property("m_SolderPasteMargin")

    @property
    def m_SolderPasteMarginRatio(self):
        return self._b.ds_get_float("m_SolderPasteMarginRatio")

    @m_SolderPasteMarginRatio.setter
    def m_SolderPasteMarginRatio(self, value):
        self._b.ds_set_float("m_SolderPasteMarginRatio", float(value))

    def GetAuxOrigin(self):
        return VECTOR2I(*self._b.aux_origin())

    def SetAuxOrigin(self, pos):
        self._b.set_aux_origin(int(pos[0]), int(pos[1]))

    def GetGridOrigin(self):
        return VECTOR2I(*self._b.grid_origin())

    def GetBoardThickness(self):
        return self._b.ds_get_int("board_thickness")

    def SetBoardThickness(self, v):
        self._b.ds_set_int("board_thickness", int(v))

    def GetCopperLayerCount(self):
        return self._b.copper_layer_count()

    def GetEnabledLayers(self):
        return LSET(self._b.enabled_layers())


class PROJECT:
    """The project ``LoadBoard`` associates with a board (read-only)."""

    def __init__(self, board_native):
        self._b = board_native

    def GetProjectFullName(self):
        return self._b.project_file()

    def GetProjectName(self):
        import os
        return os.path.splitext(os.path.basename(self._b.project_file()))[0]

    def GetProjectPath(self):
        import os
        return os.path.join(os.path.dirname(self._b.project_file()), "")

    def GetTextVars(self):
        return dict(self._b.project_text_vars())


def ExpandTextVars(aSource, aProject, aFlags=0):
    """``ExpandTextVars( text, project )`` — project text variables,
    ``PROJECTNAME`` and ``CURRENT_DATE``; unresolved ``${...}`` stay."""
    if not isinstance(aProject, PROJECT):
        raise TypeError("ExpandTextVars() expects a PROJECT from BOARD.GetProject()")
    return _rs.expand_project_text_vars(aProject._b, str(aSource))


class CONNECTIVITY_DATA:
    def __init__(self, board_native):
        self._b = board_native

    def GetUnconnectedCount(self, aVisibleOnly=False):
        n = self._b.unconnected_count(bool(aVisibleOnly))
        if n is None:
            raise RuntimeError("connectivity has not been built since the board changed; call BOARD.BuildConnectivity()")
        return n


class BOARD(BOARD_ITEM):
    """``BOARD`` — owns a kicad-rs board model."""

    def __init__(self):
        self._r = _rs.Board.new_empty()

    @classmethod
    def _wrap(cls, native):
        obj = object.__new__(cls)
        obj._r = native
        return obj

    # file
    def GetFileName(self):
        return self._r.file_name()

    def SetFileName(self, name):
        self._r.set_file_name(str(name))

    # contents
    def GetFootprints(self):
        return [FOOTPRINT._wrap(f) for f in self._r.footprints()]

    Footprints = GetFootprints

    def Zones(self):
        return [ZONE._wrap(z) for z in self._r.zones()]

    def GetAreaCount(self):
        return len(self._r.zones())

    def GetArea(self, index):
        return self.Zones()[index]

    def FindFootprintByReference(self, reference):
        for fp in self.GetFootprints():
            if fp.GetReference() == reference:
                return fp
        return None

    def Add(self, item, *args):
        if not isinstance(item, FOOTPRINT):
            raise TypeError("BOARD.Add(): only FOOTPRINTs (e.g. from Duplicate()) are supported by the kicad-rs backend")
        self._r.add_footprint(item._r)

    def Remove(self, item, *args):
        if not isinstance(item, FOOTPRINT):
            raise TypeError("BOARD.Remove(): only FOOTPRINTs are supported by the kicad-rs backend")
        if not self._r.remove_footprint(item._r):
            raise ValueError("BOARD.Remove(): the footprint is not on this board")

    Delete = Remove

    # layers
    def IsLayerEnabled(self, layer):
        return self._r.is_layer_enabled(int(layer))

    def GetEnabledLayers(self):
        return LSET(self._r.enabled_layers())

    def GetCopperLayerCount(self):
        return self._r.copper_layer_count()

    def GetLayerName(self, layer):
        return self._r.layer_name(int(layer))

    def SetLayerName(self, layer, name):
        return self._r.set_layer_name(int(layer), str(name))

    @staticmethod
    def GetStandardLayerName(layer):
        return _rs.Board.standard_layer_name(int(layer))

    # settings
    def GetDesignSettings(self):
        return BOARD_DESIGN_SETTINGS(self._r)

    def GetTitleBlock(self):
        return TITLE_BLOCK(self._r)

    def GetProject(self):
        return PROJECT(self._r) if self._r.has_project() else None

    # connectivity
    def BuildConnectivity(self, aReporter=None):
        self._r.build_connectivity()

    def GetConnectivity(self):
        return CONNECTIVITY_DATA(self._r)

    def __repr__(self):
        return f"<pcbnew.BOARD {self._r.file_name()!r}>"


# ---------------------------------------------------------------------------
# Board I/O and the active board
# ---------------------------------------------------------------------------

_active = {"board": None}
_active_lock = _threading.Lock()
_last_load_error = {"message": None}


def LoadBoard(aFileName, aFormat=None, aSetActive=False):
    """``LoadBoard( filename )`` — returns ``None`` when the file cannot be
    read or parsed (like KiCad 9.0.2); the reason is available from
    ``pcbnew.kicad_rs_host.last_load_error()``."""
    try:
        native = _rs.Board.load(str(aFileName))
    except OSError as e:
        _last_load_error["message"] = str(e)
        return None
    _last_load_error["message"] = None
    board = BOARD._wrap(native)
    if aSetActive:
        with _active_lock:
            _active["board"] = board
    return board


def GetBoard():
    """``GetBoard()`` — the host's active board, or ``None`` standalone
    (see ``pcbnew.kicad_rs_host.set_active_board``)."""
    with _active_lock:
        return _active["board"]


def CreateEmptyBoard():
    return BOARD()


def SaveBoard(aFileName, aBoard, aSkipSettings=False):
    """Write the ``.kicad_pcb`` file. Project settings are not written by
    the kicad-rs backend (as if ``aSkipSettings`` were true)."""
    aBoard._r.save(str(aFileName))
    return True


# ---------------------------------------------------------------------------
# Zone filling
# ---------------------------------------------------------------------------

class ZONE_FILLER:
    """``ZONE_FILLER`` — the kicad-rs zone filler (KiCad 9.0.2 single-pass
    refill semantics)."""

    def __init__(self, aBoard, aCommit=None):
        self._board = aBoard

    def Fill(self, aZones, aCheck=False, aParent=None):
        zones = list(aZones)
        for z in zones:
            if not isinstance(z, ZONE):
                raise TypeError("ZONE_FILLER.Fill() expects ZONEs")
        return self._board._r.fill_zones([z._r for z in zones], bool(aCheck))


# ---------------------------------------------------------------------------
# Plotting
# ---------------------------------------------------------------------------

def _plot_bool(stem):
    def getter(self):
        return self._r.get_bool(stem)

    def setter(self, flag):
        self._r.set_bool(stem, bool(flag))

    return getter, setter


class PCB_PLOT_PARAMS:
    """``PCB_PLOT_PARAMS``; ``PLOT_CONTROLLER.GetPlotOptions()`` returns a
    live view of the controller's instance."""

    def __init__(self, _native=None):
        self._r = _native if _native is not None else _rs.PlotParams()

    GetPlotFrameRef, SetPlotFrameRef = _plot_bool("PlotFrameRef")
    GetAutoScale, SetAutoScale = _plot_bool("AutoScale")
    GetMirror, SetMirror = _plot_bool("Mirror")
    GetUseGerberProtelExtensions, SetUseGerberProtelExtensions = _plot_bool("UseGerberProtelExtensions")
    GetUseGerberX2format, SetUseGerberX2format = _plot_bool("UseGerberX2format")
    GetIncludeGerberNetlistInfo, SetIncludeGerberNetlistInfo = _plot_bool("IncludeGerberNetlistInfo")
    GetCreateGerberJobFile, SetCreateGerberJobFile = _plot_bool("CreateGerberJobFile")
    GetDisableGerberMacros, SetDisableGerberMacros = _plot_bool("DisableGerberMacros")
    GetUseAuxOrigin, SetUseAuxOrigin = _plot_bool("UseAuxOrigin")
    GetSubtractMaskFromSilk, SetSubtractMaskFromSilk = _plot_bool("SubtractMaskFromSilk")
    GetPlotReference, SetPlotReference = _plot_bool("PlotReference")
    GetPlotValue, SetPlotValue = _plot_bool("PlotValue")
    GetPlotFPText, SetPlotFPText = _plot_bool("PlotFPText")
    GetNegative, SetNegative = _plot_bool("Negative")
    GetSkipPlotNPTH_Pads, SetSkipPlotNPTH_Pads = _plot_bool("SkipPlotNPTH_Pads")
    GetSketchPadsOnFabLayers, SetSketchPadsOnFabLayers = _plot_bool("SketchPadsOnFabLayers")
    GetPlotPadNumbers, SetPlotPadNumbers = _plot_bool("PlotPadNumbers")
    GetHideDNPFPsOnFabLayers, SetHideDNPFPsOnFabLayers = _plot_bool("HideDNPFPsOnFabLayers")
    GetSketchDNPFPsOnFabLayers, SetSketchDNPFPsOnFabLayers = _plot_bool("SketchDNPFPsOnFabLayers")
    GetCrossoutDNPFPsOnFabLayers, SetCrossoutDNPFPsOnFabLayers = _plot_bool("CrossoutDNPFPsOnFabLayers")
    GetBlackAndWhite, SetBlackAndWhite = _plot_bool("BlackAndWhite")
    GetDXFPlotPolygonMode, SetDXFPlotPolygonMode = _plot_bool("DXFPlotPolygonMode")
    GetA4Output, SetA4Output = _plot_bool("A4Output")

    def SetUseGerberAttributes(self, aUse):
        # pcb_plot_params.i: compatibility alias of SetUseGerberX2format().
        return self.SetUseGerberX2format(aUse)

    def GetOutputDirectory(self):
        return self._r.output_directory()

    def SetOutputDirectory(self, aDir):
        self._r.set_output_directory(str(aDir))

    def GetSketchPadLineWidth(self):
        return self._r.sketch_pad_line_width()

    def SetSketchPadLineWidth(self, aWidth):
        self._r.set_sketch_pad_line_width(int(aWidth))

    def GetScale(self):
        return self._r.scale()

    def SetScale(self, aVal):
        self._r.set_scale(float(aVal))

    def GetDrillMarksType(self):
        return self._r.drill_marks()

    def SetDrillMarksType(self, aVal):
        self._r.set_drill_marks(int(aVal))

    def GetFormat(self):
        return self._r.format()

    def SetFormat(self, aFormat):
        self._r.set_format(int(aFormat))

    def GetGerberPrecision(self):
        return self._r.gerber_precision()

    def SetGerberPrecision(self, aPrecision):
        self._r.set_gerber_precision(int(aPrecision))

    def GetSvgPrecision(self):
        return self._r.svg_precision()

    def SetSvgPrecision(self, aPrecision):
        self._r.set_svg_precision(int(aPrecision))

    def GetWidthAdjust(self):
        return self._r.width_adjust()

    def SetWidthAdjust(self, aVal):
        self._r.set_width_adjust(float(aVal))


class PLOT_CONTROLLER:
    """``PLOT_CONTROLLER`` driving the kicad-rs board plotter."""

    def __init__(self, aBoard):
        self._board = aBoard
        self._r = _rs.PlotController(aBoard._r)

    def GetPlotOptions(self):
        return PCB_PLOT_PARAMS(self._r.plot_options())

    def SetLayer(self, aLayer):
        self._r.set_layer(int(aLayer))

    def GetLayer(self):
        return self._r.layer()

    def IsPlotOpen(self):
        return self._r.is_plot_open()

    def OpenPlotfile(self, aSuffix, aFormat, aSheetName="", aSheetPath=""):
        return self._r.open_plotfile(str(aSuffix), int(aFormat), str(aSheetName), str(aSheetPath))

    def PlotLayer(self):
        return self._r.plot_layer()

    def PlotLayers(self, aLayerSequence):
        return self._r.plot_layers([int(l) for l in aLayerSequence])

    def ClosePlot(self):
        self._r.close_plot()

    def GetPlotFileName(self):
        return self._r.plot_file_name()

    def GetPlotDirName(self):
        import os
        return os.path.join(os.path.dirname(self._r.plot_file_name()), "")

    def SetColorMode(self, aColorMode):
        self._r.set_color_mode(bool(aColorMode))

    def GetColorMode(self):
        return self._r.color_mode()


# ---------------------------------------------------------------------------
# Fabrication writers
# ---------------------------------------------------------------------------

class GENDRILL_WRITER_BASE:
    DECIMAL_FORMAT = 0
    SUPPRESS_LEADING = 1
    SUPPRESS_TRAILING = 2
    KEEP_ZEROS = 3


class EXCELLON_WRITER(GENDRILL_WRITER_BASE):
    """``EXCELLON_WRITER`` — Excellon drill files and Gerber drill maps."""

    def __init__(self, aPcb):
        self._r = _rs.ExcellonWriter(aPcb._r)

    def SetOptions(self, aMirror, aMinimalHeader, aOffset, aMerge_PTH_NPTH):
        self._r.set_options(bool(aMirror), bool(aMinimalHeader), int(aOffset[0]), int(aOffset[1]), bool(aMerge_PTH_NPTH))

    def SetFormat(self, aMetric, aZerosFmt=GENDRILL_WRITER_BASE.DECIMAL_FORMAT, aLeftDigits=0, aRightDigits=0):
        self._r.set_format(bool(aMetric), int(aZerosFmt), int(aLeftDigits), int(aRightDigits))

    def SetRouteModeForOvalHoles(self, aUseRouteModeForOvalHoles):
        self._r.set_route_mode_for_oval_holes(bool(aUseRouteModeForOvalHoles))

    def SetMapFileFormat(self, aMapFmt):
        self._r.set_map_file_format(int(aMapFmt))

    def GetOffset(self):
        return VECTOR2I(*self._r.offset())

    def CreateDrillandMapFilesSet(self, aPlotDirectory, aGenDrill, aGenMap, aReporter=None):
        drill_failed, failed_path, maps_ok, written = self._r.create_drill_and_map_files_set(
            str(aPlotDirectory), bool(aGenDrill), bool(aGenMap))
        # KiCad 9.0.2: a drill file that cannot be created only clears the
        # success flag when a reporter is given; a failed map always does.
        success = True
        if aReporter is not None:
            for path in written:
                aReporter.Report(f"Created file '{path}'")
            if drill_failed:
                aReporter.Report(f"Failed to create file '{failed_path}'.")
                success = False
        if not maps_ok:
            success = False
        return success


class IPC356D_WRITER:
    """``IPC356D_WRITER`` — IPC-D-356 netlist."""

    def __init__(self, aPcb, aParent=None):
        self._board = aPcb

    def Write(self, aFilename):
        return _rs.write_ipc356d(self._board._r, str(aFilename))


# ---------------------------------------------------------------------------
# Action plugins (headless registry)
# ---------------------------------------------------------------------------

class _ActionPluginRegistry:
    """Headless stand-in for ``PYTHON_ACTION_PLUGINS``: records registered
    plugins so hosts and tests can inspect them. It does not add menu
    entries or toolbar buttons to any editor."""

    def __init__(self):
        self._lock = _threading.Lock()
        self._plugins = []

    def register_action(self, plugin):
        with self._lock:
            if plugin not in self._plugins:
                self._plugins.append(plugin)

    def deregister_action(self, plugin):
        with self._lock:
            if plugin in self._plugins:
                self._plugins.remove(plugin)

    def plugins(self):
        with self._lock:
            return list(self._plugins)


PYTHON_ACTION_PLUGINS = _ActionPluginRegistry()


class KiCadPlugin:
    def __init__(self):
        pass

    def register(self):
        import inspect
        import os

        if isinstance(self, ActionPlugin):
            # Same bookkeeping as the official KiCadPlugin.register().
            self.__plugin_path = inspect.getfile(self.__class__)
            if self.__plugin_path.endswith('.pyc') and os.path.isfile(self.__plugin_path[:-1]):
                self.__plugin_path = self.__plugin_path[:-1]
            self.__plugin_path = self.__plugin_path + '/' + self.__class__.__name__
            PYTHON_ACTION_PLUGINS.register_action(self)
            return

        return

    def deregister(self):
        if isinstance(self, ActionPlugin):
            PYTHON_ACTION_PLUGINS.deregister_action(self)
            return

    def GetPluginPath(self):
        return self.__plugin_path


class ActionPlugin(KiCadPlugin, object):
    def __init__(self):
        KiCadPlugin.__init__(self)
        self.icon_file_name = ""
        self.dark_icon_file_name = ""
        self.show_toolbar_button = False
        self.defaults()

    def defaults(self):
        self.name = "Undefined Action plugin"
        self.category = "Undefined"
        self.description = ""

    def GetClassName(self):
        return type(self).__name__

    def GetName(self):
        return self.name

    def GetCategoryName(self):
        return self.category

    def GetDescription(self):
        return self.description

    def GetShowToolbarButton(self):
        return self.show_toolbar_button

    def GetIconFileName(self, dark):
        if dark and self.dark_icon_file_name:
            return self.dark_icon_file_name
        else:
            return self.icon_file_name

    def Run(self):
        return


from . import kicad_rs_host  # noqa: E402  (host-only helpers; not pcbnew API)
