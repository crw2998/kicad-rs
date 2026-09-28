/**
 * Schematic page viewer for project mode (`pcbui serve` with a schematic).
 *
 * Pages are rendered to SVG server-side by kicad-sch-plot (the same pipeline as
 * `kicad-cli-rs sch export svg`) and fetched from `/sch/<idx>.svg`. The SVG's
 * user unit is the millimetre with the origin at the page's top-left, which is
 * also the unit of every position the server sends (symbol boxes, changed
 * items) — so this view only needs one transform: `px = t + mm * scale`.
 *
 * The SVG is inlined (not an <img>) so it stays vector-crisp at any zoom; it is
 * parsed as image/svg+xml and stripped of scripts / event attributes / foreign
 * objects before insertion.
 */

export interface SchPoint {
  x: number;
  y: number;
}

export interface SchChanged {
  added: SchPoint[];
  modified: SchPoint[];
  removed: SchPoint[];
}

export class SchView {
  private scale = 1; // px per mm
  private tx = 0;
  private ty = 0;
  private pageW = 297;
  private pageH = 210;
  private loadedKey: string | null = null;
  private loadedSha: string | null = null;
  private panning = false;
  private lastX = 0;
  private lastY = 0;
  private loadToken = 0;

  constructor(
    private wrap: HTMLDivElement,
    private page: HTMLDivElement,
    private overlay: HTMLDivElement,
  ) {
    wrap.addEventListener(
      "wheel",
      (e: WheelEvent) => {
        e.preventDefault();
        const r = wrap.getBoundingClientRect();
        this.zoomAt(e.deltaY < 0 ? 1.25 : 1 / 1.25, e.clientX - r.left, e.clientY - r.top);
      },
      { passive: false },
    );
    wrap.addEventListener("pointerdown", (e: PointerEvent) => {
      this.panning = true;
      this.lastX = e.clientX;
      this.lastY = e.clientY;
      wrap.setPointerCapture(e.pointerId);
      wrap.classList.add("panning");
    });
    wrap.addEventListener("pointermove", (e: PointerEvent) => {
      if (!this.panning) return;
      this.tx += e.clientX - this.lastX;
      this.ty += e.clientY - this.lastY;
      this.lastX = e.clientX;
      this.lastY = e.clientY;
      this.apply();
    });
    const end = (e: PointerEvent) => {
      if (!this.panning) return;
      this.panning = false;
      wrap.releasePointerCapture(e.pointerId);
      wrap.classList.remove("panning");
    };
    wrap.addEventListener("pointerup", end);
    wrap.addEventListener("pointercancel", end);
  }

  /** The key (KIID path) of the page currently shown, or null. */
  get key(): string | null {
    return this.loadedKey;
  }

  /**
   * Show page `idx` (identified by `key`, content `sha`). Re-loading the same
   * page (new content) keeps the viewport; a different page fits. Resolves
   * once the SVG is in the DOM.
   */
  async show(idx: number, key: string, sha: string): Promise<void> {
    if (key === this.loadedKey && sha === this.loadedSha) return;
    const token = ++this.loadToken;
    const resp = await fetch(`/sch/${idx}.svg?v=${encodeURIComponent(sha)}`, { cache: "no-store" });
    if (!resp.ok) throw new Error(`page ${idx}: HTTP ${resp.status}`);
    const text = await resp.text();
    if (token !== this.loadToken) return; // superseded by a newer show()
    const svg = parseSvg(text);
    const vb = svg.viewBox.baseVal;
    const samePage = key === this.loadedKey;
    this.pageW = vb && vb.width > 0 ? vb.width : 297;
    this.pageH = vb && vb.height > 0 ? vb.height : 210;
    svg.removeAttribute("width");
    svg.removeAttribute("height");
    svg.setAttribute("preserveAspectRatio", "none");
    this.page.replaceChildren(svg);
    this.loadedKey = key;
    this.loadedSha = sha;
    if (!samePage) {
      this.overlay.replaceChildren();
      this.fit();
    } else {
      this.apply();
    }
  }

  /** Forget the loaded page (e.g. the project lost its schematic). */
  clear(): void {
    this.loadedKey = null;
    this.loadedSha = null;
    this.page.replaceChildren();
    this.overlay.replaceChildren();
  }

  private size(): [number, number] {
    return [Math.max(1, this.wrap.clientWidth), Math.max(1, this.wrap.clientHeight)];
  }

  private fitScale(): number {
    const [w, h] = this.size();
    return Math.min(w / this.pageW, h / this.pageH) * 0.96;
  }

  fit(): void {
    const [w, h] = this.size();
    this.scale = this.fitScale();
    this.tx = (w - this.pageW * this.scale) / 2;
    this.ty = (h - this.pageH * this.scale) / 2;
    this.apply();
  }

  /** Zoom so the mm box fills ~a third of the view (never below fit, capped
   * at 8× fit so the surrounding circuit stays in context). */
  focusBox(x0: number, y0: number, x1: number, y1: number, ring = true): void {
    const [w, h] = this.size();
    const pad = 6;
    const bw = Math.max(x1 - x0, 1) + 2 * pad;
    const bh = Math.max(y1 - y0, 1) + 2 * pad;
    const fit = this.fitScale();
    this.scale = Math.min(Math.max(Math.min(w / bw, h / bh) * 0.35, fit), fit * 8);
    const cx = (x0 + x1) / 2;
    const cy = (y0 + y1) / 2;
    this.tx = w / 2 - cx * this.scale;
    this.ty = h / 2 - cy * this.scale;
    this.apply();
    if (ring) this.addBox(x0 - 1.5, y0 - 1.5, x1 + 1.5, y1 + 1.5, "focus", 5200);
  }

  zoomAt(factor: number, px: number, py: number): void {
    const fit = this.fitScale();
    const next = Math.min(Math.max(this.scale * factor, fit * 0.3), fit * 60);
    const f = next / this.scale;
    this.tx = px - (px - this.tx) * f;
    this.ty = py - (py - this.ty) * f;
    this.scale = next;
    this.apply();
  }

  /** Flash changed items (mm points) for ~3 s. */
  flash(changed: SchChanged | null | undefined): void {
    if (!changed) return;
    const r = 2.8;
    const kinds: Array<[SchPoint[] | undefined, string]> = [
      [changed.added, "added"],
      [changed.modified, "modified"],
      [changed.removed, "removed"],
    ];
    for (const [pts, cls] of kinds) {
      for (const p of (pts ?? []).slice(0, 400)) this.addBox(p.x - r, p.y - r, p.x + r, p.y + r, cls, 3200);
    }
  }

  /** Current viewport `[scale px/mm, tx, ty]` (e2e hook). */
  viewport(): number[] {
    return [this.scale, this.tx, this.ty];
  }

  private boxes: Array<{ el: HTMLDivElement; x0: number; y0: number; x1: number; y1: number }> = [];

  private addBox(x0: number, y0: number, x1: number, y1: number, cls: string, ttl: number): void {
    const el = document.createElement("div");
    el.className = `flash ${cls}`;
    this.overlay.append(el);
    const b = { el, x0, y0, x1, y1 };
    this.boxes.push(b);
    this.placeBox(b);
    setTimeout(() => {
      el.remove();
      this.boxes = this.boxes.filter((o) => o !== b);
    }, ttl);
  }

  private placeBox(b: { el: HTMLDivElement; x0: number; y0: number; x1: number; y1: number }): void {
    const s = this.scale;
    b.el.style.left = `${this.tx + b.x0 * s}px`;
    b.el.style.top = `${this.ty + b.y0 * s}px`;
    b.el.style.width = `${Math.max((b.x1 - b.x0) * s, 6)}px`;
    b.el.style.height = `${Math.max((b.y1 - b.y0) * s, 6)}px`;
  }

  private apply(): void {
    const s = this.scale;
    this.page.style.left = `${this.tx}px`;
    this.page.style.top = `${this.ty}px`;
    this.page.style.width = `${this.pageW * s}px`;
    this.page.style.height = `${this.pageH * s}px`;
    for (const b of this.boxes) this.placeBox(b);
  }
}

/** Parse + sanitize an SVG document into an importable <svg> element. */
function parseSvg(text: string): SVGSVGElement {
  const doc = new DOMParser().parseFromString(text, "image/svg+xml");
  const root = doc.documentElement;
  if (!(root instanceof SVGSVGElement) || doc.querySelector("parsererror")) {
    throw new Error("page is not a valid SVG");
  }
  for (const bad of Array.from(root.querySelectorAll("script, foreignObject, iframe"))) bad.remove();
  for (const el of Array.from(root.querySelectorAll("*")).concat(root)) {
    for (const a of Array.from(el.attributes)) {
      const v = a.value.trim().toLowerCase();
      if (a.name.toLowerCase().startsWith("on") || v.startsWith("javascript:")) el.removeAttribute(a.name);
    }
  }
  return document.importNode(root, true) as unknown as SVGSVGElement;
}
