#!/usr/bin/env python3
"""Deterministic reference capture of the real pcbnew 9.0.2 canvas under Xvfb.

Single capture: one board x one scenario -> <out>/<scenario>/<board>.png (+ .json manifest).

Protocol (validated 2026-07-04 in this container):
  1. Build a pristine KiCad config dir from config-template/ + scenario deltas,
     pointed at via KICAD_CONFIG_HOME (pcbnew appends "9.0/"). The user config in
     ~/.config/kicad is never read or written.
  2. Copy board (+ .kicad_pro sibling) into a temp project dir; write the scenario's
     .kicad_prl from config-template/prl-template.json + deltas.
  3. Boot Xvfb at pinned geometry, launch pcbnew, wait for the window title to become
     "<name> — PCB Editor" (em-dash) -- the reliable board-loaded signal.
  4. Focus window, send scenario hotkeys (XTEST), park the mouse at a fixed position
     outside the canvas, then SETTLE-BY-HASH: screenshot until N consecutive
     full-window grabs are byte-identical.
  5. Assert sentinel probe pixels (chrome around the canvas) still match rig-config.json,
     then crop the canvas rect and write the ref PNG + manifest.

stdlib-only python; shells out to Xvfb / pcbnew / xdotool / ImageMagick (import, convert).
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time

RIG_ROOT = os.path.dirname(os.path.abspath(__file__))
TITLE_SUFFIX = " — PCB Editor"  # em-dash, set only after the board finished loading


class CaptureError(RuntimeError):
    pass


def log(msg):
    print(f"[capture] {msg}", flush=True)


def deep_merge(base, delta):
    """Recursively merge dict delta into dict base (delta wins; lists/scalars replaced)."""
    for k, v in delta.items():
        if isinstance(v, dict) and isinstance(base.get(k), dict):
            deep_merge(base[k], v)
        else:
            base[k] = v
    return base


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def tree_hash(root):
    """Stable hash of a directory tree (relative paths + file contents)."""
    h = hashlib.sha256()
    for dirpath, dirnames, filenames in sorted(os.walk(root)):
        dirnames.sort()
        for fn in sorted(filenames):
            p = os.path.join(dirpath, fn)
            h.update(os.path.relpath(p, root).encode())
            h.update(open(p, "rb").read())
    return h.hexdigest()


def free_mb():
    with open("/proc/meminfo") as f:
        for line in f:
            if line.startswith("MemAvailable:"):
                return int(line.split()[1]) // 1024
    return 0


def wait_mem(min_mb):
    while free_mb() < min_mb:
        log(f"available RAM {free_mb()} MB < {min_mb} MB; sleeping 60s")
        time.sleep(60)


def run(cmd, env=None, timeout=30):
    return subprocess.run(cmd, capture_output=True, env=env, timeout=timeout)


def dpkg_version(pkg):
    r = run(["dpkg-query", "-W", "-f=${Version}", pkg])
    return r.stdout.decode().strip() if r.returncode == 0 else "?"


def probe_pixel(png, x, y):
    """Return (r, g, b) of pixel (x, y) via ImageMagick raw rgb extraction."""
    r = run(["convert", png, "-crop", f"1x1+{x}+{y}", "-depth", "8", "rgb:-"])
    if r.returncode != 0 or len(r.stdout) < 3:
        raise CaptureError(f"pixel probe failed at {x},{y}: {r.stderr.decode()[:200]}")
    return tuple(r.stdout[:3])


class Session:
    """Owns the Xvfb + pcbnew pair and the temp dirs; guarantees cleanup."""

    def __init__(self, rig, tmp_root, tag):
        self.rig = rig
        self.display = f":{rig['display_num']}"
        self.xvfb = None
        self.pcbnew = None
        self.cfg_dir = os.path.join(tmp_root, f"cfg-{tag}")
        self.proj_dir = os.path.join(tmp_root, f"proj-{tag}")
        self.shot_dir = os.path.join(tmp_root, f"shots-{tag}")

    def env(self):
        e = dict(os.environ)
        e["DISPLAY"] = self.display
        e["KICAD_CONFIG_HOME"] = self.cfg_dir
        # Pin locale so number formatting / fonts do not drift.
        e["LC_ALL"] = "C.UTF-8"
        return e

    def check_display_free(self, steal):
        lock = f"/tmp/.X{self.rig['display_num']}-lock"
        stale = os.path.exists(lock) or subprocess.run(["pgrep", "-x", "Xvfb"], capture_output=True).returncode == 0
        if stale:
            if not steal:
                raise CaptureError(
                    f"display {self.display} busy (or stray Xvfb). Another capture running? "
                    "Pass --steal to kill leftovers.")
            log("stealing display: killing stray pcbnew/Xvfb")
            subprocess.run(["pkill", "-x", "pcbnew"])
            subprocess.run(["pkill", "-x", "Xvfb"])
            time.sleep(1.5)
            if os.path.exists(lock):
                os.unlink(lock)

    def boot_xvfb(self):
        self.xvfb = subprocess.Popen(
            ["Xvfb", self.display, "-screen", "0", self.rig["screen"]],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        deadline = time.time() + 15
        while time.time() < deadline:
            if run(["xdotool", "getmouselocation"], env=self.env()).returncode == 0:
                return
            if self.xvfb.poll() is not None:
                break
            time.sleep(0.2)
        raise CaptureError("Xvfb failed to come up")

    def launch_pcbnew(self, board_path, logfile):
        self.pcbnew_log = open(logfile, "wb")
        self.pcbnew = subprocess.Popen(
            ["pcbnew", board_path], env=self.env(),
            stdout=self.pcbnew_log, stderr=subprocess.STDOUT)

    def wait_title(self, stem, timeout_s):
        pattern = "^" + re.escape(stem + TITLE_SUFFIX) + "$"
        deadline = time.time() + timeout_s
        while time.time() < deadline:
            if self.pcbnew.poll() is not None:
                raise CaptureError(f"pcbnew exited early (code {self.pcbnew.returncode})")
            r = run(["xdotool", "search", "--name", pattern], env=self.env())
            wids = r.stdout.decode().split()
            if wids:
                return wids[0]
            time.sleep(0.5)
        raise CaptureError(f"timed out waiting for window title '{stem}{TITLE_SUFFIX}'")

    def assert_no_dialogs(self, stem, retry_s=12):
        """Fail loudly if pcbnew popped any window besides the main frame.

        (Load warnings, missing-lib prompts etc. render INSIDE the screenshot and would
        poison the reference otherwise -- seen with a legacy-zone-fill warning dialog.)
        Transient windows ('Loading PCB' progress on multi-MB boards can outlive the
        title flip, esp. on the slower GL canvas) get retry_s seconds to close before
        this fails; real dialogs stay up and still fail.
        """
        deadline = time.time() + retry_s
        while True:
            r = run(["xdotool", "search", "--name", "."], env=self.env())
            ok = {stem + TITLE_SUFFIX, "pcbnew", ""}
            bad = None
            for wid in r.stdout.decode().split():
                name = run(["xdotool", "getwindowname", wid], env=self.env()).stdout.decode().strip()
                if name not in ok:
                    bad = name
                    break
            if bad is None:
                return
            if time.time() >= deadline:
                raise CaptureError(f"unexpected window '{bad}' -- dialog popped during load")
            log(f"transient window '{bad}' still up; retrying")
            time.sleep(1.0)

    def xdo(self, *args):
        r = run(["xdotool", *args], env=self.env())
        if r.returncode != 0:
            raise CaptureError(f"xdotool {' '.join(args)} failed: {r.stderr.decode()[:200]}")
        return r.stdout.decode()

    def screenshot(self, path):
        r = run(["import", "-window", "root", path], env=self.env(), timeout=60)
        if r.returncode != 0:
            raise CaptureError(f"import failed: {r.stderr.decode()[:200]}")

    def cleanup(self, keep_temp=False):
        for proc, name in ((self.pcbnew, "pcbnew"), (self.xvfb, "Xvfb")):
            if proc is None:
                continue
            try:
                proc.terminate()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=5)
            except Exception:
                pass
        if getattr(self, "pcbnew_log", None):
            self.pcbnew_log.close()
        if not keep_temp:
            for d in (self.cfg_dir, self.proj_dir, self.shot_dir):
                shutil.rmtree(d, ignore_errors=True)


def build_config(session, scenario):
    """config-template/9.0 + scenario deltas -> $KICAD_CONFIG_HOME/9.0"""
    tpl = os.path.join(RIG_ROOT, "config-template", "9.0")
    dst = os.path.join(session.cfg_dir, "9.0")
    shutil.copytree(tpl, dst)

    for fname, key in (("kicad_common.json", "kicad_common"), ("pcbnew.json", "pcbnew")):
        delta = scenario.get(key)
        theme = scenario.get("theme")
        path = os.path.join(dst, fname)
        cfg = json.load(open(path))
        if delta:
            deep_merge(cfg, delta)
        if fname == "pcbnew.json" and theme:
            src = os.path.join(RIG_ROOT, theme["file"])
            stem = os.path.splitext(os.path.basename(src))[0]
            if not stem.startswith("_builtin"):
                shutil.copy(src, os.path.join(dst, "colors", os.path.basename(src)))
            cfg.setdefault("appearance", {})["color_theme"] = stem
        json.dump(cfg, open(path, "w"), indent=2, sort_keys=True)

    # M2: scenario "user_hotkeys" {action-name: key} -> user.hotkeys in the config dir
    # (format verified against common/hotkeys_basic.cpp Read/WriteHotKeyConfig:
    #  "<action>\t<primary>\t<secondary>\n"). Used for actions with no default
    # hotkey, e.g. pcbnew.Control.flipBoard (F9 verified conflict-free in 9.0.2).
    if scenario.get("user_hotkeys"):
        with open(os.path.join(dst, "user.hotkeys"), "w") as f:
            for action, key in sorted(scenario["user_hotkeys"].items()):
                f.write(f"{action}\t{key}\t\n")
    return dst


def build_project(session, board_path, scenario):
    """Copy board (+ .kicad_pro) into temp project dir; write scenario .kicad_prl."""
    os.makedirs(session.proj_dir)
    stem = os.path.splitext(os.path.basename(board_path))[0]
    dst_board = os.path.join(session.proj_dir, stem + ".kicad_pcb")
    shutil.copy(board_path, dst_board)

    # Guard (M2 trap): pcbnew 9.0.2 shows an "older version of KiCad" INFOBAR for any
    # board with format version < 20241229. It is part of the main frame (no extra
    # window -> assert_no_dialogs misses it), renders INTO the crop rect and shrinks
    # the canvas viewport, silently poisoning the ref. Fail loudly instead; make a
    # version-bumped local copy (see boards-m2.json entries) for such boards.
    m = re.search(rb"\(version (\d+)\)", open(dst_board, "rb").read(65536))
    if m and int(m.group(1)) < 20241229:
        raise CaptureError(
            f"board format version {m.group(1).decode()} < 20241229: pcbnew shows a "
            "conversion infobar inside the canvas. Use a version-bumped copy.")

    pro = os.path.splitext(board_path)[0] + ".kicad_pro"
    dst_pro = os.path.join(session.proj_dir, stem + ".kicad_pro")
    if os.path.exists(pro):
        shutil.copy(pro, dst_pro)

    # M2: scenario "pro" delta -> deep-merged into the temp .kicad_pro (created
    # minimal if the board ships none). This is where 9.0.2 stores net colors:
    # net_settings.classes[].pcb_color, net_settings.net_colors{net: color},
    # net_settings.netclass_patterns (verified common/project/net_settings.cpp).
    if scenario.get("pro"):
        pcfg = json.load(open(dst_pro)) if os.path.exists(dst_pro) else {"meta": {"version": 3}}
        deep_merge(pcfg, scenario["pro"])
        json.dump(pcfg, open(dst_pro, "w"), indent=2)

    # M2: scenario "copy_wks" -> also copy the project's custom drawing sheet
    # (.kicad_wks referenced by pcbnew.page_layout_descr_file, relative to the
    # project dir). Default rig behavior deliberately omits it (silent fallback
    # to the built-in sheet); sheet scenarios opt in.
    if scenario.get("copy_wks"):
        src_dir = os.path.dirname(os.path.abspath(board_path))
        for fn in os.listdir(src_dir):
            if fn.endswith(".kicad_wks"):
                shutil.copy(os.path.join(src_dir, fn), os.path.join(session.proj_dir, fn))

    prl = json.load(open(os.path.join(RIG_ROOT, "config-template", "prl-template.json")))
    prl["meta"]["filename"] = stem + ".kicad_prl"
    if scenario.get("prl"):
        deep_merge(prl, scenario["prl"])
    items = prl["board"]["visible_items"]
    for it in scenario.get("visible_items_remove", []):
        if it in items:
            items.remove(it)
    for it in scenario.get("visible_items_add", []):
        if it not in items:
            items.append(it)
    with open(os.path.join(session.proj_dir, stem + ".kicad_prl"), "w") as f:
        json.dump(prl, f, indent=2)
    return dst_board, stem


def settle_by_hash(session, out_png, stable_needed, deadline):
    """Screenshot repeatedly until `stable_needed` consecutive shots are byte-identical."""
    os.makedirs(session.shot_dir, exist_ok=True)
    prev = None
    stable = 1  # the first shot counts as 1
    shots = 0
    while time.time() < deadline:
        shots += 1
        session.screenshot(out_png)
        h = sha256_file(out_png)
        if h == prev:
            stable += 1
            if stable >= stable_needed:
                return shots
        else:
            stable = 1
        prev = h
        time.sleep(0.35)
    raise CaptureError(f"canvas did not settle after {shots} screenshots")


def check_probes(rig, full_png):
    for x, y, expect in rig.get("probes", []):
        got = "#%02X%02X%02X" % probe_pixel(full_png, x, y)
        if got.upper() != expect.upper():
            raise CaptureError(
                f"LAYOUT SHIFT: sentinel probe at ({x},{y}) = {got}, expected {expect}. "
                "Window chrome moved; re-run measure-crop.py and re-capture everything.")


def crop_canvas(rig, full_png, out_png):
    x, y, w, h = rig["crop"]
    r = run(["convert", full_png, "-crop", f"{w}x{h}+{x}+{y}", "+repage", "-strip",
             f"png24:{out_png}"], timeout=60)
    if r.returncode != 0:
        raise CaptureError(f"crop failed: {r.stderr.decode()[:300]}")


def capture(board_path, scenario, out_dir, rig, args):
    stem_in = os.path.splitext(os.path.basename(board_path))[0]
    name = scenario["name"]
    tag = f"{name}-{stem_in}-{os.getpid()}"
    scen_dir = os.path.join(out_dir, name)
    os.makedirs(scen_dir, exist_ok=True)
    out_png = os.path.join(scen_dir, stem_in + ".png")
    manifest_path = os.path.join(scen_dir, stem_in + ".json")

    tmp_root = os.path.join(RIG_ROOT, "tmp")
    os.makedirs(tmp_root, exist_ok=True)
    session = Session(rig, tmp_root, tag)
    timeout_s = scenario.get("timeout_s", args.timeout)
    deadline = time.time() + timeout_s
    t0 = time.time()
    try:
        wait_mem(args.min_mem)
        session.check_display_free(args.steal)
        cfg = build_config(session, scenario)
        board, stem = build_project(session, board_path, scenario)
        session.boot_xvfb()
        session.launch_pcbnew(board, os.path.join(session.proj_dir, "pcbnew.log"))
        wid = session.wait_title(stem, min(rig.get("load_timeout_s", 90), timeout_s))
        log(f"board loaded (wid {wid})")
        session.xdo("windowfocus", "--sync", wid)
        time.sleep(0.5)
        session.assert_no_dialogs(stem)

        geom = session.xdo("getwindowgeometry", wid)
        m = re.search(r"Geometry: (\d+)x(\d+)", geom)
        want = rig["window_size"]
        if not m or [int(m.group(1)), int(m.group(2))] != list(want):
            raise CaptureError(f"window geometry {m and m.group(0)} != expected {want}")

        hotkeys = scenario.get("hotkeys", ["Home"])
        if hotkeys:
            # Keys must go to the canvas widget: with no WM the X focus is PointerRoot,
            # so XTEST key events are delivered to the window under the pointer. Park
            # the pointer over the canvas center first (validated: keys sent while the
            # pointer is elsewhere are swallowed by other widgets).
            cx, cy = rig["canvas_key_point"]
            session.xdo("mousemove", "--sync", str(cx), str(cy))
            time.sleep(0.3)
            for key in hotkeys:
                # Deterministic wiggle BEFORE every key: the GAL cursor's world
                # position only refreshes on motion events, and a lone warp-in can
                # fail to register at all (observed: F2 then anchors its zoom on
                # world (0,0)). Worse, a position registered before a fit (Home)
                # goes STALE, and on the GL canvas the pre-Home viewport itself is
                # racy -- seen as a pan-only determinism mismatch on
                # gl-aa2-sheet-wks. Re-registering the cursor against the CURRENT
                # viewport right before each key makes zoom-at-cursor hotkeys
                # (F1/F2) anchor on the view center deterministically.
                session.xdo("mousemove", "--sync", str(cx - 2), str(cy - 2))
                time.sleep(0.15)
                session.xdo("mousemove", "--sync", str(cx), str(cy))
                time.sleep(0.25)
                session.xdo("key", "--clearmodifiers", key)
                time.sleep(0.4)

        # M2: cursor scenarios park the pointer INSIDE the canvas at a fixed
        # coordinate ("mouse_end", absolute screen px) so the crosshair renders
        # deterministically; default remains the chrome park outside the canvas.
        px, py = scenario.get("mouse_end", rig["mouse_park"])
        session.xdo("mousemove", "--sync", str(px), str(py))
        time.sleep(0.3)

        full_png = os.path.join(session.shot_dir, "full.png")
        os.makedirs(session.shot_dir, exist_ok=True)
        shots = settle_by_hash(session, full_png, scenario.get("settle_stable", 2), deadline)

        if not args.no_probe_check:
            check_probes(rig, full_png)

        if args.full_to:
            shutil.copy(full_png, args.full_to)
        crop_canvas(rig, full_png, out_png)

        manifest = {
            "board": os.path.abspath(board_path),
            "board_sha256": sha256_file(board_path),
            "scenario": name,
            "scenario_sha256": hashlib.sha256(
                json.dumps(scenario, sort_keys=True).encode()).hexdigest(),
            "png_sha256": sha256_file(out_png),
            "crop": rig["crop"],
            "settle_shots": shots,
            "elapsed_s": round(time.time() - t0, 1),
            "template_sha256": tree_hash(os.path.join(RIG_ROOT, "config-template")),
            "versions": {
                "kicad": dpkg_version("kicad"),
                "xvfb": dpkg_version("xvfb"),
                "libcairo2": dpkg_version("libcairo2"),
                "mesa": dpkg_version("libgl1-mesa-dri"),
                "libwxgtk": dpkg_version("libwxgtk3.2-1t64"),
                "imagemagick": dpkg_version("imagemagick"),
                # outline-font rendering depends on installed font packages
                # (missing families pop a substitution notice INTO the canvas)
                "fonts-freefont-ttf": dpkg_version("fonts-freefont-ttf"),
                "fonts-liberation": dpkg_version("fonts-liberation"),
                "fonts-dejavu-core": dpkg_version("fonts-dejavu-core"),
            },
        }
        with open(manifest_path, "w") as f:
            json.dump(manifest, f, indent=2)
        log(f"OK {out_png} ({shots} shots, {manifest['elapsed_s']}s, {manifest['png_sha256'][:12]})")
        return out_png
    finally:
        session.cleanup(keep_temp=args.keep_temp)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--board", required=True)
    ap.add_argument("--scenario", required=True, help="path to scenario .json")
    ap.add_argument("--out", default=os.path.join(RIG_ROOT, "refs", "adhoc"))
    ap.add_argument("--rig-config", default=os.path.join(RIG_ROOT, "rig-config.json"))
    ap.add_argument("--timeout", type=int, default=180, help="hard cap per capture (s)")
    ap.add_argument("--min-mem", type=int, default=1000, help="required MemAvailable MB")
    ap.add_argument("--steal", action="store_true", help="kill stray Xvfb/pcbnew first")
    ap.add_argument("--keep-temp", action="store_true")
    ap.add_argument("--no-probe-check", action="store_true")
    ap.add_argument("--full-to", help="also save the uncropped full-window PNG here")
    args = ap.parse_args()

    rig = json.load(open(args.rig_config))
    scenario = json.load(open(args.scenario))
    if "name" not in scenario:
        scenario["name"] = os.path.splitext(os.path.basename(args.scenario))[0]
    try:
        capture(args.board, scenario, args.out, rig, args)
    except CaptureError as e:
        log(f"FAIL: {e}")
        sys.exit(1)


if __name__ == "__main__":
    main()
