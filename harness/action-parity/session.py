#!/usr/bin/env python3
"""pcbnew 9.0.2 IPC session driver for the action-parity oracle rig.

Boots ONE Xvfb + pcbnew pair on a pristine config with the KiCad API server
enabled, connects a kipy client to its unix socket, and exposes a small surface
the case runner / feasibility probe drive:

    with IpcSession(board_path) as s:
        s.select_by_kiids([...])          # or s.select_footprints_by_ref(["U1"])
        s.run_action("pcbnew.InteractiveEdit.rotateCcw")
        txt = s.board_text()
        s.undo()

Design notes (validated 2026-07-09 against the installed 9.0.2 oracle):
  * The gui-parity capture rig (harness/gui-parity/capture.py) already solved
    pristine-config + Xvfb + title-wait + dialog-guard. We IMPORT and reuse it
    (build_config / build_project / Session boot+title+cleanup) rather than fork.
  * The board-load signal is the window title flip ("<stem> — PCB Editor"), same
    as capture.py. We additionally wait for the API socket file to appear.
  * pcbnew writes its API socket to  $TMPDIR/kicad/api.sock  (api_server.cpp:
    wxStandardPaths::GetTempDir()+"/kicad/api.sock"). We point TMPDIR at a private
    per-session dir so the socket is isolated and predictable, and tell kipy via
    KICAD_API_SOCKET=ipc://<that path>.
  * RunAction is SYNCHRONOUS on the GUI thread (api_handler_board.cpp:457,
    RunAction(action, /*aNow=*/true)). Consequences we exploit:
      - immediate actions (rotate/flip/mirror/delete/duplicate/align/...) run to
        completion and the board mutates before the reply returns.
      - interactive tools (draw*/route/move-with-mouse) activate, then Wait() for
        canvas events: the coroutine yields, RunAction returns RAS_OK, but a
        non-selection tool is now active -> the NEXT API call returns AS_BUSY
        (PCB_EDIT_FRAME::CanAcceptApiCommands: only SELECTION/POINT_EDITOR tools
        may accept API commands). run_action_guarded() detects this and cancels.
      - modal-dialog actions block ShowModal() on the GUI thread -> the reply is
        never sent -> the client recv times out. run_action_guarded() watches for
        a stray window via xdotool and Escapes it, classifying "opens-dialog".
  * Only .kicad_pcb/.kicad_pro are copied into a temp project; the board format
    version must be <= 20241229 (capture.build_project hard-fails otherwise).
"""

import os
import sys
import time
import shutil
import threading
import subprocess

RIG_GUI = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "gui-parity")
RIG_GUI = os.path.abspath(RIG_GUI)
AP_ROOT = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, RIG_GUI)
import capture  # noqa: E402  (the gui-parity rig; reused verbatim)

import json  # noqa: E402


def load_rig():
    return json.load(open(os.path.join(RIG_GUI, "rig-config.json")))


class _IpcXvfbSession(capture.Session):
    """capture.Session + a private TMPDIR so the API socket is isolated."""

    def __init__(self, rig, tmp_root, tag, sockdir):
        super().__init__(rig, tmp_root, tag)
        self.sockdir = sockdir

    def env(self):
        e = super().env()
        e["TMPDIR"] = self.sockdir
        return e


class ActionTimeout(RuntimeError):
    pass


class DialogOpened(RuntimeError):
    def __init__(self, window):
        super().__init__(f"action opened a dialog window: {window!r}")
        self.window = window


class IpcSession:
    """Owns a single Xvfb+pcbnew+kipy stack for one board. Context manager."""

    MAIN_WINDOW_OK = {""}  # plus "<stem> — PCB Editor" and "pcbnew" filled at boot

    def __init__(self, board_path, rig=None, tag=None, load_timeout=120,
                 connect_timeout_ms=8000, api_enable=True):
        self.board_path = board_path
        self.rig = rig or load_rig()
        self.tag = tag or f"ap-{os.getpid()}-{int(time.time())}"
        self.load_timeout = load_timeout
        self.connect_timeout_ms = connect_timeout_ms
        self.api_enable = api_enable
        self.tmp_root = os.path.join(AP_ROOT, "scratch", "tmp")
        os.makedirs(self.tmp_root, exist_ok=True)
        self.sockdir = os.path.join(self.tmp_root, f"sock-{self.tag}")
        self._sess = None
        self.kicad = None
        self.board = None
        self.stem = None
        self._item_cache = None

    # ---- lifecycle -------------------------------------------------------

    def __enter__(self):
        self.start()
        return self

    def __exit__(self, exc_type, exc, tb):
        self.close()
        return False

    def start(self):
        os.makedirs(self.sockdir, exist_ok=True)
        self._sess = _IpcXvfbSession(self.rig, self.tmp_root, self.tag, self.sockdir)
        scenario = {"name": self.tag,
                    "kicad_common": {"api": {"enable_server": bool(self.api_enable)}}}
        self._sess.check_display_free(steal=True)
        capture.build_config(self._sess, scenario)
        board, stem = capture.build_project(self._sess, self.board_path, scenario)
        self.stem = stem
        self.MAIN_WINDOW_OK = {"", "pcbnew", stem + capture.TITLE_SUFFIX}
        self._sess.boot_xvfb()
        self._sess.launch_pcbnew(board, os.path.join(self._sess.proj_dir, "pcbnew.log"))
        self.wid = self._sess.wait_title(stem, self.load_timeout)
        self._sess.xdo("windowfocus", "--sync", self.wid)
        self._baseline_wids = self._all_wids()
        # wait for the API socket to appear
        sockpath = os.path.join(self.sockdir, "kicad", "api.sock")
        deadline = time.time() + 30
        while time.time() < deadline and not os.path.exists(sockpath):
            if self._sess.pcbnew.poll() is not None:
                raise capture.CaptureError("pcbnew exited before API socket appeared")
            time.sleep(0.3)
        if not os.path.exists(sockpath):
            raise capture.CaptureError(f"API socket never appeared at {sockpath}")
        self.sockpath = sockpath
        self._connect()
        return self

    def _connect(self, ready_timeout=45):
        os.environ["KICAD_API_SOCKET"] = f"ipc://{self.sockpath}"
        from kipy import KiCad
        from kipy.errors import ApiError
        # The socket can appear a beat before the frame sets m_readyToReply=true
        # (api_server.cpp onApiRequest -> AS_NOT_READY). Retry the ping until ready.
        deadline = time.time() + ready_timeout
        last = None
        while time.time() < deadline:
            try:
                self.kicad = KiCad(timeout_ms=self.connect_timeout_ms)
                self.kicad.ping()
                self.board = self.kicad.get_board()
                return
            except ApiError as e:
                last = e
                if "not ready" in repr(e).lower():
                    time.sleep(0.5)
                    continue
                raise
            except Exception as e:
                last = e
                time.sleep(0.5)
        raise capture.CaptureError(f"API never became ready: {last}")

    def reconnect(self):
        """Fresh kipy client (Req0 socket) after a timeout left the old one wedged."""
        from kipy import KiCad
        self.kicad = KiCad(timeout_ms=self.connect_timeout_ms)
        self.board = self.kicad.get_board()

    def close(self):
        try:
            if self._sess:
                self._sess.cleanup(keep_temp=False)
        finally:
            shutil.rmtree(self.sockdir, ignore_errors=True)
            # belt-and-suspenders: never leave a wedged pair behind
            subprocess.run(["pkill", "-x", "pcbnew"], capture_output=True)
            subprocess.run(["pkill", "-x", "Xvfb"], capture_output=True)

    def pkill(self):
        subprocess.run(["pkill", "-x", "pcbnew"], capture_output=True)
        subprocess.run(["pkill", "-x", "Xvfb"], capture_output=True)

    def session_dead(self):
        return self._sess is None or self._sess.pcbnew is None or \
            self._sess.pcbnew.poll() is not None

    # ---- board text ------------------------------------------------------

    def board_text(self):
        """SaveDocumentToString of the open board (the oracle ground truth)."""
        return self.board.get_as_string()

    def save_board_file(self):
        """Save() to the temp project file and read it back (the on-disk form)."""
        self.board.save()
        time.sleep(0.3)
        path = os.path.join(self._sess.proj_dir, self.stem + ".kicad_pcb")
        with open(path, "r") as f:
            return f.read()

    # ---- selection -------------------------------------------------------

    def _all_items_by_kiid(self, refresh=False):
        if self._item_cache is not None and not refresh:
            return self._item_cache
        m = {}
        getters = ("get_footprints", "get_tracks", "get_vias", "get_shapes",
                   "get_zones", "get_text", "get_dimensions", "get_groups")
        for g in getters:
            try:
                for it in getattr(self.board, g)():
                    m[it.id.value] = it
            except Exception:
                pass
        # pads live inside footprints
        try:
            for fp in self.board.get_footprints():
                for pad in getattr(fp, "pads", lambda: [])() if callable(getattr(fp, "pads", None)) else getattr(fp, "pads", []):
                    m[pad.id.value] = pad
        except Exception:
            pass
        self._item_cache = m
        return m

    def clear_selection(self):
        self.board.clear_selection()

    def select_by_kiids(self, kiids):
        self.board.clear_selection()
        if not kiids:
            return []
        m = self._all_items_by_kiid()
        items = [m[k] for k in kiids if k in m]
        missing = [k for k in kiids if k not in m]
        if missing:
            raise KeyError(f"KIIDs not found on board: {missing}")
        self.board.add_to_selection(items)
        return items

    def select_footprints_by_ref(self, refs):
        self.board.clear_selection()
        want = set(refs)
        chosen = []
        for fp in self.board.get_footprints():
            r = self._fp_ref(fp)
            if r in want:
                chosen.append(fp)
        got = {self._fp_ref(fp) for fp in chosen}
        missing = want - got
        if missing:
            raise KeyError(f"footprint refs not found: {sorted(missing)}")
        if chosen:
            self.board.add_to_selection(chosen)
        return chosen

    @staticmethod
    def _fp_ref(fp):
        try:
            return fp.reference_field.text.value
        except Exception:
            return None

    def selection_kiids(self):
        return sorted(it.id.value for it in self.board.get_selection())

    def footprint_refs(self):
        return sorted(filter(None, (self._fp_ref(fp) for fp in self.board.get_footprints())))

    # ---- actions ---------------------------------------------------------

    def run_action_raw(self, name):
        """Direct RunAction; may hang on a modal dialog. Returns RunActionResponse."""
        return self.kicad.run_action(name)

    def _all_wids(self):
        try:
            r = capture.run(["xdotool", "search", "--onlyvisible", "--name", "."],
                            env=self._sess.env(), timeout=8)
            return set(r.stdout.decode().split())
        except Exception:
            return set()

    def detect_extra_window(self, baseline):
        """Return (wid, name) of any visible window not in `baseline`, else None.

        Detection is by window-ID diff against a per-action snapshot taken right
        before the action (NOT a session-global baseline: a lingering dialog from
        a prior probe would otherwise poison every later probe; and NOT by title:
        pcbnew adds a modified-marker to the main frame title on the first mutation
        so a name allowlist would false-positive the main window).
        """
        try:
            for wid in self._all_wids() - baseline:
                nm = capture.run(["xdotool", "getwindowname", wid],
                                 env=self._sess.env(), timeout=5).stdout.decode().strip()
                if nm and nm != "pcbnew":
                    return (wid, nm)
        except Exception:
            pass
        return None

    def _kill_window(self, wid):
        try:
            capture.run(["xdotool", "windowactivate", "--sync", wid],
                        env=self._sess.env(), timeout=5)
            for _ in range(3):
                capture.run(["xdotool", "key", "--window", wid, "Escape"],
                            env=self._sess.env(), timeout=5)
                time.sleep(0.3)
        except Exception:
            pass

    def _escape_dialog(self):
        try:
            for _ in range(3):
                capture.run(["xdotool", "key", "Escape"], env=self._sess.env(), timeout=5)
                time.sleep(0.4)
        except Exception:
            pass

    def cancel_tool(self):
        """Escape on the canvas to abort an interactive tool (XTEST needs the
        pointer parked on the canvas, per the gui-parity rig findings)."""
        cx, cy = self.rig["canvas_key_point"]
        try:
            capture.run(["xdotool", "mousemove", "--sync", str(cx), str(cy)],
                        env=self._sess.env(), timeout=5)
            time.sleep(0.15)
            for _ in range(3):
                capture.run(["xdotool", "key", "--clearmodifiers", "Escape"],
                            env=self._sess.env(), timeout=5)
                time.sleep(0.25)
        except Exception:
            pass
        time.sleep(0.3)

    def run_action_guarded(self, name, timeout=8.0, poll_dialog=True):
        """Run an action with dialog/hang detection. Returns a classification dict:

          {status: 'ok'|'invalid'|'dialog'|'busy-after'|'timeout'|'error',
           raw_status: int|None, dialog: name|None, err: str|None}

        Never leaves an interactive tool or dialog wedging the session on return
        (best-effort recovery via Escape). Caller checks board-diff separately.
        """
        result = {"status": None, "raw_status": None, "dialog": None, "err": None}
        holder = {}
        pre_wids = self._all_wids()  # per-action snapshot; only NEW windows count

        def worker():
            try:
                holder["resp"] = self.kicad.run_action(name)
            except Exception as e:  # pynng.Timeout etc.
                holder["exc"] = e

        t = threading.Thread(target=worker, daemon=True)
        t.start()
        dialog = None
        deadline = time.time() + timeout
        while t.is_alive() and time.time() < deadline:
            if poll_dialog:
                w = self.detect_extra_window(pre_wids)
                if w:
                    dialog = w
                    break
            time.sleep(0.2)
        if dialog is not None:
            # dismiss the specific dialog window (Escape to it), then the blocked
            # ShowModal returns and the worker completes
            self._kill_window(dialog[0])
            self._escape_dialog()
        t.join(timeout=max(3.0, timeout * 0.5))

        if dialog is not None:
            result["status"] = "dialog"
            result["dialog"] = dialog[1]
            # the wedged request left the Req0 socket dirty; reconnect
            try:
                self.reconnect()
            except Exception as e:
                result["err"] = f"reconnect-after-dialog-failed: {e}"
            return result

        if t.is_alive():
            # no dialog detected but still blocked -> hard hang
            result["status"] = "timeout"
            self._escape_dialog()
            try:
                self.reconnect()
            except Exception as e:
                result["err"] = f"reconnect-after-timeout-failed: {e}"
            return result

        if "exc" in holder:
            rep = repr(holder["exc"]).lower()
            result["err"] = repr(holder["exc"])
            if "busy" in rep:
                # frame was busy at call time (a prior tool is still active) --
                # NOT this action's fault; upstream recovery was incomplete
                result["status"] = "busy-before"
                return result
            result["status"] = "timeout"
            try:
                self.reconnect()
            except Exception as e:
                result["err"] += f" | reconnect-failed: {e}"
            return result

        resp = holder["resp"]
        result["raw_status"] = int(resp.status)
        # RunActionStatus: 1=RAS_OK, 2=RAS_INVALID
        if result["raw_status"] == 2:
            result["status"] = "invalid"
            return result
        # RAS_OK: check whether an interactive tool was left active (AS_BUSY next)
        result["status"] = "ok"
        return result

    def health(self):
        """Return 'ok' | 'busy' | 'dirty' | 'dead'.

        Probes with clear_selection because it goes through checkForBusy()
        (api_handler_pcb ClearSelection), whereas GetSelection does NOT — so
        GetSelection would falsely report 'ok' while an interactive tool is
        active. The deselect side-effect is harmless at probe boundaries.

        ok     frame accepts API commands
        busy   clean AS_BUSY (an interactive tool is active) -> same client usable
               once the tool is cancelled
        dirty  socket/timeout error -> the Req0 client is wedged, reconnect needed
        dead   pcbnew process gone
        """
        if self.session_dead():
            return "dead"
        try:
            self.board.clear_selection()
            return "ok"
        except Exception as e:
            rep = repr(e).lower()
            if "busy" in rep:
                return "busy"
            if "timeout" in rep or "timed out" in rep or "econnreset" in rep \
                    or "closed" in rep or "not ready" in rep:
                return "dirty"
            return "dirty"

    def is_busy(self):
        return self.health() in ("busy", "dirty")

    def recover(self):
        """Return the session to a clean, API-accepting state (best effort)."""
        for _ in range(4):
            h = self.health()
            if h == "ok":
                return True
            if h == "dead":
                return False
            if h == "busy":
                self.cancel_tool()          # Escape on the canvas cancels the tool
            elif h == "dirty":
                try:
                    self.reconnect()
                except Exception:
                    self.cancel_tool()
            time.sleep(0.4)
        return self.health() == "ok"

    def undo(self):
        return self.kicad.run_action("common.Interactive.undo")

    def redo(self):
        return self.kicad.run_action("common.Interactive.redo")


if __name__ == "__main__":
    # tiny self-test
    board = sys.argv[1] if len(sys.argv) > 1 else \
        "/usr/share/kicad/demos/interf_u/interf_u.kicad_pcb"
    with IpcSession(board) as s:
        print("version:", s.kicad.get_version().full_version)
        print("board:", s.board.name)
        print("footprints:", s.footprint_refs()[:10])
        t0 = s.board_text()
        s.select_footprints_by_ref([s.footprint_refs()[0]])
        r = s.run_action_guarded("pcbnew.InteractiveEdit.rotateCcw")
        t1 = s.board_text()
        print("rotate:", r, "changed:", t0 != t1)
        s.undo()
        t2 = s.board_text()
        print("undo -> back to pre-state:", t0 == t2)
