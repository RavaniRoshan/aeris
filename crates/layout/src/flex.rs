//! Flexbox layout (CSS Flexible Box Layout 1, section 9): item ordering, flex base and
//! hypothetical sizes with automatic minimum sizes, line breaking (flex-wrap), resolving
//! flexible lengths (grow/shrink with freezing), cross sizes with stretch, align-self and
//! align-content, justify-content and auto margins, row/column and reverse directions,
//! row-gap/column-gap. Baseline alignment is approximated by first baselines in row
//! containers. Writing modes are not supported.
use crate::boxtree::BoxId;
use crate::flow::{edges, Edges, Engine};
use crate::{Fragment, Level};
use aeris_style::{Align, ComputedStyle, FlexDirection, Lpa};
use std::rc::Rc;

struct Item {
    b: BoxId,
    s: Rc<ComputedStyle>,
    e: Edges,
    auto_m: [bool; 4],
    /// Flex base size and hypothetical main size (border-box), outer main margins.
    base: f32,
    hypo: f32,
    min_main: f32,
    max_main: f32,
    target: f32,
    frozen: bool,
    frag: Option<Fragment>,
    cross: f32,
}

impl Engine<'_> {
    pub fn flex_intrinsic(&mut self, b: BoxId) -> (f32, f32) {
        let s = self.style(b);
        let row = matches!(
            s.flex_direction,
            FlexDirection::Row | FlexDirection::RowReverse
        );
        let kids = self.t.get(b).children.clone();
        let gap = s
            .column_gap
            .and_then(|g| g.resolve(Some(0.0)))
            .unwrap_or(0.0);
        let (mut mn, mut mx) = (0.0f32, 0.0f32);
        let mut n = 0;
        for k in kids {
            if self.style(k).out_of_flow() {
                continue;
            }
            let (a, z) = self.intrinsic_outer(k);
            n += 1;
            if row {
                mn = if s.flex_wrap { mn.max(a) } else { mn + a };
                mx += z;
            } else {
                mn = mn.max(a);
                mx = mx.max(z);
            }
        }
        if row && n > 1 {
            mx += gap * (n - 1) as f32;
            if !s.flex_wrap {
                mn += gap * (n - 1) as f32;
            }
        }
        (mn, mx)
    }

    fn main_size_of(&mut self, it: &Item, row: bool, cw: f32, ch: Option<f32>) -> Option<f32> {
        let s = &it.s;
        let (avail, prop) = if row {
            (Some(cw), s.width)
        } else {
            (ch, s.height)
        };
        let adj = |v: f32| {
            if s.border_box_sizing {
                v
            } else if row {
                v + it.e.h()
            } else {
                v + it.e.v()
            }
        };
        match s.flex_basis {
            Lpa::Auto => prop.resolve(avail).map(adj),
            l => l.resolve(avail).map(adj),
        }
    }

    pub fn layout_flex(
        &mut self,
        b: BoxId,
        border_w: f32,
        cbh: Option<f32>,
        stretch_h: Option<f32>,
        level: Level,
    ) -> Fragment {
        let s = self.style(b);
        let (e, _) = edges(&s, border_w);
        let cw = (border_w - e.h()).max(0.0);
        let spec_h = self
            .specified_h(&s, cbh, &e)
            .or(stretch_h.map(|h| (h - e.v()).max(0.0)))
            .map(|h| self.clamp_h(&s, h, cbh, &e));
        let row = matches!(
            s.flex_direction,
            FlexDirection::Row | FlexDirection::RowReverse
        );
        let reverse = matches!(
            s.flex_direction,
            FlexDirection::RowReverse | FlexDirection::ColumnReverse
        );
        let main_gap = if row { s.column_gap } else { s.row_gap }
            .and_then(|g| g.resolve(Some(if row { cw } else { spec_h.unwrap_or(0.0) })))
            .unwrap_or(0.0);
        let cross_gap = if row { s.row_gap } else { s.column_gap }
            .and_then(|g| g.resolve(Some(if row { spec_h.unwrap_or(0.0) } else { cw })))
            .unwrap_or(0.0);
        let mut kids: Vec<BoxId> = self.t.get(b).children.clone();
        let mut placeholders = vec![];
        kids.retain(|k| {
            if self.style(*k).out_of_flow() {
                placeholders.push(*k);
                false
            } else {
                true
            }
        });
        kids.sort_by_key(|k| self.style(*k).order);
        let main_avail = if row { Some(cw) } else { spec_h };
        // Flex base sizes.
        let mut items: Vec<Item> = vec![];
        for k in kids {
            let ks = self.style(k);
            let (ke, auto_m) = edges(&ks, cw);
            let mut it = Item {
                b: k,
                s: ks.clone(),
                e: ke,
                auto_m,
                base: 0.0,
                hypo: 0.0,
                min_main: 0.0,
                max_main: f32::INFINITY,
                target: 0.0,
                frozen: false,
                frag: None,
                cross: 0.0,
            };
            let content_main = |this: &mut Self, it: &Item| -> f32 {
                if row {
                    let (_, mx) = this.intrinsic_content(it.b);
                    mx + it.e.h()
                } else {
                    let w = this.item_cross_width(it, cw);
                    let f = this.layout_bfc_root(it.b, w, None, None);
                    f.h
                }
            };
            let base = match self.main_size_of(&it, row, cw, spec_h) {
                Some(v) => v,
                None => content_main(self, &it),
            };
            // min/max main sizes (automatic minimum: content min size, CSS Flexbox 4.5).
            let (mn_prop, mx_prop) = if row {
                (ks.min_width, ks.max_width)
            } else {
                (ks.min_height, ks.max_height)
            };
            let pad = if row { ke.h() } else { ke.v() };
            let fix = |v: f32| if ks.border_box_sizing { v } else { v + pad };
            it.max_main = mx_prop
                .resolve(main_avail)
                .map(fix)
                .unwrap_or(f32::INFINITY);
            it.min_main = match mn_prop {
                Lpa::Auto => {
                    let visible = ks.overflow_x == aeris_style::Overflow::Visible
                        && ks.overflow_y == aeris_style::Overflow::Visible;
                    if visible {
                        let content_min = if row {
                            self.intrinsic_content(k).0 + ke.h()
                        } else {
                            content_main(self, &it)
                        };
                        let spec = if row {
                            ks.width.resolve(Some(cw))
                        } else {
                            ks.height.resolve(spec_h)
                        }
                        .map(fix);
                        content_min
                            .min(spec.unwrap_or(f32::INFINITY))
                            .min(it.max_main)
                    } else {
                        pad
                    }
                }
                l => l.resolve(main_avail).map(fix).unwrap_or(0.0),
            };
            it.base = base;
            it.hypo = base.min(it.max_main).max(it.min_main).max(pad);
            items.push(it);
        }
        let outer_main = |it: &Item| {
            let (a, z) = if row { (3, 1) } else { (0, 2) };
            it.hypo
                + if it.auto_m[a] { 0.0 } else { it.e.m[a] }
                + if it.auto_m[z] { 0.0 } else { it.e.m[z] }
        };
        // Lines.
        let mut lines: Vec<Vec<usize>> = vec![];
        {
            let mut cur: Vec<usize> = vec![];
            let mut used = 0.0;
            for i in 0..items.len() {
                let om = outer_main(&items[i]);
                let need = if cur.is_empty() {
                    om
                } else {
                    used + main_gap + om
                };
                if s.flex_wrap && !cur.is_empty() && main_avail.is_some_and(|a| need > a + 0.01) {
                    lines.push(std::mem::take(&mut cur));
                    used = om;
                } else {
                    used = need;
                }
                cur.push(i);
            }
            if !cur.is_empty() || lines.is_empty() {
                lines.push(cur);
            }
        }
        // Resolve flexible lengths per line (CSS Flexbox 9.7).
        for line in &lines {
            let avail = match main_avail {
                Some(a) => a,
                None => {
                    line.iter().map(|i| outer_main(&items[*i])).sum::<f32>()
                        + main_gap * line.len().saturating_sub(1) as f32
                }
            };
            let margins = |it: &Item| {
                let (a, z) = if row { (3, 1) } else { (0, 2) };
                (if it.auto_m[a] { 0.0 } else { it.e.m[a] })
                    + if it.auto_m[z] { 0.0 } else { it.e.m[z] }
            };
            let sum_hypo: f32 = line
                .iter()
                .map(|i| items[*i].hypo + margins(&items[*i]))
                .sum::<f32>()
                + main_gap * line.len().saturating_sub(1) as f32;
            let grow = sum_hypo < avail;
            for &i in line {
                let it = &mut items[i];
                it.target = it.base;
                let factor = if grow {
                    it.s.flex_grow
                } else {
                    it.s.flex_shrink
                };
                if factor == 0.0 || (grow && it.base > it.hypo) || (!grow && it.base < it.hypo) {
                    it.frozen = true;
                    it.target = it.hypo;
                } else {
                    it.frozen = false;
                }
            }
            for _ in 0..line.len() + 1 {
                if line.iter().all(|i| items[*i].frozen) {
                    break;
                }
                let used: f32 = line
                    .iter()
                    .map(|i| {
                        let it = &items[*i];
                        margins(it) + if it.frozen { it.target } else { it.base }
                    })
                    .sum::<f32>()
                    + main_gap * line.len().saturating_sub(1) as f32;
                let mut free = avail - used;
                let unfrozen: Vec<usize> =
                    line.iter().copied().filter(|i| !items[*i].frozen).collect();
                let sum_factor: f32 = unfrozen
                    .iter()
                    .map(|i| {
                        if grow {
                            items[*i].s.flex_grow
                        } else {
                            items[*i].s.flex_shrink
                        }
                    })
                    .sum();
                if grow && sum_factor < 1.0 {
                    let initial_free = avail - sum_hypo;
                    free = free
                        .min(initial_free * sum_factor)
                        .max(0.0)
                        .max(free.min(initial_free * sum_factor));
                }
                let scaled_sum: f32 = unfrozen
                    .iter()
                    .map(|i| items[*i].s.flex_shrink * items[*i].base)
                    .sum();
                for &i in &unfrozen {
                    let it = &mut items[i];
                    it.target = if grow {
                        if sum_factor > 0.0 {
                            it.base + free * it.s.flex_grow / sum_factor
                        } else {
                            it.base
                        }
                    } else if scaled_sum > 0.0 {
                        it.base + free * (it.s.flex_shrink * it.base) / scaled_sum
                    } else {
                        it.base
                    };
                }
                // Clamp and freeze violators.
                let mut total_violation = 0.0;
                let mut adj = vec![];
                for &i in &unfrozen {
                    let it = &items[i];
                    let pad = if row { it.e.h() } else { it.e.v() };
                    let c = it.target.min(it.max_main).max(it.min_main).max(pad);
                    total_violation += c - it.target;
                    adj.push((i, c));
                }
                for (i, c) in adj {
                    let it = &mut items[i];
                    let v = c - it.target;
                    if total_violation.abs() < 0.001
                        || (total_violation > 0.0 && v > 0.0)
                        || (total_violation < 0.0 && v < 0.0)
                    {
                        it.frozen = true;
                    }
                    it.target = c;
                }
                if total_violation.abs() < 0.001 {
                    for &i in &unfrozen {
                        items[i].frozen = true;
                    }
                }
            }
        }
        // Lay out items at their main sizes to get hypothetical cross sizes.
        for it in items.iter_mut() {
            let _ = it;
        }
        for i in 0..items.len() {
            let f = if row {
                self.layout_bfc_root(items[i].b, items[i].target, spec_h, None)
            } else {
                let w = self.item_cross_width(&items[i], cw);
                self.layout_bfc_root(items[i].b, w, spec_h, Some(items[i].target))
            };
            items[i].cross = if row { f.h } else { f.w };
            items[i].frag = Some(f);
        }
        let cross_margins = |it: &Item| {
            let (a, z) = if row { (0, 2) } else { (3, 1) };
            (if it.auto_m[a] { 0.0 } else { it.e.m[a] })
                + if it.auto_m[z] { 0.0 } else { it.e.m[z] }
        };
        let container_cross = if row { spec_h } else { Some(cw) };
        // Line cross sizes.
        let mut line_cross: Vec<f32> = lines
            .iter()
            .map(|l| {
                l.iter()
                    .map(|i| items[*i].cross + cross_margins(&items[*i]))
                    .fold(0.0, f32::max)
            })
            .collect();
        if lines.len() == 1 && !s.flex_wrap {
            if let Some(c) = container_cross {
                line_cross[0] = c;
            }
        }
        // align-content distribution.
        let total_cross: f32 =
            line_cross.iter().sum::<f32>() + cross_gap * lines.len().saturating_sub(1) as f32;
        let mut line_pos = vec![0.0f32; lines.len()];
        {
            let free = container_cross.map(|c| c - total_cross).unwrap_or(0.0);
            let n = lines.len() as f32;
            let (mut start, mut between) = (0.0, 0.0);
            if s.flex_wrap {
                match s.align_content {
                    Align::End => start = free,
                    Align::Center => start = free / 2.0,
                    Align::SpaceBetween if n > 1.0 && free > 0.0 => between = free / (n - 1.0),
                    Align::SpaceAround if free > 0.0 => {
                        between = free / n;
                        start = between / 2.0;
                    }
                    Align::SpaceEvenly if free > 0.0 => {
                        between = free / (n + 1.0);
                        start = between;
                    }
                    Align::Normal | Align::Stretch if free > 0.0 => {
                        let add = free / n;
                        for c in &mut line_cross {
                            *c += add;
                        }
                    }
                    _ => {}
                }
            }
            let mut p = start;
            for (k, lc) in line_cross.iter().enumerate() {
                line_pos[k] = p;
                p += lc + cross_gap + between;
            }
        }
        if s.flex_wrap_reverse {
            let total = container_cross.unwrap_or(total_cross);
            for k in 0..lines.len() {
                line_pos[k] = total - line_pos[k] - line_cross[k];
            }
        }
        // Stretch, main-axis placement, cross alignment.
        let mut children = vec![];
        let content_x = e.b[3] + e.p[3];
        let content_y = e.b[0] + e.p[0];
        let mut max_main_used = 0.0f32;
        for (li, line) in lines.iter().enumerate() {
            // Stretch items with auto cross size.
            for &i in line {
                let it = &items[i];
                let align = if it.s.align_self == Align::Auto {
                    s.align_items
                } else {
                    it.s.align_self
                };
                let auto_cross = if row {
                    it.s.height == Lpa::Auto
                } else {
                    it.s.width == Lpa::Auto
                };
                let cross_auto_m = if row {
                    it.auto_m[0] || it.auto_m[2]
                } else {
                    it.auto_m[1] || it.auto_m[3]
                };
                if matches!(align, Align::Stretch | Align::Normal) && auto_cross && !cross_auto_m {
                    let c = (line_cross[li] - cross_margins(it)).max(0.0);
                    let (mn, mx) = if row {
                        (it.s.min_height, it.s.max_height)
                    } else {
                        (it.s.min_width, it.s.max_width)
                    };
                    let pad = if row { it.e.v() } else { it.e.h() };
                    let fix = |v: f32| if it.s.border_box_sizing { v } else { v + pad };
                    let c = c
                        .min(
                            mx.resolve(container_cross)
                                .map(fix)
                                .unwrap_or(f32::INFINITY),
                        )
                        .max(mn.resolve(container_cross).map(fix).unwrap_or(0.0));
                    let f = if row {
                        self.layout_bfc_root(it.b, it.target, spec_h, Some(c))
                    } else {
                        self.layout_bfc_root(it.b, c, spec_h, Some(it.target))
                    };
                    let it = &mut items[i];
                    it.cross = c;
                    it.frag = Some(f);
                }
            }
            let main_avail_line = main_avail.unwrap_or_else(|| {
                line.iter().map(|i| items[*i].target).sum::<f32>()
                    + line
                        .iter()
                        .map(|i| {
                            let it = &items[*i];
                            let (a, z) = if row { (3, 1) } else { (0, 2) };
                            (if it.auto_m[a] { 0.0 } else { it.e.m[a] })
                                + if it.auto_m[z] { 0.0 } else { it.e.m[z] }
                        })
                        .sum::<f32>()
                    + main_gap * line.len().saturating_sub(1) as f32
            });
            let used: f32 = line
                .iter()
                .map(|i| {
                    let it = &items[*i];
                    let (a, z) = if row { (3, 1) } else { (0, 2) };
                    it.target
                        + if it.auto_m[a] { 0.0 } else { it.e.m[a] }
                        + if it.auto_m[z] { 0.0 } else { it.e.m[z] }
                })
                .sum::<f32>()
                + main_gap * line.len().saturating_sub(1) as f32;
            let mut free = main_avail_line - used;
            let n_auto: usize = line
                .iter()
                .map(|i| {
                    let it = &items[*i];
                    let (a, z) = if row { (3, 1) } else { (0, 2) };
                    it.auto_m[a] as usize + it.auto_m[z] as usize
                })
                .sum();
            let auto_m_size = if n_auto > 0 && free > 0.0 {
                free / n_auto as f32
            } else {
                0.0
            };
            if n_auto > 0 {
                free = 0.0;
            }
            let n = line.len() as f32;
            let (mut start, mut between) = (0.0, 0.0);
            let jc = s.justify_content;
            match jc {
                Align::End => start = free,
                Align::Center => start = free / 2.0,
                Align::SpaceBetween if n > 1.0 && free > 0.0 => between = free / (n - 1.0),
                Align::SpaceBetween => {}
                Align::SpaceAround if free > 0.0 => {
                    between = free / n;
                    start = between / 2.0;
                }
                Align::SpaceAround => start = free / 2.0,
                Align::SpaceEvenly if free > 0.0 => {
                    between = free / (n + 1.0);
                    start = between;
                }
                Align::SpaceEvenly => start = free / 2.0,
                _ => {}
            }
            let mut pos = start;
            // Positions are mirrored from the main-end edge for *-reverse, so items are
            // still visited in order-modified document order.
            for &i in line {
                let it = &items[i];
                let (a, z) = if row { (3, 1) } else { (0, 2) };
                let ma = if it.auto_m[a] { auto_m_size } else { it.e.m[a] };
                let mz = if it.auto_m[z] { auto_m_size } else { it.e.m[z] };
                let (ma, mz) = if reverse { (mz, ma) } else { (ma, mz) };
                pos += ma;
                let main_pos = if reverse {
                    main_avail_line - pos - it.target
                } else {
                    pos
                };
                pos += it.target + mz + main_gap + between;
                // Cross alignment.
                let align = if it.s.align_self == Align::Auto {
                    s.align_items
                } else {
                    it.s.align_self
                };
                let (ca, cz) = if row { (0, 2) } else { (3, 1) };
                let lc = line_cross[li];
                let outer_c = it.cross + cross_margins(it);
                let cross_free = lc - outer_c;
                let mut c_off = if row { it.e.m[0] } else { it.e.m[3] };
                if it.auto_m[ca] && it.auto_m[cz] {
                    c_off = (cross_free / 2.0).max(0.0);
                } else if it.auto_m[ca] {
                    c_off = cross_free.max(0.0) + 0.0;
                } else if it.auto_m[cz] {
                    // stays at start
                } else {
                    let wr = s.flex_wrap_reverse;
                    match align {
                        Align::End => c_off += if wr { 0.0 } else { cross_free },
                        Align::Center => c_off += cross_free / 2.0,
                        // wrap-reverse swaps cross-start and cross-end.
                        Align::Baseline | Align::Start | Align::Auto if wr => c_off += cross_free,
                        _ => {}
                    }
                }
                let mut f = items[i].frag.take().unwrap();
                if row {
                    f.x = content_x + main_pos;
                    f.y = content_y + line_pos[li] + c_off;
                } else {
                    f.x = content_x + line_pos[li] + c_off;
                    f.y = content_y + main_pos;
                }
                self.apply_relative(items[i].b, &mut f, cw, spec_h);
                children.push(f);
            }
            max_main_used = max_main_used.max(pos - main_gap);
        }
        // Baseline alignment (row containers): align first baselines of baseline items per line.
        let _ = &placeholders;
        let cross_total = container_cross.unwrap_or(total_cross);
        let h = if row {
            spec_h.unwrap_or_else(|| self.clamp_h(&s, total_cross, cbh, &e))
        } else {
            spec_h.unwrap_or_else(|| self.clamp_h(&s, max_main_used.max(0.0), cbh, &e))
        };
        let _ = cross_total;
        let mut f = crate::flow::box_frag(self.t, b, level, 0.0, 0.0, border_w, h + e.v());
        f.baseline = children.first().and_then(|c| c.baseline.map(|v| v + c.y));
        for k in placeholders {
            let st = self.t.get(k).style.clone();
            f.children.push(Fragment {
                kind: crate::FragKind::Box {
                    node: self.t.get(k).node,
                    name: format!("{}{k}", crate::flow::ABS_PLACEHOLDER),
                    style: st,
                    level: Level::Positioned,
                },
                x: content_x,
                y: content_y,
                w: 0.0,
                h: 0.0,
                children: vec![],
                baseline: None,
            });
        }
        f.children.extend(children);
        f
    }

    /// Border-box width of an item in a column container before stretching.
    fn item_cross_width(&mut self, it: &Item, cw: f32) -> f32 {
        let mut m = it.e.m;
        for k in [1, 3] {
            if it.auto_m[k] {
                m[k] = 0.0;
            }
        }
        let shrink = Some(self.intrinsic_content(it.b));
        let s = it.s.clone();
        self.used_block_width(&s, &it.e, &mut m, [false; 4], cw, false, shrink)
    }
}
