//! Table layout (CSS 2.2 section 17): grid formation with colspan/rowspan (row groups
//! reordered thead/tbody/tfoot), automatic and fixed column width algorithms, border-spacing,
//! the separated and (approximate) collapsing border models, row heights with baseline
//! alignment, rowspans, cell vertical-align, captions, row/row-group backgrounds, and
//! `visibility: collapse` rows.
//!
//! Collapsing borders: each grid line takes the widest adjacent cell/row-group/table border
//! (style precedence by width only, colors from the winning side); cells are laid out with
//! half-width borders and painted with the full collapsed widths centered on the grid lines.
use crate::boxtree::{BoxId, BoxKind};
use crate::flow::{box_frag, edges, Engine};
use crate::{FragKind, Fragment, Level};
use aeris_style::{BorderStyle, ComputedStyle, Display, Lpa, Rgba, VerticalAlign};
use std::rc::Rc;

struct Cell {
    b: BoxId,
    row: usize,
    col: usize,
    colspan: usize,
    rowspan: usize,
}

struct Grid {
    /// Row boxes in display order and their row group.
    rows: Vec<(BoxId, BoxId)>,
    cells: Vec<Cell>,
    ncols: usize,
    /// Column boxes per column index (from col/colgroup), if any.
    cols: Vec<Option<BoxId>>,
    captions: Vec<BoxId>,
}

impl Engine<'_> {
    fn table_grid(&self, b: BoxId) -> Grid {
        let kids = self.t.get(b).children.clone();
        let mut groups: Vec<BoxId> = vec![];
        let mut heads = vec![];
        let mut foots = vec![];
        let mut captions = vec![];
        let mut cols: Vec<Option<BoxId>> = vec![];
        for k in kids {
            let x = self.t.get(k);
            match x.kind {
                BoxKind::TableRowGroup => match x.style.display {
                    Display::TableHeaderGroup if heads.is_empty() => heads.push(k),
                    Display::TableFooterGroup if foots.is_empty() => foots.push(k),
                    _ => groups.push(k),
                },
                BoxKind::TableCaption => captions.push(k),
                BoxKind::TableColumnGroup => {
                    let cs = x.children.clone();
                    if cs.is_empty() {
                        for _ in 0..x.span.0 {
                            cols.push(Some(k));
                        }
                    }
                    for c in cs {
                        for _ in 0..self.t.get(c).span.0 {
                            cols.push(Some(c));
                        }
                    }
                }
                BoxKind::TableColumn => {
                    for _ in 0..x.span.0 {
                        cols.push(Some(k));
                    }
                }
                _ => {}
            }
        }
        let ordered: Vec<BoxId> = heads.into_iter().chain(groups).chain(foots).collect();
        let mut rows = vec![];
        let mut cells = vec![];
        let mut occupied: Vec<Vec<bool>> = vec![];
        let mut ncols = 0usize;
        for g in ordered {
            let group_start = rows.len();
            let grows: Vec<BoxId> = self.t.get(g).children.clone();
            let group_rows = grows.len();
            for (ri, r) in grows.into_iter().enumerate() {
                let row = rows.len();
                rows.push((r, g));
                while occupied.len() <= row {
                    occupied.push(vec![]);
                }
                let mut col = 0usize;
                for c in self.t.get(r).children.clone() {
                    if self.t.get(c).kind != BoxKind::TableCell {
                        continue;
                    }
                    while occupied[row].get(col).copied().unwrap_or(false) {
                        col += 1;
                    }
                    let (cs, rs) = self.t.get(c).span;
                    let cs = cs.max(1) as usize;
                    let remaining = group_rows - ri;
                    let rs = if rs == 0 {
                        remaining
                    } else {
                        (rs as usize).min(remaining)
                    }
                    .max(1);
                    for dr in 0..rs {
                        while occupied.len() <= row + dr {
                            occupied.push(vec![]);
                        }
                        let o = &mut occupied[row + dr];
                        if o.len() < col + cs {
                            o.resize(col + cs, false);
                        }
                        for dc in 0..cs {
                            o[col + dc] = true;
                        }
                    }
                    cells.push(Cell {
                        b: c,
                        row,
                        col,
                        colspan: cs,
                        rowspan: rs,
                    });
                    col += cs;
                    ncols = ncols.max(col);
                }
            }
            let _ = group_start;
        }
        ncols = ncols.max(cols.len());
        cols.resize(ncols, None);
        Grid {
            rows,
            cells,
            ncols,
            cols,
            captions,
        }
    }

    fn spacing(&self, s: &ComputedStyle) -> (f32, f32) {
        if s.border_collapse {
            (0.0, 0.0)
        } else {
            s.border_spacing
        }
    }

    /// Per-column (min, max) widths and whether the column has a fixed width.
    fn column_widths(
        &mut self,
        b: BoxId,
        g: &Grid,
        table_w: Option<f32>,
    ) -> Vec<(f32, f32, bool, Option<f32>)> {
        let mut cols: Vec<(f32, f32, bool, Option<f32>)> = vec![(0.0, 0.0, false, None); g.ncols];
        let s = self.style(b);
        let collapse = s.border_collapse;
        for (i, c) in g.cols.iter().enumerate() {
            if let Some(cb) = c {
                let cs = self.style(*cb);
                if let Some(w) = cs.width.resolve(None) {
                    cols[i] = (w, w, true, None);
                } else if let Lpa::Percent(p) = cs.width {
                    cols[i].3 = Some(p);
                }
            }
        }
        let mut spanning = vec![];
        for c in &g.cells {
            let cs = self.style(c.b);
            let (mut mn, mut mx) = self.intrinsic_outer(c.b);
            if collapse {
                // Approximation: collapsed borders count fully in the cell's width.
            }
            let fixed = cs.width.resolve(None);
            if let Some(w) = fixed {
                let w = if cs.border_box_sizing {
                    w
                } else {
                    w + edges(&cs, 0.0).0.h()
                };
                mx = w.max(mn);
                mn = mn.max(0.0);
            }
            if c.colspan == 1 {
                let col = &mut cols[c.col];
                col.0 = col.0.max(mn);
                col.1 = col.1.max(mx);
                if fixed.is_some() {
                    col.2 = true;
                    col.1 = col.1.max(mx);
                }
                if let Lpa::Percent(p) = cs.width {
                    col.3 = Some(col.3.unwrap_or(0.0).max(p));
                }
            } else {
                spanning.push((c.col, c.colspan, mn, mx));
            }
        }
        let (hs, _) = self.spacing(&s);
        spanning.sort_by_key(|x| x.1);
        for (c0, n, mn, mx) in spanning {
            let span_sp = hs * (n - 1) as f32;
            let cur_min: f32 = cols[c0..c0 + n].iter().map(|c| c.0).sum::<f32>() + span_sp;
            let cur_max: f32 = cols[c0..c0 + n].iter().map(|c| c.1).sum::<f32>() + span_sp;
            if mn > cur_min {
                let extra = mn - cur_min;
                let total_max: f32 = cols[c0..c0 + n].iter().map(|c| c.1).sum();
                for c in &mut cols[c0..c0 + n] {
                    let share = if total_max > 0.0 {
                        c.1 / total_max
                    } else {
                        1.0 / n as f32
                    };
                    c.0 += extra * share;
                    c.1 = c.1.max(c.0);
                }
            }
            if mx > cur_max {
                let extra = mx - cur_max;
                let total_max: f32 = cols[c0..c0 + n].iter().map(|c| c.1).sum();
                for c in &mut cols[c0..c0 + n] {
                    let share = if total_max > 0.0 {
                        c.1 / total_max
                    } else {
                        1.0 / n as f32
                    };
                    c.1 += extra * share;
                }
            }
        }
        let _ = table_w;
        cols
    }

    pub fn table_intrinsic(&mut self, b: BoxId) -> (f32, f32) {
        let g = self.table_grid(b);
        let s = self.style(b);
        let (hs, _) = self.spacing(&s);
        let cols = self.column_widths(b, &g, None);
        let sp = if g.ncols > 0 {
            hs * (g.ncols + 1) as f32
        } else {
            0.0
        };
        let mut mn: f32 = cols.iter().map(|c| c.0).sum::<f32>() + sp;
        let mut mx: f32 = cols.iter().map(|c| c.1).sum::<f32>() + sp;
        for cap in &g.captions {
            let (a, _) = self.intrinsic_outer(*cap);
            mn = mn.max(a);
            mx = mx.max(a);
        }
        if s.border_collapse {
            let (l, r) = (s.border_width[3] / 2.0, s.border_width[1] / 2.0);
            // Table borders are part of the collapsed grid; padding does not apply.
            let e = edges(&s, 0.0).0;
            let adj = l + r - e.h();
            mn += adj;
            mx += adj;
        }
        (mn.max(0.0), mx.max(0.0))
    }

    fn collapsed(&self, g: &Grid, b: BoxId) -> Vec<[(f32, BorderStyle, Rgba); 4]> {
        // Per cell: collapsed (width, style, color) for top/right/bottom/left.
        let ts = self.style(b);
        let mut at: std::collections::HashMap<(usize, usize), usize> = Default::default();
        for (i, c) in g.cells.iter().enumerate() {
            for r in c.row..c.row + c.rowspan {
                for k in c.col..c.col + c.colspan {
                    at.insert((r, k), i);
                }
            }
        }
        let nrows = g.rows.len();
        let side =
            |s: &ComputedStyle, i: usize| (s.border_width[i], s.border_style[i], s.border_color[i]);
        let win = |a: (f32, BorderStyle, Rgba), b: (f32, BorderStyle, Rgba)| {
            if a.1 == BorderStyle::Hidden || b.1 == BorderStyle::Hidden {
                return (0.0, BorderStyle::Hidden, a.2);
            }
            if b.0 > a.0 {
                b
            } else {
                a
            }
        };
        let mut out = vec![];
        for c in &g.cells {
            let cs = self.style(c.b);
            let row_s = self.style(g.rows[c.row].0);
            let grp = self.style(g.rows[c.row].1);
            let mut sides = [side(&cs, 0), side(&cs, 1), side(&cs, 2), side(&cs, 3)];
            // A row group's top/bottom borders only compete on the grid lines that
            // bound the group (CSS 2.2 §17.6.2): the top of its first row and the
            // bottom of its last row. Interior lines never inherit them.
            let grp_top_row = g
                .rows
                .iter()
                .position(|(_, gb)| *gb == g.rows[c.row].1)
                .unwrap_or(0);
            let grp_bot_row = g
                .rows
                .iter()
                .rposition(|(_, gb)| *gb == g.rows[c.row].1)
                .unwrap_or(0);
            let top_group = c.row == grp_top_row;
            let bot_group = c.row + c.rowspan - 1 == grp_bot_row;
            // Top
            if c.row == 0 {
                sides[0] = win(sides[0], side(&ts, 0));
                if top_group {
                    sides[0] = win(sides[0], side(&grp, 0));
                }
                sides[0] = win(sides[0], side(&row_s, 0));
            } else if let Some(&o) = at.get(&(c.row - 1, c.col)) {
                // The cell above may belong to the previous group: its bottom border
                // there already carries that group's bottom. Add both groups' boundary
                // borders on the line between them.
                let prev_grp = self.style(g.rows[c.row - 1].1);
                sides[0] = win(sides[0], side(&prev_grp, 2));
                if top_group {
                    sides[0] = win(sides[0], side(&grp, 0));
                }
                sides[0] = win(sides[0], side(&self.style(g.cells[o].b), 2));
                sides[0] = win(sides[0], side(&row_s, 0));
            }
            let last_row = c.row + c.rowspan >= nrows;
            if last_row {
                sides[2] = win(sides[2], side(&ts, 2));
                if bot_group {
                    sides[2] = win(sides[2], side(&grp, 2));
                }
            } else {
                if bot_group {
                    sides[2] = win(sides[2], side(&grp, 2));
                }
                if let Some(&o) = at.get(&(c.row + c.rowspan, c.col)) {
                    sides[2] = win(sides[2], side(&self.style(g.cells[o].b), 0));
                }
            }
            if c.col == 0 {
                sides[3] = win(sides[3], side(&ts, 3));
                // The group's left border runs along the whole left edge (CSS 2.2
                // §17.6.2): it competes on every row's leftmost cell.
                sides[3] = win(sides[3], side(&grp, 3));
                sides[3] = win(sides[3], side(&row_s, 3));
            } else if let Some(&o) = at.get(&(c.row, c.col - 1)) {
                sides[3] = win(sides[3], side(&self.style(g.cells[o].b), 1));
            }
            if c.col + c.colspan >= g.ncols {
                sides[1] = win(sides[1], side(&ts, 1));
                sides[1] = win(sides[1], side(&grp, 1));
                sides[1] = win(sides[1], side(&row_s, 1));
            } else if let Some(&o) = at.get(&(c.row, c.col + c.colspan)) {
                sides[1] = win(sides[1], side(&self.style(g.cells[o].b), 3));
            }
            out.push(sides);
        }
        out
    }

    pub fn layout_table(
        &mut self,
        b: BoxId,
        border_w: f32,
        cbh: Option<f32>,
        level: Level,
    ) -> Fragment {
        let s = self.style(b);
        let g = self.table_grid(b);
        let collapse = s.border_collapse;
        let (e, _) = edges(&s, border_w);
        let (hs, vs) = self.spacing(&s);
        // Collapsed model: table border = half of the outer collapsed borders, no padding.
        let mut coll = vec![];
        let (bl, bt, br, bb, pl, pt, pr, pb) = if collapse {
            coll = self.collapsed(&g, b);
            let mut outer = [0f32; 4];
            for (i, c) in g.cells.iter().enumerate() {
                if c.row == 0 {
                    outer[0] = outer[0].max(coll[i][0].0);
                }
                if c.col + c.colspan >= g.ncols {
                    outer[1] = outer[1].max(coll[i][1].0);
                }
                if c.row + c.rowspan >= g.rows.len() {
                    outer[2] = outer[2].max(coll[i][2].0);
                }
                if c.col == 0 {
                    outer[3] = outer[3].max(coll[i][3].0);
                }
            }
            (
                outer[3] / 2.0,
                outer[0] / 2.0,
                outer[1] / 2.0,
                outer[2] / 2.0,
                0.0,
                0.0,
                0.0,
                0.0,
            )
        } else {
            (
                e.b[3], e.b[0], e.b[1], e.b[2], e.p[3], e.p[0], e.p[1], e.p[2],
            )
        };
        // Column widths.
        let cols = self.column_widths(b, &g, Some(border_w));
        let n = g.ncols;
        let sp_total = if n > 0 { hs * (n + 1) as f32 } else { 0.0 };
        let avail = (border_w - bl - br - pl - pr - sp_total).max(0.0);
        let mut widths: Vec<f32> = cols.iter().map(|c| c.0).collect();
        let sum_min: f32 = cols.iter().map(|c| c.0).sum();
        let sum_max: f32 = cols.iter().map(|c| c.1).sum();
        let fixed_layout = s.table_layout_fixed && s.width != Lpa::Auto;
        if fixed_layout {
            // CSS 2.2 17.5.2.1: widths from columns and the first row only.
            let mut w: Vec<Option<f32>> = vec![None; n];
            for (i, c) in g.cols.iter().enumerate() {
                if let Some(cb) = c {
                    w[i] = self.style(*cb).width.resolve(Some(avail));
                }
            }
            for c in g.cells.iter().filter(|c| c.row == 0) {
                let cs = self.style(c.b);
                if let Some(cw) = cs.width.resolve(Some(avail)) {
                    let ce = edges(&cs, avail).0;
                    let cw = if cs.border_box_sizing {
                        cw
                    } else {
                        cw + ce.h()
                    };
                    let per = (cw - hs * (c.colspan - 1) as f32) / c.colspan as f32;
                    for k in c.col..c.col + c.colspan {
                        if w[k].is_none() {
                            w[k] = Some(per);
                        }
                    }
                }
            }
            let used: f32 = w.iter().flatten().sum();
            let free = w.iter().filter(|x| x.is_none()).count();
            let rest = (avail - used).max(0.0);
            for k in 0..n {
                widths[k] = w[k].unwrap_or(if free > 0 { rest / free as f32 } else { 0.0 });
            }
            let total: f32 = widths.iter().sum();
            if total < avail && free == 0 && total > 0.0 {
                for x in &mut widths {
                    *x *= avail / total;
                }
            }
        } else if n > 0 {
            // Percentage columns first.
            let mut pct_used = 0.0;
            for k in 0..n {
                if let Some(p) = cols[k].3 {
                    widths[k] = (avail * p / 100.0).max(cols[k].0);
                    pct_used += widths[k];
                }
            }
            let others: Vec<usize> = (0..n).filter(|k| cols[*k].3.is_none()).collect();
            let o_min: f32 = others.iter().map(|k| cols[*k].0).sum();
            let o_max: f32 = others.iter().map(|k| cols[*k].1).sum();
            let room = (avail - pct_used).max(0.0);
            if room >= o_max {
                let extra = room - o_max;
                let auto: Vec<usize> = others.iter().copied().filter(|k| !cols[*k].2).collect();
                let pool: Vec<usize> = if auto.is_empty() {
                    others.clone()
                } else {
                    auto
                };
                let pool_max: f32 = pool.iter().map(|k| cols[*k].1).sum();
                for &k in &others {
                    widths[k] = cols[k].1;
                }
                for &k in &pool {
                    widths[k] += if pool_max > 0.0 {
                        extra * cols[k].1 / pool_max
                    } else {
                        extra / pool.len() as f32
                    };
                }
            } else if room >= o_min && o_max > o_min {
                let t = (room - o_min) / (o_max - o_min);
                for &k in &others {
                    widths[k] = cols[k].0 + (cols[k].1 - cols[k].0) * t;
                }
            } else {
                for &k in &others {
                    widths[k] = cols[k].0;
                }
            }
            let _ = (sum_min, sum_max);
        }
        // Column x positions (relative to the table border box).
        let mut col_x = vec![0f32; n + 1];
        let mut x = bl + pl + hs;
        for k in 0..n {
            col_x[k] = x;
            x += widths[k] + hs;
        }
        col_x[n] = x;
        let grid_w = x - hs + hs + pr + br - (bl + pl) + (bl + pl);
        let table_w = border_w.max(grid_w);
        // Lay out cells with their final widths.
        let nrows = g.rows.len();
        let mut cell_frags: Vec<Fragment> = vec![];
        let mut cell_info: Vec<(f32, Option<f32>)> = vec![]; // (height, baseline)
        for (i, c) in g.cells.iter().enumerate() {
            let w: f32 =
                widths[c.col..c.col + c.colspan].iter().sum::<f32>() + hs * (c.colspan - 1) as f32;
            if collapse {
                // Cells are laid out with half-width borders, but their heights are
                // measured around the *full* collapsed width: the row height must
                // include the whole border, not half of it (the other half belongs to
                // the adjacent cell / the neighboring grid line). Zeroing the width
                // here would lose the border from the row height entirely.
                let mut cs = (*self.t.get(c.b).style).clone();
                for k in 0..4 {
                    cs.border_width[k] = coll[i][k].0 / 2.0;
                    cs.border_style[k] = if coll[i][k].0 > 0.0 {
                        BorderStyle::Solid
                    } else {
                        BorderStyle::None
                    };
                }
                self.style_override.insert(c.b, Rc::new(cs));
            }
            let f = self.layout_flow_root(c.b, w, None, None, Level::Block);
            cell_info.push((f.h, f.baseline));
            cell_frags.push(f);
        }
        // Row heights.
        let mut row_h = vec![0f32; nrows];
        let mut row_base = vec![0f32; nrows];
        for (ri, (r, _)) in g.rows.iter().enumerate() {
            let rs = self.style(*r);
            if let Some(h) = rs.height.resolve(cbh) {
                row_h[ri] = h;
            }
        }
        for (i, c) in g.cells.iter().enumerate() {
            let cs = self.style(c.b);
            if let Some(h) = cs.height.resolve(cbh) {
                let ce = edges(&cs, 0.0).0;
                let h = if cs.border_box_sizing { h } else { h + ce.v() };
                cell_info[i].0 = cell_info[i].0.max(h);
            }
            if c.rowspan == 1 {
                let (h, base) = cell_info[i];
                if cs.vertical_align == VerticalAlign::Baseline {
                    let bl = base.unwrap_or(h);
                    row_base[c.row] = row_base[c.row].max(bl);
                }
                row_h[c.row] = row_h[c.row].max(h);
            }
        }
        for (i, c) in g.cells.iter().enumerate() {
            let cs = self.style(c.b);
            if c.rowspan == 1 && cs.vertical_align == VerticalAlign::Baseline {
                let (h, base) = cell_info[i];
                let bl = base.unwrap_or(h);
                row_h[c.row] = row_h[c.row].max(row_base[c.row] + h - bl);
            }
        }
        for (i, c) in g.cells.iter().enumerate() {
            if c.rowspan > 1 {
                let span_h: f32 = row_h[c.row..c.row + c.rowspan].iter().sum::<f32>()
                    + vs * (c.rowspan - 1) as f32;
                if cell_info[i].0 > span_h {
                    row_h[c.row + c.rowspan - 1] += cell_info[i].0 - span_h;
                }
            }
        }
        for (ri, (r, _)) in g.rows.iter().enumerate() {
            if self.style(*r).visibility_collapse {
                row_h[ri] = 0.0;
            }
        }
        // Captions.
        let mut top_caps = vec![];
        let mut bottom_caps = vec![];
        for cap in &g.captions {
            let cs = self.style(*cap);
            let ce = edges(&cs, table_w).0;
            let w = (table_w - ce.m[1] - ce.m[3]).max(0.0);
            let mut f = self.layout_flow_root(*cap, w, None, None, Level::Block);
            f.x = ce.m[3];
            if cs.caption_bottom {
                bottom_caps.push((f, ce.m[0], ce.m[2]));
            } else {
                top_caps.push((f, ce.m[0], ce.m[2]));
            }
        }
        // Specified table height.
        let content_h: f32 = row_h.iter().sum::<f32>()
            + if nrows > 0 {
                vs * (nrows + 1) as f32
            } else {
                0.0
            };
        let spec = s.height.resolve(cbh).map(|h| {
            if s.border_box_sizing {
                h - bt - bb - pt - pb
            } else {
                h
            }
        });
        if let Some(h) = spec {
            if h > content_h && nrows > 0 {
                let extra = (h - content_h) / nrows as f32;
                for r in &mut row_h {
                    *r += extra;
                }
            }
        }
        let mut row_y = vec![0f32; nrows + 1];
        let mut y = bt + pt + vs;
        for ri in 0..nrows {
            row_y[ri] = y;
            y += row_h[ri]
                + if row_h[ri] > 0.0 || !self.style(g.rows[ri].0).visibility_collapse {
                    vs
                } else {
                    0.0
                };
        }
        row_y[nrows] = y;
        let table_h = y - vs + vs + pb + bb;
        let table_h = if nrows == 0 {
            bt + pt + pb + bb + spec.unwrap_or(0.0).max(0.0)
        } else {
            table_h
        };
        // Build fragments: table box > row groups > rows > cells.
        let mut table = box_frag(self.t, b, level, 0.0, 0.0, table_w, table_h);
        if collapse {
            let mut ts = (*s).clone();
            ts.border_width = [0.0; 4];
            if let FragKind::Box { style, .. } = &mut table.kind {
                *style = Rc::new(ts);
            }
        }
        let mut group_frags: Vec<(BoxId, Fragment)> = vec![];
        let mut row_frags: Vec<Fragment> = vec![];
        for (ri, (r, _)) in g.rows.iter().enumerate() {
            let mut rf = box_frag(
                self.t,
                *r,
                Level::Block,
                col_x.first().copied().unwrap_or(0.0),
                row_y[ri],
                (col_x[n] - hs - col_x[0]).max(0.0),
                row_h[ri],
            );
            if collapse {
                // Row borders are folded into the collapsed cell borders; painting
                // the row box's own borders would double-paint every grid line.
                let mut rs = (*self.style(*r)).clone();
                rs.border_width = [0.0; 4];
                if let FragKind::Box { style, .. } = &mut rf.kind {
                    *style = Rc::new(rs);
                }
            }
            row_frags.push(rf);
        }
        for (i, c) in g.cells.iter().enumerate() {
            let mut f = std::mem::replace(
                &mut cell_frags[i],
                Fragment {
                    kind: FragKind::Line,
                    x: 0.0,
                    y: 0.0,
                    w: 0.0,
                    h: 0.0,
                    children: vec![],
                    baseline: None,
                },
            );
            let h =
                row_h[c.row..c.row + c.rowspan].iter().sum::<f32>() + vs * (c.rowspan - 1) as f32;
            let cs = self.style(c.b);
            let content_h = cell_info[i].0;
            let shift = match cs.vertical_align {
                VerticalAlign::Middle => (h - content_h) / 2.0,
                VerticalAlign::Bottom => h - content_h,
                VerticalAlign::Baseline if c.rowspan == 1 => {
                    row_base[c.row] - cell_info[i].1.unwrap_or(content_h)
                }
                _ => 0.0,
            };
            if shift.abs() > 0.0 {
                for k in &mut f.children {
                    k.y += shift.max(0.0);
                }
            }
            f.h = h;
            f.x = col_x[c.col] - col_x[0];
            f.y = 0.0;
            if collapse {
                // The collapsed winner keeps its (width, style, color). For the 3-D
                // styles (inset/outset/groove/ridge) the shading depends on which
                // side of the grid line this cell sits: e.g. an outset top border
                // winning an interior line paints its *bottom* half dark (it is the
                // underside of the cell above's outset bottom). Baking that derived
                // color as Solid here reproduces the browser result; top/left outer
                // edges keep the style so paint derives light from the color.
                let mut ps = (*self.t.get(c.b).style).clone();
                for k in 0..4 {
                    ps.border_width[k] = coll[i][k].0;
                    ps.border_style[k] = coll[i][k].1;
                    ps.border_color[k] = coll[i][k].2;
                }
                // Interior lines: browsers paint the collapsed winner's border
                // color unshaded (3-D shading only applies to the outer edges of
                // the table, where the winning cell side paints light/dark per
                // paint.rs). Forcing Solid here stops paint.rs from shading an
                // interior line whose style happens to be inset/outset/groove.
                let interior = [
                    c.row > 0,
                    c.col + c.colspan < g.ncols,
                    c.row + c.rowspan < g.rows.len(),
                    c.col > 0,
                ];
                for k in 0..4 {
                    if interior[k]
                        && matches!(
                            coll[i][k].1,
                            BorderStyle::Inset
                                | BorderStyle::Outset
                                | BorderStyle::Groove
                                | BorderStyle::Ridge
                        )
                    {
                        ps.border_style[k] = BorderStyle::Solid;
                    }
                }
                // Painted border box spans the full collapsed widths centered on grid lines.
                f.x -= coll[i][3].0 / 2.0;
                f.y -= coll[i][0].0 / 2.0;
                f.w += (coll[i][1].0 + coll[i][3].0) / 2.0;
                f.h += (coll[i][0].0 + coll[i][2].0) / 2.0;
                for k in &mut f.children {
                    k.x += coll[i][3].0 / 2.0;
                    k.y += coll[i][0].0 / 2.0;
                }
                if let FragKind::Box { style, .. } = &mut f.kind {
                    *style = Rc::new(ps);
                }
                self.style_override.remove(&c.b);
            }
            if self.style(g.rows[c.row].0).visibility_collapse {
                continue;
            }
            row_frags[c.row].children.push(f);
        }
        // Group row fragments into row group fragments.
        let mut ri = 0;
        let mut rows_iter = row_frags.into_iter();
        while ri < nrows {
            let gb = g.rows[ri].1;
            let start = ri;
            while ri < nrows && g.rows[ri].1 == gb {
                ri += 1;
            }
            let gy = row_y[start];
            let gh = row_y[ri.min(nrows)] - gy - vs;
            let mut gf = box_frag(
                self.t,
                gb,
                Level::Block,
                col_x.first().copied().unwrap_or(0.0),
                gy,
                (col_x[n] - hs - col_x[0]).max(0.0),
                gh.max(0.0),
            );
            if collapse {
                // Same as rows: the group's borders compete via `collapsed()` and
                // are painted by the cells; the group box itself must not repaint
                // them (that double-painted every boundary line).
                let mut gs = (*self.style(gb)).clone();
                gs.border_width = [0.0; 4];
                if let FragKind::Box { style, .. } = &mut gf.kind {
                    *style = Rc::new(gs);
                }
            }
            for _ in start..ri {
                let mut rf = rows_iter.next().unwrap();
                rf.x -= gf.x;
                rf.y -= gf.y;
                gf.children.push(rf);
            }
            group_frags.push((gb, gf));
        }
        table.children = group_frags.into_iter().map(|(_, f)| f).collect();
        table.baseline = g.rows.first().map(|_| row_y[0] + row_base[0].max(0.0));
        if top_caps.is_empty() && bottom_caps.is_empty() {
            return table;
        }
        // Table wrapper box with captions.
        let mut y = 0.0;
        let mut wrapper = Fragment {
            kind: FragKind::Box {
                node: None,
                name: "anonymous".into(),
                style: Rc::new(s.anonymous_child(Display::Block)),
                level,
            },
            x: 0.0,
            y: 0.0,
            w: table_w,
            h: 0.0,
            children: vec![],
            baseline: None,
        };
        for (mut f, mt, mb) in top_caps {
            f.y = y + mt;
            y += mt + f.h + mb;
            wrapper.children.push(f);
        }
        table.y = y;
        y += table.h;
        let tb = table.baseline.map(|v| v + table.y);
        wrapper.children.push(table);
        for (mut f, mt, mb) in bottom_caps {
            f.y = y + mt;
            y += mt + f.h + mb;
            wrapper.children.push(f);
        }
        wrapper.h = y;
        wrapper.baseline = tb;
        wrapper
    }
}
