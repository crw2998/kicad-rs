"""Host-only helpers of the kicad-rs ``pcbnew`` backend.

Nothing in this module exists in KiCad's own pcbnew; it is how a headless
host (or a test) provides context that KiCad's editor would supply.

* ``set_active_board(board)`` — what ``pcbnew.GetBoard()`` returns. KiCad's
  standalone interpreter returns ``None`` there; the editor returns the open
  board. Plugins that read settings through ``GetBoard()`` need a host to set
  it.
* ``action_plugins()`` — the headless ``ActionPlugin`` registry contents.
  Registration records plugin objects only; no editor menus or toolbar
  buttons exist, and ``Run()`` (a GUI entry point) is never called for you.
* ``last_load_error()`` — why the last ``LoadBoard`` returned ``None``.
* ``zone_filled_area(zone)`` — total filled copper area of a zone in IU²
  (used to verify real refills).
"""

import pcbnew as _p


def set_active_board(board):
    if board is not None and not isinstance(board, _p.BOARD):
        raise TypeError("set_active_board() expects a pcbnew.BOARD or None")
    with _p._active_lock:
        _p._active["board"] = board


def action_plugins():
    return _p.PYTHON_ACTION_PLUGINS.plugins()


def last_load_error():
    return _p._last_load_error["message"]


def zone_filled_area(zone):
    return zone._r.filled_area()


def zone_filled_outline_count(zone, layer):
    return zone._r.filled_outline_count(int(layer))


def backend_info():
    return {
        "backend": _p.__backend__,
        "kicad_compat_version": _p.__kicad_compat_version__,
        "kicad_rs_version": _p.__kicad_rs_version__,
        "kicad_rs_revision": _p.__kicad_rs_revision__,
        "module_file": _p.__file__,
        "native_file": _p._rs.__file__,
    }
