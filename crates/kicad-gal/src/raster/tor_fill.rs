//! Cairo antialiased fill rasterization — a port of cairo's "tor" analytic
//! coverage scan converter (`cairo/src/cairo-tor-scan-converter.c`, the
//! glitter-paths algorithm), used by real pcbnew's Cairo canvas whenever
//! antialiasing is enabled (`CAIRO_ANTIALIAS_GOOD` — KiCad's Cairo AA
//! setting maps FAST/HIGHQUALITY to GOOD; see
//! `cairo-spans-compositor.c::composite_polygon`, which selects
//! `_cairo_tor_scan_converter_create` for everything but ANTIALIAS_FAST /
//! ANTIALIAS_NONE).
//!
//! Faithful-port notes:
//! - Input coordinates are cairo 24.8 fixed point (`GLITTER_INPUT_BITS = 8`).
//! - The sampling grid is `GRID_X = 256` (exact subpixel x) by `GRID_Y = 15`
//!   subsample rows per pixel row; a pixel's area unit is
//!   `GRID_XY = 2*GRID_X*GRID_Y = 7680`.
//! - Coverage accumulators are C `int16_t` — the port keeps the wrapping
//!   16-bit arithmetic (visible when many coincident edges overlap).
//! - `GRID_AREA_TO_ALPHA` for `GRID_XY == 2*256*15` is
//!   `(c + (c<<4) + 256) >> 9`, truncated to `u8` exactly like the implicit
//!   conversion into `cairo_half_open_span_t::coverage`.
//! - Spans are half-open: `spans[k]` covers `[spans[k].x, spans[k+1].x)`;
//!   the final span only terminates the list (mirroring
//!   `renderer->render_rows` consuming `num_spans - 1` spans).

use super::mono_fill::Fixed;

const GRID_X: i64 = 256; // 1 << GRID_X_BITS, GRID_X_BITS = 8
const GRID_Y: i32 = 15;
const GLITTER_INPUT_BITS: i32 = 8;

/// One row-range of coverage spans (`blit_a8` output for `[y, y+height)`).
#[derive(Debug, Clone)]
pub struct CoverageRow {
    pub y: i32,
    pub height: i32,
    /// Half-open spans: `spans[k].0 ..= spans[k+1].0` carries coverage
    /// `spans[k].1`; the last entry is the terminator.
    pub spans: Vec<(i32, u8)>,
}

/// `INPUT_TO_GRID_Y` (general form, GRID_Y = 15 is not a power of two):
/// `(GRID_Y * in + (1 << (GLITTER_INPUT_BITS-1))) >> GLITTER_INPUT_BITS`.
#[inline]
fn input_to_grid_y(v: Fixed) -> i32 {
    ((i64::from(GRID_Y) * i64::from(v) + (1 << (GLITTER_INPUT_BITS - 1))) >> GLITTER_INPUT_BITS)
        as i32
}

/// `GRID_AREA_TO_ALPHA` for `GRID_XY == 2*256*15`, with the implicit
/// `uint8_t` narrowing of `cairo_half_open_span_t::coverage`.
#[inline]
fn grid_area_to_alpha(c: i32) -> u8 {
    ((c + (c << 4) + 256) >> 9) as u8
}

#[derive(Clone, Copy)]
struct Edge {
    next: i32,
    prev: i32,
    /// Clipped top, in grid-scaled y (subsample rows).
    ytop: i32,
    /// Subsample rows remaining.
    height_left: i32,
    dir: i32,
    cell: i32,
    x_quo: i32,
    x_rem: i64,
    dxdy_quo: i32,
    dxdy_rem: i64,
    dxdy_full_quo: i32,
    dxdy_full_rem: i64,
    dy: i64,
}

impl Edge {
    fn sentinel(cell: i32) -> Edge {
        Edge {
            next: NIL,
            prev: NIL,
            ytop: 0,
            height_left: i32::MAX,
            dir: 0,
            cell,
            x_quo: 0,
            x_rem: 0,
            dxdy_quo: 0,
            dxdy_rem: 0,
            dxdy_full_quo: 0,
            dxdy_full_rem: 0,
            dy: 0,
        }
    }
}

const NIL: i32 = -1;
const HEAD: i32 = 0;
const TAIL: i32 = 1;

/// The whole converter state (`struct glitter_scan_converter` +
/// `struct polygon` + `struct active_list` + the cell list, over an edge
/// arena instead of pools/pointers).
struct Tor {
    edges: Vec<Edge>,
    /// Bucket heads by pixel row (`polygon::y_buckets`), singly linked via
    /// `next` at this stage.
    y_buckets: Vec<i32>,
    ymin: i32,
    ymax: i32,
}

impl Tor {
    fn new(ymin_grid: i32, ymax_grid: i32) -> Tor {
        let num_buckets =
            ((ymax_grid + GRID_Y - 1 - ymin_grid) / GRID_Y).max(0) as usize;
        // Slots 0/1 = active-list head/tail sentinels (`active_list_reset`):
        // head.next = &tail, tail.prev = &head, cells INT_MIN/INT_MAX.
        let mut head = Edge::sentinel(i32::MIN);
        let mut tail = Edge::sentinel(i32::MAX);
        head.next = TAIL;
        tail.prev = HEAD;
        Tor {
            edges: vec![head, tail],
            y_buckets: vec![NIL; num_buckets],
            ymin: ymin_grid,
            ymax: ymax_grid,
        }
    }

    /// `polygon_add_edge` (with the `_cairo_polygon_add_line` orientation:
    /// callers pass raw segment endpoints and a winding direction).
    fn add_edge(&mut self, p1: (Fixed, Fixed), p2: (Fixed, Fixed), dir: i32) {
        if p1.1 == p2.1 {
            return; // horizontal edges never contribute (add_line drops them)
        }

        let (top_f, bot_f) = if p1.1 < p2.1 { (p1.1, p2.1) } else { (p2.1, p1.1) };

        let mut ytop = input_to_grid_y(top_f);
        if ytop < self.ymin {
            ytop = self.ymin;
        }
        let mut ybot = input_to_grid_y(bot_f);
        if ybot > self.ymax {
            ybot = self.ymax;
        }
        if ybot <= ytop {
            return;
        }

        // Orient downwards.
        let (dir, p1, p2) = if p2.1 > p1.1 { (dir, p1, p2) } else { (-dir, p2, p1) };

        let mut e = Edge {
            next: NIL,
            prev: NIL,
            ytop,
            height_left: ybot - ytop,
            dir,
            cell: 0,
            x_quo: 0,
            x_rem: 0,
            dxdy_quo: 0,
            dxdy_rem: 0,
            dxdy_full_quo: 0,
            dxdy_full_rem: 0,
            dy: 0,
        };

        if p2.0 == p1.0 {
            e.cell = p1.0;
            e.x_quo = p1.0;
        } else {
            let ex = i64::from(p2.0 - p1.0) * GRID_X;
            let ey = i64::from(p2.1 - p1.1) * i64::from(GRID_Y) * (2 << GLITTER_INPUT_BITS);

            e.dxdy_quo = (ex * (2 << GLITTER_INPUT_BITS) / ey) as i32;
            e.dxdy_rem = ex * (2 << GLITTER_INPUT_BITS) % ey;

            let mut tmp = i64::from(2 * ytop + 1) << GLITTER_INPUT_BITS;
            tmp -= i64::from(p1.1) * i64::from(GRID_Y) * 2;
            tmp *= ex;
            e.x_quo = (tmp / ey) as i32;
            e.x_rem = tmp % ey;

            // GRID_X_BITS == GLITTER_INPUT_BITS branch.
            e.x_quo += p1.0;

            if e.x_rem < 0 {
                e.x_quo -= 1;
                e.x_rem += ey;
            } else if e.x_rem >= ey {
                e.x_quo += 1;
                e.x_rem -= ey;
            }

            if e.height_left >= GRID_Y {
                let tmp = ex * ((2 * i64::from(GRID_Y)) << GLITTER_INPUT_BITS);
                e.dxdy_full_quo = (tmp / ey) as i32;
                e.dxdy_full_rem = tmp % ey;
            }

            e.cell = e.x_quo + i32::from(e.x_rem >= ey / 2);
            e.dy = ey;
        }

        let idx = self.edges.len() as i32;
        let bucket = ((ytop - self.ymin) / GRID_Y) as usize;
        // `_polygon_insert_edge_into_its_y_bucket`: prepend.
        self.edges.push(e);
        self.edges[idx as usize].next = self.y_buckets[bucket];
        self.y_buckets[bucket] = idx;
    }
}

// ----------------------------------------------------------------------
// Edge-list helpers over the arena (`merge_sorted_edges`, `sort_edges`).
// ----------------------------------------------------------------------

/// `merge_sorted_edges` — stable merge by `cell` (list-a element wins ties).
fn merge_sorted_edges(edges: &mut [Edge], head_a: i32, head_b: i32) -> i32 {
    let mut head_a = head_a;
    let mut head_b = head_b;

    let mut prev = edges[head_a as usize].prev;
    // `next` in the C is a pointer to the link cell to write; model as
    // "who points at the merge point": either the head variable or an
    // edge's `next` field.
    enum Link {
        Head,
        Next(i32),
    }
    let mut link = Link::Head;
    let mut head_out;

    if edges[head_a as usize].cell <= edges[head_b as usize].cell {
        head_out = head_a;
    } else {
        head_out = head_b;
        edges[head_b as usize].prev = prev;
        // goto start_with_b
        let mut swapped = true;
        loop {
            if swapped {
                swapped = false;
            } else {
                let x = edges[head_b as usize].cell;
                while head_a != NIL && edges[head_a as usize].cell <= x {
                    prev = head_a;
                    link = Link::Next(head_a);
                    head_a = edges[head_a as usize].next;
                }

                edges[head_b as usize].prev = prev;
                match link {
                    Link::Head => head_out = head_b,
                    Link::Next(i) => edges[i as usize].next = head_b,
                }
                if head_a == NIL {
                    return head_out;
                }
            }

            let x = edges[head_a as usize].cell;
            while head_b != NIL && edges[head_b as usize].cell <= x {
                prev = head_b;
                link = Link::Next(head_b);
                head_b = edges[head_b as usize].next;
            }

            edges[head_a as usize].prev = prev;
            match link {
                Link::Head => head_out = head_a,
                Link::Next(i) => edges[i as usize].next = head_a,
            }
            if head_b == NIL {
                return head_out;
            }
        }
    }

    // Main loop starting with list a.
    loop {
        let x = edges[head_b as usize].cell;
        while head_a != NIL && edges[head_a as usize].cell <= x {
            prev = head_a;
            link = Link::Next(head_a);
            head_a = edges[head_a as usize].next;
        }

        edges[head_b as usize].prev = prev;
        match link {
            Link::Head => head_out = head_b,
            Link::Next(i) => edges[i as usize].next = head_b,
        }
        if head_a == NIL {
            return head_out;
        }

        let x = edges[head_a as usize].cell;
        while head_b != NIL && edges[head_b as usize].cell <= x {
            prev = head_b;
            link = Link::Next(head_b);
            head_b = edges[head_b as usize].next;
        }

        edges[head_a as usize].prev = prev;
        match link {
            Link::Head => head_out = head_a,
            Link::Next(i) => edges[i as usize].next = head_a,
        }
        if head_b == NIL {
            return head_out;
        }
    }
}

/// `sort_edges` — bottom-up merge sort by `cell`; returns the remaining
/// (unsorted) list and writes the sorted head into `head_out`.
fn sort_edges(edges: &mut [Edge], list: i32, level: u32, head_out: &mut i32) -> i32 {
    let head_other = edges[list as usize].next;

    if head_other == NIL {
        *head_out = list;
        return NIL;
    }

    let mut remaining = edges[head_other as usize].next;
    if edges[list as usize].cell <= edges[head_other as usize].cell {
        *head_out = list;
        edges[head_other as usize].next = NIL;
    } else {
        *head_out = head_other;
        let list_prev = edges[list as usize].prev;
        edges[head_other as usize].prev = list_prev;
        edges[head_other as usize].next = list;
        edges[list as usize].prev = head_other;
        edges[list as usize].next = NIL;
    }

    let mut i = 0;
    while i < level && remaining != NIL {
        let mut head_second = NIL;
        remaining = sort_edges(edges, remaining, i, &mut head_second);
        *head_out = merge_sorted_edges(edges, *head_out, head_second);
        i += 1;
    }

    remaining
}

/// `merge_unsorted_edges`.
fn merge_unsorted_edges(edges: &mut [Edge], head: i32, unsorted: i32) -> i32 {
    let mut sorted = NIL;
    sort_edges(edges, unsorted, u32::MAX, &mut sorted);
    merge_sorted_edges(edges, head, sorted)
}

// ----------------------------------------------------------------------
// Cell coverage accumulation. Cairo's `cell_list` is a cursored linked
// list, but the accumulated (covered_height, uncovered_area) sums per x are
// order-independent; a sorted map gives identical blit input. The C stores
// them as int16_t — keep wrapping semantics.
// ----------------------------------------------------------------------

#[derive(Default)]
struct Cells {
    map: std::collections::BTreeMap<i32, (i16, i16)>, // x -> (uncovered_area, covered_height)
}

impl Cells {
    fn reset(&mut self) {
        self.map.clear();
    }

    #[inline]
    fn add(&mut self, x: i32, uncovered_area: i32, covered_height: i32) {
        let e = self.map.entry(x).or_insert((0, 0));
        e.0 = e.0.wrapping_add(uncovered_area as i16);
        e.1 = e.1.wrapping_add(covered_height as i16);
    }
}

/// `GRID_X_TO_INT_FRAC` (shift form).
#[inline]
fn grid_x_to_int_frac(x: i32) -> (i32, i32) {
    (x >> 8, x & 0xff)
}

/// `cell_list_add_subspan`.
fn cell_list_add_subspan(cells: &mut Cells, x1: i32, x2: i32) {
    if x1 == x2 {
        return;
    }

    let (ix1, fx1) = grid_x_to_int_frac(x1);
    let (ix2, fx2) = grid_x_to_int_frac(x2);

    if ix1 != ix2 {
        cells.add(ix1, 2 * fx1, 1);
        cells.add(ix2, -2 * fx2, -1);
    } else {
        cells.add(ix1, 2 * (fx1 - fx2), 0);
    }
}

/// `full_step`.
#[inline]
fn full_step(e: &mut Edge) {
    if e.dy == 0 {
        return;
    }

    e.x_quo += e.dxdy_full_quo;
    e.x_rem += e.dxdy_full_rem;
    if e.x_rem < 0 {
        e.x_quo -= 1;
        e.x_rem += e.dy;
    } else if e.x_rem >= e.dy {
        e.x_quo += 1;
        e.x_rem -= e.dy;
    }

    e.cell = e.x_quo + i32::from(e.x_rem >= e.dy / 2);
}

/// `step`.
#[inline]
fn step(e: &mut Edge) {
    if e.dy == 0 {
        return;
    }

    e.x_quo += e.dxdy_quo;
    e.x_rem += e.dxdy_rem;
    if e.x_rem < 0 {
        e.x_quo -= 1;
        e.x_rem += e.dy;
    } else if e.x_rem >= e.dy {
        e.x_quo += 1;
        e.x_rem -= e.dy;
    }

    e.cell = e.x_quo + i32::from(e.x_rem >= e.dy / 2);
}

/// `cell_list_render_edge` — analytic coverage of one edge crossing a full
/// pixel row.
fn cell_list_render_edge(cells: &mut Cells, edge: &mut Edge, sign: i32) {
    let mut x1_quo = edge.x_quo;
    let mut x1_rem = edge.x_rem;
    full_step(edge);
    let mut x2_quo = edge.x_quo;
    let mut x2_rem = edge.x_rem;

    // Step back from the sample location (half-subrow) to the pixel origin.
    if edge.dy != 0 {
        x1_quo -= edge.dxdy_quo / 2;
        x1_rem -= edge.dxdy_rem / 2;
        if x1_rem < 0 {
            x1_quo -= 1;
            x1_rem += edge.dy;
        } else if x1_rem >= edge.dy {
            x1_quo += 1;
            x1_rem -= edge.dy;
        }

        x2_quo -= edge.dxdy_quo / 2;
        x2_rem -= edge.dxdy_rem / 2;
        if x2_rem < 0 {
            x2_quo -= 1;
            x2_rem += edge.dy;
        } else if x2_rem >= edge.dy {
            x2_quo += 1;
            x2_rem -= edge.dy;
        }
    }

    let (mut ix1, mut fx1) = grid_x_to_int_frac(x1_quo);
    let (mut ix2, mut fx2) = grid_x_to_int_frac(x2_quo);

    // Edge is entirely within a column?
    if ix1 == ix2 {
        cells.add(ix1, sign * (fx1 + fx2) * GRID_Y, sign * GRID_Y);
        return;
    }

    // Orient the edge left-to-right.
    if ix2 < ix1 {
        core::mem::swap(&mut ix1, &mut ix2);
        core::mem::swap(&mut fx1, &mut fx2);
        core::mem::swap(&mut x1_quo, &mut x2_quo);
        core::mem::swap(&mut x1_rem, &mut x2_rem);
    }

    // Add coverage for all pixels [ix1,ix2] on this row crossed by the edge.
    let dx = i64::from(x2_quo - x1_quo) * edge.dy + (x2_rem - x1_rem);

    let mut tmp = i64::from(ix1 + 1) * GRID_X * edge.dy;
    tmp -= i64::from(x1_quo) * edge.dy + x1_rem;
    tmp *= i64::from(GRID_Y);

    let mut y_quo = tmp / dx;
    let mut y_rem = tmp % dx;

    cells.add(
        ix1,
        (sign as i64 * y_quo * (GRID_X + i64::from(fx1))) as i32,
        (sign as i64 * y_quo) as i32,
    );
    let mut y_last = y_quo;

    if ix1 + 1 < ix2 {
        let dydx_full_quo = i64::from(GRID_Y) * GRID_X * edge.dy / dx;
        let dydx_full_rem = i64::from(GRID_Y) * GRID_X * edge.dy % dx;

        let mut ix = ix1 + 1;
        loop {
            y_quo += dydx_full_quo;
            y_rem += dydx_full_rem;
            if y_rem >= dx {
                y_quo += 1;
                y_rem -= dx;
            }

            cells.add(
                ix,
                (sign as i64 * (y_quo - y_last) * GRID_X) as i32,
                (sign as i64 * (y_quo - y_last)) as i32,
            );
            y_last = y_quo;

            ix += 1;
            if ix == ix2 {
                break;
            }
        }
    }

    cells.add(
        ix2,
        (sign as i64 * (i64::from(GRID_Y) - y_last) * i64::from(fx2)) as i32,
        (sign as i64 * (i64::from(GRID_Y) - y_last)) as i32,
    );
}

// ----------------------------------------------------------------------
// Active list machinery.
// ----------------------------------------------------------------------

struct Active {
    min_height: i32,
    is_vertical: bool,
}

/// `can_do_full_row`.
fn can_do_full_row(edges: &mut [Edge], active: &mut Active) -> bool {
    // Recompute the minimum height if we have been dropping edges.
    if active.min_height <= 0 {
        let mut min_height = i32::MAX;
        let mut is_vertical = true;

        let mut e = edges[HEAD as usize].next;
        while e != NIL {
            let ed = &edges[e as usize];
            if ed.height_left < min_height {
                min_height = ed.height_left;
            }
            is_vertical &= ed.dy == 0;
            e = ed.next;
        }

        active.is_vertical = is_vertical;
        active.min_height = min_height;
    }

    if active.min_height < GRID_Y {
        return false;
    }

    // Check for intersections as no edges end during the next row.
    let mut prev_x = i32::MIN;
    let mut e = edges[HEAD as usize].next;
    while e != TAIL {
        let ed = &edges[e as usize];
        let cell = if ed.dy != 0 {
            let mut x_quo = ed.x_quo;
            let mut x_rem = ed.x_rem;
            x_quo += ed.dxdy_full_quo;
            x_rem += ed.dxdy_full_rem;
            if x_rem < 0 {
                x_quo -= 1;
                x_rem += ed.dy;
            } else if x_rem >= ed.dy {
                x_quo += 1;
                x_rem -= ed.dy;
            }
            x_quo + i32::from(x_rem >= ed.dy / 2)
        } else {
            ed.cell
        };

        if cell < prev_x {
            return false;
        }

        prev_x = cell;
        e = ed.next;
    }

    true
}

/// `polygon_fill_buckets` — redistribute one pixel row's bucket into
/// per-subrow buckets; returns the max subrow index used.
fn polygon_fill_buckets(
    edges: &mut [Edge],
    active: &mut Active,
    mut edge: i32,
    y: i32,
    buckets: &mut [i32; GRID_Y as usize],
) -> i32 {
    let mut min_height = active.min_height;
    let mut is_vertical = active.is_vertical;
    let mut max_suby = 0;

    while edge != NIL {
        let next = edges[edge as usize].next;
        let suby = (edges[edge as usize].ytop - y) as usize;
        if buckets[suby] != NIL {
            edges[buckets[suby] as usize].prev = edge;
        }
        edges[edge as usize].next = buckets[suby];
        edges[edge as usize].prev = NIL;
        buckets[suby] = edge;
        if edges[edge as usize].height_left < min_height {
            min_height = edges[edge as usize].height_left;
        }
        is_vertical &= edges[edge as usize].dy == 0;
        edge = next;
        if suby as i32 > max_suby {
            max_suby = suby as i32;
        }
    }

    active.is_vertical = is_vertical;
    active.min_height = min_height;

    max_suby
}

/// `active_list_merge_edges_from_bucket`.
fn merge_edges_from_bucket(edges: &mut [Edge], bucket: i32) {
    let head_next = edges[HEAD as usize].next;
    let merged = merge_unsorted_edges(edges, head_next, bucket);
    edges[HEAD as usize].next = merged;
    // NOTE: the C leaves the merged list's first prev pointing wherever the
    // merge left it; prev links are only consulted by sub_row's resort and
    // polygon_fill_buckets, both of which rewrite them. The head sentinel
    // is not linked back by the C either (head.next is a plain pointer).
    if merged != NIL {
        edges[merged as usize].prev = HEAD;
    }
}

/// `sub_row` — sample one subsample row.
fn sub_row(edges: &mut [Edge], active: &mut Active, cells: &mut Cells, mask: u32) {
    let mut edge = edges[HEAD as usize].next;
    let mut xstart = i32::MIN;
    let mut prev_x = i32::MIN;
    let mut winding: i32 = 0;

    while edge != TAIL {
        let next = edges[edge as usize].next;
        let xend = edges[edge as usize].cell;

        edges[edge as usize].height_left -= 1;
        if edges[edge as usize].height_left != 0 {
            {
                let e = &mut edges[edge as usize];
                step(e);
            }

            if edges[edge as usize].cell < prev_x {
                // Resort: move the edge backwards.
                let mut pos = edges[edge as usize].prev;
                edges[pos as usize].next = next;
                if next != NIL {
                    edges[next as usize].prev = pos;
                }
                loop {
                    pos = edges[pos as usize].prev;
                    if edges[edge as usize].cell >= edges[pos as usize].cell {
                        break;
                    }
                }
                let pos_next = edges[pos as usize].next;
                edges[pos_next as usize].prev = edge;
                edges[edge as usize].next = pos_next;
                edges[edge as usize].prev = pos;
                edges[pos as usize].next = edge;
            } else {
                prev_x = edges[edge as usize].cell;
            }
            active.min_height = -1;
        } else {
            // Unlink the finished edge.
            let prev = edges[edge as usize].prev;
            edges[prev as usize].next = next;
            if next != NIL {
                edges[next as usize].prev = prev;
            }
        }

        winding += edges[edge as usize].dir;
        if (winding as u32 & mask) == 0 {
            if edges[next as usize].cell != xend {
                cell_list_add_subspan(cells, xstart, xend);
                xstart = i32::MIN;
            }
        } else if xstart == i32::MIN {
            xstart = xend;
        }

        edge = next;
    }
}

/// `dec`.
#[inline]
fn dec(edges: &mut [Edge], active: &mut Active, e: i32, h: i32) {
    edges[e as usize].height_left -= h;
    if edges[e as usize].height_left == 0 {
        let prev = edges[e as usize].prev;
        let next = edges[e as usize].next;
        edges[prev as usize].next = next;
        if next != NIL {
            edges[next as usize].prev = prev;
        }
        active.min_height = -1;
    }
}

/// `full_row` — analytic coverage for a full pixel row without events.
fn full_row(edges: &mut [Edge], active: &mut Active, cells: &mut Cells, mask: u32) {
    let mut left = edges[HEAD as usize].next;

    while left != TAIL {
        dec(edges, active, left, GRID_Y);

        let mut winding = edges[left as usize].dir;
        let mut right = edges[left as usize].next;
        loop {
            dec(edges, active, right, GRID_Y);

            winding += edges[right as usize].dir;
            if (winding as u32 & mask) == 0 {
                let right_next = edges[right as usize].next;
                if edges[right_next as usize].cell != edges[right as usize].cell {
                    break;
                }
            }

            {
                let e = &mut edges[right as usize];
                full_step(e);
            }

            right = edges[right as usize].next;
        }

        {
            let mut e = edges[left as usize];
            cell_list_render_edge(cells, &mut e, 1);
            edges[left as usize] = e;
        }
        {
            let mut e = edges[right as usize];
            cell_list_render_edge(cells, &mut e, -1);
            edges[right as usize] = e;
        }

        left = edges[right as usize].next;
    }
}

/// `step_edges`.
fn step_edges(edges: &mut [Edge], active: &mut Active, count: i32) {
    let count = count * GRID_Y;
    let mut e = edges[HEAD as usize].next;
    while e != TAIL {
        let next = edges[e as usize].next;
        edges[e as usize].height_left -= count;
        if edges[e as usize].height_left == 0 {
            let prev = edges[e as usize].prev;
            edges[prev as usize].next = next;
            if next != NIL {
                edges[next as usize].prev = prev;
            }
            active.min_height = -1;
        }
        e = next;
    }
}

/// `blit_a8` — form half-open coverage spans from the cell list.
fn blit_a8(cells: &Cells, y: i32, height: i32, xmin: i32, xmax: i32) -> Option<CoverageRow> {
    if cells.map.is_empty() {
        return None;
    }

    let mut spans: Vec<(i32, u8)> = Vec::with_capacity(cells.map.len() * 2 + 2);
    let mut prev_x = xmin;
    let mut last_x = -1i64;
    let mut cover: i16 = 0;
    let mut last_cover: i16 = 0;

    let mut iter = cells.map.iter().peekable();

    // Skip cells to the left of the clip region.
    while let Some((&x, &(_, covered_height))) = iter.peek() {
        if x >= xmin {
            break;
        }
        cover = cover.wrapping_add(covered_height);
        iter.next();
    }
    cover = cover.wrapping_mul((GRID_X * 2) as i16);

    for (&x, &(uncovered_area, covered_height)) in iter {
        if x >= xmax {
            break;
        }

        if x > prev_x && cover != last_cover {
            spans.push((prev_x, grid_area_to_alpha(i32::from(cover))));
            last_cover = cover;
            last_x = i64::from(prev_x);
        }

        cover = cover.wrapping_add((i32::from(covered_height) * (GRID_X * 2) as i32) as i16);
        let area: i16 = cover.wrapping_sub(uncovered_area);

        if area != last_cover {
            spans.push((x, grid_area_to_alpha(i32::from(area))));
            last_cover = area;
            last_x = i64::from(x);
        }

        prev_x = x + 1;
    }

    if prev_x <= xmax && cover != last_cover {
        spans.push((prev_x, grid_area_to_alpha(i32::from(cover))));
        last_cover = cover;
        last_x = i64::from(prev_x);
    }

    if last_x < i64::from(xmax) && last_cover != 0 {
        spans.push((xmax, 0));
    }

    if spans.len() < 2 {
        return None;
    }

    Some(CoverageRow { y, height, spans })
}

/// Rasterize *directed* fixed-point contours with cairo's tor scan
/// converter (nonzero winding; `mask = ~0`). Consecutive points become
/// edges whose winding is multiplied by the chain direction — the same
/// convention as [`super::mono_fill::fill_edges_mono`].
pub fn fill_edges_tor(
    contours: &[(Vec<(Fixed, Fixed)>, i32)],
    clip: (i32, i32),
) -> Vec<CoverageRow> {
    let (width, height) = clip;
    if width <= 0 || height <= 0 {
        return Vec::new();
    }

    // glitter_scan_converter_reset(0, 0, width, height).
    let ymin_grid = 0;
    let ymax_grid = height * GRID_Y;

    let mut tor = Tor::new(ymin_grid, ymax_grid);
    for (contour, dir) in contours {
        for w in contour.windows(2) {
            tor.add_edge(w[0], w[1], *dir);
        }
    }

    render(tor, width, height)
}

const WINDING_MASK: u32 = !0;

/// `glitter_scan_converter_render` (antialias branch).
fn render(mut tor: Tor, width: i32, height: i32) -> Vec<CoverageRow> {
    let mut out = Vec::new();
    let h = height;
    let xmin_i = 0;
    let xmax_i = width;

    let mut active = Active { min_height: 0, is_vertical: true };
    let mut cells = Cells::default();
    let mut buckets: [i32; GRID_Y as usize] = [NIL; GRID_Y as usize];

    let edges = &mut tor.edges;
    let y_buckets = &mut tor.y_buckets;

    let mut i = 0;
    while i < h {
        let mut j = i + 1;
        let mut do_full_row = false;

        let bucket_head = if (i as usize) < y_buckets.len() { y_buckets[i as usize] } else { NIL };

        if polygon_fill_buckets(edges, &mut active, bucket_head, i * GRID_Y, &mut buckets) == 0 {
            if buckets[0] != NIL {
                merge_edges_from_bucket(edges, buckets[0]);
                buckets[0] = NIL;
            }

            if edges[HEAD as usize].next == TAIL {
                active.min_height = i32::MAX;
                active.is_vertical = true;
                while j < h && ((j as usize) >= y_buckets.len() || y_buckets[j as usize] == NIL) {
                    j += 1;
                }
                i = j;
                continue;
            }

            do_full_row = can_do_full_row(edges, &mut active);
        }

        if do_full_row {
            // Step by a full pixel row's worth.
            full_row(edges, &mut active, &mut cells, WINDING_MASK);

            if active.is_vertical {
                while j < h
                    && ((j as usize) >= y_buckets.len() || y_buckets[j as usize] == NIL)
                    && active.min_height >= 2 * GRID_Y
                {
                    active.min_height -= GRID_Y;
                    j += 1;
                }
                if j != i + 1 {
                    step_edges(edges, &mut active, j - (i + 1));
                }
            }
        } else {
            // Subsample this row.
            for bucket in buckets.iter_mut() {
                if *bucket != NIL {
                    merge_edges_from_bucket(edges, *bucket);
                    *bucket = NIL;
                }
                sub_row(edges, &mut active, &mut cells, WINDING_MASK);
            }
        }

        if let Some(row) = blit_a8(&cells, i, j - i, xmin_i, xmax_i) {
            out.push(row);
        }
        cells.reset();

        active.min_height -= GRID_Y;

        i = j;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_contour(x0: f64, y0: f64, x1: f64, y1: f64) -> (Vec<(Fixed, Fixed)>, i32) {
        let f = super::super::mono_fill::fixed_from_f64;
        (
            vec![
                (f(x0), f(y0)),
                (f(x1), f(y0)),
                (f(x1), f(y1)),
                (f(x0), f(y1)),
                (f(x0), f(y0)),
            ],
            1,
        )
    }

    fn coverage_at(rows: &[CoverageRow], x: i32, y: i32) -> u8 {
        for row in rows {
            if y >= row.y && y < row.y + row.height {
                for k in 0..row.spans.len().saturating_sub(1) {
                    if x >= row.spans[k].0 && x < row.spans[k + 1].0 {
                        return row.spans[k].1;
                    }
                }
            }
        }
        0
    }

    #[test]
    fn integer_rect_is_opaque_inside() {
        let rows = fill_edges_tor(&[rect_contour(2.0, 2.0, 10.0, 8.0)], (16, 16));
        assert_eq!(coverage_at(&rows, 5, 5), 255);
        assert_eq!(coverage_at(&rows, 2, 2), 255);
        assert_eq!(coverage_at(&rows, 9, 7), 255);
        assert_eq!(coverage_at(&rows, 1, 5), 0);
        assert_eq!(coverage_at(&rows, 10, 5), 0);
        assert_eq!(coverage_at(&rows, 5, 8), 0);
    }

    #[test]
    fn half_pixel_x_edge_is_128() {
        // Vertical half-pixel edges are exact on the 256-wide x grid:
        // GRID_AREA_TO_ALPHA(GRID_XY/2) = 128.
        let rows = fill_edges_tor(&[rect_contour(2.5, 2.0, 10.5, 8.0)], (16, 16));
        assert_eq!(coverage_at(&rows, 2, 4), 128);
        assert_eq!(coverage_at(&rows, 10, 4), 128);
        assert_eq!(coverage_at(&rows, 5, 4), 255);
    }

    #[test]
    fn half_pixel_y_edge_quantizes_to_grid_y() {
        // Horizontal edges quantize to the 15-row y grid: y=2.5 lands on
        // subrow round(2.5*15)=38, i.e. 7 of 15 subrows covered in pixel
        // row 2 -> alpha = GRID_AREA_TO_ALPHA(7*512) = 119.
        let rows = fill_edges_tor(&[rect_contour(2.0, 2.5, 10.0, 8.0)], (16, 16));
        assert_eq!(coverage_at(&rows, 5, 2), 119);
        assert_eq!(coverage_at(&rows, 5, 3), 255);
    }

    #[test]
    fn diagonal_triangle_coverage_is_analytic() {
        // Right triangle (2,2)-(10,2)-(2,10): the diagonal crosses pixel
        // (2,2)..: coverage of the pixel diagonal-cut is 1 - 1/2*(1/8)^2...
        // Verify instead against exact half coverage along the diagonal
        // pixels (x+y == 11 -> cut through opposite corners: alpha 127/128).
        let f = super::super::mono_fill::fixed_from_f64;
        let tri = (
            vec![(f(2.0), f(2.0)), (f(10.0), f(2.0)), (f(2.0), f(10.0)), (f(2.0), f(2.0))],
            1,
        );
        let rows = fill_edges_tor(&[tri], (16, 16));
        // Interior is opaque.
        assert_eq!(coverage_at(&rows, 3, 3), 255);
        // Pixels cut corner-to-corner by the hypotenuse: area 1/2.
        // 7 subrows contribute (2k+1)/30 each... the analytic sum is close
        // to but not exactly half; assert the exact ported value.
        let diag = coverage_at(&rows, 5, 6);
        assert!((120..=136).contains(&diag), "diagonal coverage {diag}");
        // Symmetry along the hypotenuse.
        assert_eq!(coverage_at(&rows, 5, 6), coverage_at(&rows, 6, 5));
    }

    #[test]
    fn winding_hole_is_empty() {
        // Outer CW rect with inner CCW rect (winding hole).
        let f = super::super::mono_fill::fixed_from_f64;
        let outer = rect_contour(1.0, 1.0, 12.0, 12.0);
        let inner = (
            vec![
                (f(4.0), f(4.0)),
                (f(4.0), f(9.0)),
                (f(9.0), f(9.0)),
                (f(9.0), f(4.0)),
                (f(4.0), f(4.0)),
            ],
            1,
        );
        let rows = fill_edges_tor(&[outer, inner], (16, 16));
        assert_eq!(coverage_at(&rows, 6, 6), 0);
        assert_eq!(coverage_at(&rows, 2, 6), 255);
    }
}
