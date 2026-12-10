//! Inline formatting contexts (CSS 2.2 sections 9.4.2, 10.8, 16; CSS Text 3 white space):
//! white-space processing across inline boundaries, line breaking at soft wrap opportunities,
//! inline boxes with margins/borders/padding split across lines, atomic inlines
//! (inline-block, inline-table, replaced), vertical-align, line-height and the strut,
//! text-align/justify/text-indent, letter-/word-spacing, text-transform, floats in inline
//! content, outside list markers and static positions of abspos boxes.
use crate::boxtree::{BoxId, BoxKind};
use crate::flow::{edges, Cb, Engine, Floats, Flow};
use crate::{FontKey, FragKind, Fragment, Level};
use aeris_style::{ComputedStyle, TextAlign, TextTransform, VerticalAlign, WhiteSpace};
use std::rc::Rc;

pub(crate) fn font_key(s: &ComputedStyle) -> FontKey {
    FontKey {
        families: s.font_family.clone(),
        size: s.font_size,
        weight: s.font_weight,
        italic: s.italic,
    }
}

#[derive(Clone)]
enum Tok {
    Word {
        b: BoxId,
        text: String,
    },
    /// Collapsible or preserved space (break opportunity after when wrapping is allowed).
    Space {
        b: BoxId,
        preserved: bool,
        text: String,
    },
    Start(BoxId),
    End(BoxId),
    Atomic(BoxId),
    Break,
    Float(BoxId),
    Abs(BoxId),
    Marker(BoxId),
}

fn wraps(ws: WhiteSpace) -> bool {
    !matches!(ws, WhiteSpace::Pre | WhiteSpace::Nowrap)
}

fn transform(t: &str, tt: TextTransform, word_start: &mut bool) -> String {
    match tt {
        TextTransform::None => t.to_string(),
        TextTransform::Uppercase => t.to_uppercase(),
        TextTransform::Lowercase => t.to_lowercase(),
        TextTransform::Capitalize => {
            let mut out = String::new();
            for c in t.chars() {
                if *word_start && c.is_alphanumeric() {
                    out.extend(c.to_uppercase());
                    *word_start = false;
                } else {
                    if c.is_whitespace() {
                        *word_start = true;
                    }
                    out.push(c);
                }
            }
            out
        }
    }
}

/// Measured token on a line.
struct Placed {
    tok: Tok,
    x: f32,
    w: f32,
}

/// Per inline box vertical metrics on a line.
#[derive(Clone, Copy)]
struct VBox {
    /// Ascent/descent of the box's own font.
    asc: f32,
    desc: f32,
    /// Half-leading-expanded layout bounds above/below the baseline.
    above: f32,
    below: f32,
}

impl<'a> Engine<'a> {
    fn vmetrics(&self, s: &ComputedStyle) -> VBox {
        let m = self.shaper.metrics(&font_key(s));
        let (asc, desc) = (m.ascent, m.descent);
        let lh = match s.line_height {
            aeris_style::LineHeight::Normal => asc + desc,
            _ => s.line_height_px(),
        };
        let hl = (lh - (asc + desc)) / 2.0;
        VBox {
            asc,
            desc,
            above: asc + hl,
            below: desc + hl,
        }
    }

    fn word_width(&self, s: &ComputedStyle, text: &str) -> (f32, Vec<crate::Glyph>) {
        let sh = self.shaper.shape(text, &font_key(s));
        let ls = s.letter_spacing;
        if ls == 0.0 {
            return (sh.width, sh.glyphs);
        }
        let mut gl = sh.glyphs;
        for (i, g) in gl.iter_mut().enumerate() {
            g.x += ls * i as f32;
        }
        (sh.width + ls * text.chars().count() as f32, gl)
    }

    fn space_width(&self, b: BoxId, text: &str) -> f32 {
        let s = self.style(b);
        let (w, _) = self.word_width(&s, text);
        let n = text.chars().filter(|c| *c == ' ' || *c == '\u{a0}').count() as f32;
        w + n * s.word_spacing.resolve(Some(s.font_size)).unwrap_or(0.0)
    }

    /// Flatten inline-level content into tokens with white space processed.
    fn tokens(&mut self, kids: &[BoxId], out: &mut Vec<Tok>, prev_space: &mut bool) {
        for &k in kids {
            let bx = self.t.get(k);
            let st = bx.style.clone();
            if !matches!(bx.kind, BoxKind::Text(_)) && st.out_of_flow() {
                out.push(Tok::Abs(k));
                continue;
            }
            if !matches!(bx.kind, BoxKind::Text(_)) && st.floats() {
                out.push(Tok::Float(k));
                continue;
            }
            match &bx.kind {
                BoxKind::Text(raw) => {
                    let ws = st.white_space;
                    let mut word_start = *prev_space;
                    let text = transform(raw, st.text_transform, &mut word_start);
                    let collapse = matches!(
                        ws,
                        WhiteSpace::Normal | WhiteSpace::Nowrap | WhiteSpace::PreLine
                    );
                    let keep_newlines = !matches!(ws, WhiteSpace::Normal | WhiteSpace::Nowrap);
                    let mut word = String::new();
                    let flush_word = |word: &mut String, out: &mut Vec<Tok>| {
                        if !word.is_empty() {
                            out.push(Tok::Word {
                                b: k,
                                text: std::mem::take(word),
                            });
                        }
                    };
                    let mut chars = text.chars().peekable();
                    while let Some(c) = chars.next() {
                        let c = if c == '\r' {
                            if chars.peek() == Some(&'\n') {
                                continue;
                            }
                            '\n'
                        } else {
                            c
                        };
                        if c == '\n' && keep_newlines {
                            flush_word(&mut word, out);
                            if collapse {
                                // pre-line: spaces before a newline are removed.
                                while matches!(
                                    out.last(),
                                    Some(Tok::Space {
                                        preserved: false,
                                        ..
                                    })
                                ) {
                                    out.pop();
                                }
                            }
                            out.push(Tok::Break);
                            *prev_space = true;
                            continue;
                        }
                        let is_space = matches!(c, ' ' | '\t' | '\n' | '\u{c}');
                        if is_space {
                            flush_word(&mut word, out);
                            if collapse {
                                if !*prev_space {
                                    out.push(Tok::Space {
                                        b: k,
                                        preserved: false,
                                        text: " ".into(),
                                    });
                                }
                                *prev_space = true;
                            } else {
                                let t = if c == '\t' {
                                    "        ".to_string()
                                } else {
                                    " ".into()
                                };
                                out.push(Tok::Space {
                                    b: k,
                                    preserved: true,
                                    text: t,
                                });
                                *prev_space = false;
                            }
                            continue;
                        }
                        word.push(c);
                        *prev_space = false;
                    }
                    flush_word(&mut word, out);
                }
                BoxKind::Inline => {
                    out.push(Tok::Start(k));
                    let kids = bx.children.clone();
                    self.tokens(&kids, out, prev_space);
                    out.push(Tok::End(k));
                }
                BoxKind::LineBreak => {
                    out.push(Tok::Break);
                    *prev_space = true;
                }
                BoxKind::Marker(_) => out.push(Tok::Marker(k)),
                _ => {
                    out.push(Tok::Atomic(k));
                    *prev_space = false;
                }
            }
        }
    }

    fn edge_w(&self, b: BoxId, cbw: f32, start: bool) -> f32 {
        let s = self.style(b);
        let (e, _) = edges(&s, cbw);
        let i = if start { 3 } else { 1 };
        e.m[i] + e.b[i] + e.p[i]
    }

    /// Lay out an atomic inline as a BFC root with shrink-to-fit width; returns fragment with
    /// margins in x/y (x = margin-left, y = margin-top) and its outer size.
    fn atomic(&mut self, b: BoxId, cbw: f32, cbh: Option<f32>) -> (Fragment, f32, f32, f32) {
        let s = self.style(b).clone();
        let (e, auto) = edges(&s, cbw);
        let m = [
            if auto[0] { 0.0 } else { e.m[0] },
            if auto[1] { 0.0 } else { e.m[1] },
            if auto[2] { 0.0 } else { e.m[2] },
            if auto[3] { 0.0 } else { e.m[3] },
        ];
        let bw = if matches!(self.t.get(b).kind, BoxKind::Replaced { .. }) {
            self.replaced_size(b, Some(cbw), cbh).0 + e.h()
        } else {
            let shrink = Some(self.intrinsic_content(b));
            let mut mm = m;
            self.used_block_width(&s, &e, &mut mm, [false; 4], cbw, s.rtl, shrink)
        };
        let mut f = self.layout_bfc_root(b, bw, cbh, None);
        f.x = m[3];
        f.y = m[0];
        let ow = bw + m[1] + m[3];
        let oh = f.h + m[0] + m[2];
        // Baseline: last line box, unless none or overflow is not visible (CSS 2.2 10.8.1).
        let replaced = matches!(self.t.get(b).kind, BoxKind::Replaced { .. });
        let base = if replaced
            || s.overflow_x != aeris_style::Overflow::Visible
            || s.overflow_y != aeris_style::Overflow::Visible
        {
            oh
        } else {
            match f.baseline {
                Some(v) => v + m[0],
                None => oh - m[2],
            }
        };
        (f, ow, oh, base)
    }

    pub fn inline_intrinsic(&mut self, b: BoxId) -> (f32, f32) {
        let kids = self.t.get(b).children.clone();
        let mut toks = vec![];
        let mut ps = true;
        self.tokens(&kids, &mut toks, &mut ps);
        let (mut mn, mut mx) = (0.0f32, 0.0f32);
        let mut line = 0.0f32;
        let mut word = 0.0f32;
        let indent = self.style(b).text_indent.resolve(Some(0.0)).unwrap_or(0.0);
        line += indent;
        word += indent;
        let mut pending_space = 0.0f32;
        for t in &toks {
            match t {
                Tok::Word { b, text } => {
                    let (w, _) = self.word_width(&self.style(*b), text);
                    line += pending_space + w;
                    pending_space = 0.0;
                    word += w;
                    mn = mn.max(word);
                }
                Tok::Space { b, preserved, text } => {
                    let w = self.space_width(*b, text);
                    if *preserved {
                        line += w;
                        word += w;
                    } else {
                        pending_space += w;
                    }
                    if wraps(self.style(*b).white_space) {
                        word = 0.0;
                    }
                }
                Tok::Start(x) | Tok::End(x) => {
                    let w = self.edge_w(*x, 0.0, matches!(t, Tok::Start(_)));
                    line += w;
                    word += w;
                    mn = mn.max(word);
                }
                Tok::Atomic(x) => {
                    let (a, z) = self.intrinsic_outer(*x);
                    line += pending_space + z;
                    pending_space = 0.0;
                    mn = mn.max(a);
                    word = 0.0;
                }
                Tok::Float(x) => {
                    let (a, z) = self.intrinsic_outer(*x);
                    mn = mn.max(a);
                    mx = mx.max(z);
                }
                Tok::Break => {
                    mx = mx.max(line);
                    line = 0.0;
                    word = 0.0;
                    pending_space = 0.0;
                }
                Tok::Abs(_) | Tok::Marker(_) => {}
            }
            mx = mx.max(line);
        }
        (mn, mx.max(line))
    }

    /// Inline formatting context of block container `b`: lines placed in BFC coordinates.
    /// Returns the last line's baseline (BFC y).
    pub fn layout_inline(
        &mut self,
        b: BoxId,
        kids: &[BoxId],
        cb: Cb,
        flow: &mut Flow,
        floats: &mut Floats,
        out: &mut Vec<Fragment>,
    ) -> Option<f32> {
        let root_style = self.style(b).clone();
        let mut toks = vec![];
        let mut ps = true;
        self.tokens(kids, &mut toks, &mut ps);
        // Leading collapsible spaces at the start of the block are removed.
        let has_content = toks.iter().any(|t| {
            matches!(t, Tok::Word { .. } | Tok::Atomic(_) | Tok::Space { preserved: true, .. })
                || (matches!(t, Tok::Start(x) if self.edge_w(*x, cb.w, true) != 0.0 || self.edge_w(*x, cb.w, false) != 0.0))
        });
        let forced = toks.iter().any(|t| matches!(t, Tok::Break));
        if !has_content && !forced {
            // No line boxes: floats and abspos still get placed.
            for t in toks {
                match t {
                    Tok::Float(k) => {
                        let f = self.layout_float(k, cb, flow.peek(), floats);
                        out.push(f);
                    }
                    Tok::Abs(k) => out.push(self.abs_placeholder(k, cb.x, flow.peek())),
                    _ => {}
                }
            }
            return None;
        }
        let root_v = self.vmetrics(&root_style);
        let strut_h = root_v.above + root_v.below;
        let mut y = flow.resolve();
        let mut i = 0;
        let mut first_line = true;
        let mut last_baseline = None;
        let mut open: Vec<BoxId> = vec![];
        let indent = root_style.text_indent.resolve(Some(cb.w)).unwrap_or(0.0);
        let mut deferred_floats: Vec<BoxId> = vec![];
        let mut markers: Vec<BoxId> = vec![];
        while i < toks.len() {
            // Line band.
            let (mut l, mut r) = floats.band(y, strut_h, cb.x, cb.x + cb.w);
            let mut x = if first_line { indent } else { 0.0 };
            let mut placed: Vec<Placed> = vec![];
            // Re-open inline boxes continuing from the previous line (no start edges).
            for &o in &open {
                placed.push(Placed {
                    tok: Tok::Start(o),
                    x,
                    w: 0.0,
                });
            }
            let continued = open.len();
            let mut last_break: Option<(usize, usize, f32)> = None; // (tok index after, placed len, x)
            let mut forced_break = false;
            let mut line_has_content = false;
            let mut j = i;
            while j < toks.len() {
                let t = toks[j].clone();
                let avail = r - l;
                match &t {
                    Tok::Word { b: wb, text } => {
                        let s = self.style(*wb).clone();
                        let (w, _) = self.word_width(&s, text);
                        // Content glued to the word up to the next break opportunity (other
                        // text runs, inline box edges; a negative end margin can make it fit).
                        let trail = self.unbreakable_width(&toks, j + 1, b, cb.w, cb.h);
                        if x + w + trail > avail + 0.01 && line_has_content && last_break.is_some()
                        {
                            break;
                        }
                        if x + w > avail + 0.01
                            && !line_has_content
                            && s.break_word
                            && text.chars().count() > 1
                        {
                            // overflow-wrap: break inside the word.
                            let mut acc = String::new();
                            let mut rest = String::new();
                            let mut done = false;
                            for c in text.chars() {
                                if done {
                                    rest.push(c);
                                    continue;
                                }
                                let mut tryw = acc.clone();
                                tryw.push(c);
                                if !acc.is_empty() && x + self.word_width(&s, &tryw).0 > avail {
                                    done = true;
                                    rest.push(c);
                                } else {
                                    acc = tryw;
                                }
                            }
                            if !rest.is_empty() {
                                let (aw, _) = self.word_width(&s, &acc);
                                placed.push(Placed {
                                    tok: Tok::Word { b: *wb, text: acc },
                                    x,
                                    w: aw,
                                });
                                x += aw;
                                toks[j] = Tok::Word { b: *wb, text: rest };
                                line_has_content = true;
                                last_break = Some((j, placed.len(), x));
                                break;
                            }
                        }
                        placed.push(Placed {
                            tok: t.clone(),
                            x,
                            w,
                        });
                        x += w;
                        line_has_content = true;
                    }
                    Tok::Space {
                        b: sb,
                        preserved,
                        text,
                    } => {
                        let w = self.space_width(*sb, text);
                        let ws = self.style(*sb).white_space;
                        if !*preserved
                            && !line_has_content
                            && placed.iter().all(|p| !matches!(p.tok, Tok::Atomic(_)))
                        {
                            // Collapsible space at line start is removed.
                            j += 1;
                            continue;
                        }
                        placed.push(Placed {
                            tok: t.clone(),
                            x,
                            w,
                        });
                        x += w;
                        if wraps(ws) {
                            last_break = Some((j + 1, placed.len(), x));
                        }
                        if *preserved {
                            line_has_content = true;
                        }
                    }
                    Tok::Start(sb) => {
                        let w = self.edge_w(*sb, cb.w, true);
                        placed.push(Placed {
                            tok: t.clone(),
                            x,
                            w,
                        });
                        x += w;
                        open.push(*sb);
                        if w != 0.0 || self.edge_w(*sb, cb.w, false) != 0.0 {
                            line_has_content = true;
                        }
                    }
                    Tok::End(eb) => {
                        let w = self.edge_w(*eb, cb.w, false);
                        placed.push(Placed {
                            tok: t.clone(),
                            x,
                            w,
                        });
                        x += w;
                        open.retain(|o| o != eb);
                    }
                    Tok::Atomic(ab) => {
                        let (_, ow, _, _) = self.atomic_size_hint(*ab, cb.w, cb.h);
                        if x + ow > avail + 0.01 && line_has_content && last_break.is_some() {
                            break;
                        }
                        placed.push(Placed {
                            tok: t.clone(),
                            x,
                            w: ow,
                        });
                        x += ow;
                        line_has_content = true;
                        // Break opportunities exist before and after atomic inlines.
                        let ws = self.style(b).white_space;
                        if wraps(ws) {
                            last_break = Some((j + 1, placed.len(), x));
                        }
                    }
                    Tok::Break => {
                        forced_break = true;
                        j += 1;
                        break;
                    }
                    Tok::Float(fb) => {
                        let (_, ow) = self.intrinsic_outer(*fb);
                        // Without an earlier break opportunity on this line (e.g. nowrap), the
                        // content up to the next one stays on this line, so the float must
                        // leave room for it too.
                        let glued = if last_break.is_none() {
                            self.unbreakable_width(&toks, j + 1, b, cb.w, cb.h)
                        } else {
                            0.0
                        };
                        let fits = x + ow.min(avail) + glued <= avail + 0.01 || !line_has_content;
                        if fits && deferred_floats.is_empty() {
                            let f = self.layout_float(*fb, cb, y, floats);
                            out.push(f);
                            let (nl, nr) = floats.band(y, strut_h, cb.x, cb.x + cb.w);
                            // Shift already placed content when a left float was inserted.
                            let dl = nl - l;
                            l = nl;
                            r = nr;
                            let _ = dl;
                        } else {
                            deferred_floats.push(*fb);
                        }
                    }
                    Tok::Abs(ab) => {
                        placed.push(Placed {
                            tok: t.clone(),
                            x,
                            w: 0.0,
                        });
                        let _ = ab;
                    }
                    Tok::Marker(mb) => {
                        markers.push(*mb);
                    }
                }
                j += 1;
            }
            // Choose the break.
            let mut next = j;
            if j < toks.len() && !forced_break {
                if let Some((after, plen, bx)) = last_break {
                    if after <= j && plen <= placed.len() {
                        placed.truncate(plen);
                        next = after;
                        x = bx;
                        // Re-derive the open inline boxes at the break.
                        open.clear();
                        for p in &placed {
                            match p.tok {
                                Tok::Start(sb) => open.push(sb),
                                Tok::End(eb) => open.retain(|o| *o != eb),
                                _ => {}
                            }
                        }
                    }
                }
            }
            // Trailing collapsible spaces hang (removed from the line).
            while let Some(p) = placed.last() {
                match &p.tok {
                    Tok::Space {
                        preserved: false, ..
                    } => {
                        x = p.x;
                        placed.pop();
                    }
                    Tok::End(_) => {
                        // Look through end edges for a preceding space.
                        let k = placed.len() - 1;
                        let mut m = k;
                        while m > 0 && matches!(placed[m].tok, Tok::End(_)) {
                            m -= 1;
                        }
                        if matches!(
                            placed[m].tok,
                            Tok::Space {
                                preserved: false,
                                ..
                            }
                        ) {
                            let sw = placed[m].w;
                            placed.remove(m);
                            for p in placed.iter_mut().skip(m) {
                                p.x -= sw;
                            }
                            x -= sw;
                            continue;
                        }
                        break;
                    }
                    _ => break,
                }
            }
            let is_last = next >= toks.len();
            let content_line = line_has_content || forced_break;
            let line_w = x;
            let (frag, h, baseline) = self.build_line(
                b,
                &root_style,
                &placed,
                continued,
                l,
                r,
                y,
                cb,
                line_w,
                is_last || forced_break,
                content_line,
                first_line,
                &markers,
            );
            markers.clear();
            if let Some(f) = frag {
                out.push(f);
            }
            if content_line {
                last_baseline = Some(baseline);
                y += h;
                first_line = false;
            }
            for fb in deferred_floats.drain(..) {
                let f = self.layout_float(fb, cb, y, floats);
                out.push(f);
            }
            if next == i && !forced_break {
                next = i + 1;
            }
            i = next;
        }
        flow.y = y;
        last_baseline
    }

    fn abs_placeholder(&self, k: BoxId, x: f32, y: f32) -> Fragment {
        Fragment {
            kind: FragKind::Box {
                node: self.t.get(k).node,
                name: format!("{}{k}", crate::flow::ABS_PLACEHOLDER),
                style: self.t.get(k).style.clone(),
                level: Level::Positioned,
            },
            x,
            y,
            w: 0.0,
            h: 0.0,
            children: vec![],
            baseline: None,
        }
    }

    fn atomic_size_hint(
        &mut self,
        b: BoxId,
        cbw: f32,
        cbh: Option<f32>,
    ) -> (Fragment, f32, f32, f32) {
        let key = (b, cbw.to_bits(), cbh.map(f32::to_bits));
        if let Some(v) = self.atomic_cache.get(&key) {
            return v.clone();
        }
        let v = self.atomic(b, cbw, cbh);
        self.atomic_cache.insert(key, v.clone());
        v
    }

    /// Build one line box fragment (BFC coordinates). Returns (fragment, height, baseline y).
    #[allow(clippy::too_many_arguments)]
    fn build_line(
        &mut self,
        _b: BoxId,
        root: &Rc<ComputedStyle>,
        placed: &[Placed],
        continued: usize,
        l: f32,
        r: f32,
        y: f32,
        cb: Cb,
        line_w: f32,
        last: bool,
        content: bool,
        _first: bool,
        markers: &[BoxId],
    ) -> (Option<Fragment>, f32, f32) {
        // Vertical metrics relative to the root baseline (y down positive).
        let root_v = self.vmetrics(root);
        let mut top = -root_v.above;
        let mut bottom = root_v.below;
        if !content {
            top = 0.0;
            bottom = 0.0;
        }
        // Stack of (box, baseline offset, vbox).
        struct Open {
            b: Option<BoxId>,
            base: f32,
            v: VBox,
            style: Rc<ComputedStyle>,
            first: bool,
            start_x: f32,
            children: Vec<(Fragment, bool)>,
        }
        let mut stack: Vec<Open> = vec![Open {
            b: None,
            base: 0.0,
            v: root_v,
            style: root.clone(),
            first: false,
            start_x: 0.0,
            children: vec![],
        }];
        let mut top_bottom: Vec<(usize, bool, f32, f32)> = vec![]; // (stack depth, is_top, above, below)
        let valign_offset = |s: &ComputedStyle,
                             parent: &Open,
                             v: &VBox,
                             own_h: Option<(f32, f32)>|
         -> Option<f32> {
            // Returns baseline position relative to root baseline (y down), None for top/bottom.
            let pb = parent.base;
            let pf = parent.style.font_size;
            Some(match s.vertical_align {
                VerticalAlign::Baseline => pb,
                VerticalAlign::Sub => pb + (pf / 5.0 + 1.0),
                VerticalAlign::Super => pb - (pf / 3.0 + 1.0),
                VerticalAlign::TextTop => {
                    let a = own_h.map(|h| h.0).unwrap_or(v.asc);
                    pb - parent.v.asc + a
                }
                VerticalAlign::TextBottom => {
                    let d = own_h.map(|h| h.1).unwrap_or(v.desc);
                    pb + parent.v.desc - d
                }
                VerticalAlign::Middle => {
                    let xh = pf * 0.5;
                    match own_h {
                        Some((a, d)) => pb - xh / 2.0 + (a - d) / 2.0 + 0.0 * a,
                        None => pb - xh / 2.0 + (v.asc - v.desc) / 2.0,
                    }
                }
                VerticalAlign::Len(l) => pb - l.resolve(Some(s.line_height_px())).unwrap_or(0.0),
                VerticalAlign::Top | VerticalAlign::Bottom => return None,
            })
        };
        // First pass: compute baselines and bounds.
        for (pi, p) in placed.iter().enumerate() {
            match &p.tok {
                Tok::Start(sb) => {
                    let s = self.style(*sb).clone();
                    let v = self.vmetrics(&s);
                    let parent = stack.last().unwrap();
                    let base = match valign_offset(&s, parent, &v, None) {
                        Some(b) => b,
                        None => {
                            top_bottom.push((
                                stack.len(),
                                s.vertical_align == VerticalAlign::Top,
                                v.above,
                                v.below,
                            ));
                            parent.base
                        }
                    };
                    if s.vertical_align != VerticalAlign::Top
                        && s.vertical_align != VerticalAlign::Bottom
                    {
                        top = top.min(base - v.above);
                        bottom = bottom.max(base + v.below);
                    }
                    let (e, _) = edges(&s, cb.w);
                    let first = pi >= continued;
                    stack.push(Open {
                        b: Some(*sb),
                        base,
                        v,
                        style: s,
                        first,
                        start_x: p.x + if first { e.m[3] } else { 0.0 },
                        children: vec![],
                    });
                }
                Tok::End(_) => {
                    if stack.len() > 1 {
                        let o = stack.pop().unwrap();
                        let s = o.style.clone();
                        let (e, _) = edges(&s, cb.w);
                        let end_x = p.x + p.w - e.m[1];
                        let f = self.inline_piece(
                            &o.style, o.b, o.start_x, end_x, o.base, o.v, &e, o.first, true,
                            o.children,
                        );
                        stack.last_mut().unwrap().children.push((f, false));
                    }
                }
                Tok::Word { b: wb, text } | Tok::Space { b: wb, text, .. } => {
                    let s = self.style(*wb).clone();
                    let (_, glyphs) = self.word_width(&s, text);
                    let m = self.shaper.metrics(&font_key(&s));
                    let base = stack.last().unwrap().base;
                    let f = Fragment {
                        kind: FragKind::Text {
                            text: text.clone(),
                            glyphs,
                            size: s.font_size,
                            color: s.color,
                            style: s.clone(),
                            ascent: m.ascent,
                            descent: m.descent,
                        },
                        x: p.x,
                        y: base,
                        w: p.w,
                        h: 0.0,
                        children: vec![],
                        baseline: None,
                    };
                    stack.last_mut().unwrap().children.push((f, false));
                }
                Tok::Atomic(ab) => {
                    let (mut f, ow, oh, base_off) = self.atomic_size_hint(*ab, cb.w, cb.h);
                    let s = self.style(*ab).clone();
                    let v = VBox {
                        asc: base_off,
                        desc: oh - base_off,
                        above: base_off,
                        below: oh - base_off,
                    };
                    let parent = stack.last().unwrap();
                    let base = match valign_offset(&s, parent, &v, Some((base_off, oh - base_off)))
                    {
                        Some(b) => b,
                        None => {
                            top_bottom.push((
                                usize::MAX,
                                s.vertical_align == VerticalAlign::Top,
                                base_off,
                                oh - base_off,
                            ));
                            parent.base
                        }
                    };
                    if !matches!(s.vertical_align, VerticalAlign::Top | VerticalAlign::Bottom) {
                        top = top.min(base - base_off);
                        bottom = bottom.max(base + oh - base_off);
                    }
                    // Fragment x/y: margin offsets already in f.x/f.y; position margin box.
                    f.x += p.x;
                    f.y += base - base_off;
                    // Relative positioning of atomic inlines (CSS 2.2 9.4.3).
                    let (dx, dy) = crate::flow::rel_offset(&s, cb.w, cb.h);
                    f.x += dx;
                    f.y += dy;
                    let _ = ow;
                    let is_tb =
                        matches!(s.vertical_align, VerticalAlign::Top | VerticalAlign::Bottom);
                    stack.last_mut().unwrap().children.push((f, is_tb));
                }
                Tok::Abs(ab) => {
                    let base = stack.last().unwrap().base;
                    let f = self.abs_placeholder(*ab, p.x, base - root_v.above);
                    stack.last_mut().unwrap().children.push((f, false));
                }
                _ => {}
            }
        }
        // Close inline boxes continuing on the next line.
        while stack.len() > 1 {
            let o = stack.pop().unwrap();
            let (e, _) = edges(&o.style, cb.w);
            let f = self.inline_piece(
                &o.style, o.b, o.start_x, line_w, o.base, o.v, &e, o.first, false, o.children,
            );
            stack.last_mut().unwrap().children.push((f, false));
        }
        // top/bottom aligned boxes.
        let mut lh = bottom - top;
        for (_, _, a, d) in &top_bottom {
            lh = lh.max(a + d);
        }
        let bottom = top + lh;
        let root_children: Vec<(Fragment, bool)> = stack.pop().unwrap().children;
        // Horizontal alignment.
        let avail = r - l;
        let mut align = root.text_align;
        if align == TextAlign::Justify && last {
            align = TextAlign::Start;
        }
        let align = match (align, root.rtl) {
            (TextAlign::Start, false) | (TextAlign::End, true) => TextAlign::Left,
            (TextAlign::Start, true) | (TextAlign::End, false) => TextAlign::Right,
            (a, _) => a,
        };
        let shift = match align {
            TextAlign::Right => (avail - line_w).max(if root.rtl { avail - line_w } else { 0.0 }),
            TextAlign::Center => ((avail - line_w) / 2.0).max(0.0),
            _ => 0.0,
        };
        let shift = if align == TextAlign::Right && line_w > avail {
            avail - line_w
        } else {
            shift
        };
        let line_x = l;
        let baseline_in_line = -top;
        let mut line = Fragment {
            kind: FragKind::Line,
            x: line_x,
            y,
            w: avail.max(0.0),
            h: lh,
            children: vec![],
            baseline: Some(baseline_in_line),
        };
        // Justification: distribute extra space over spaces.
        let mut extra_per_space = 0.0;
        if align == TextAlign::Justify {
            let n = count_spaces(&root_children);
            if n > 0 && line_w < avail {
                extra_per_space = (avail - line_w) / n as f32;
            }
        }
        let mut acc = 0.0;
        for (mut f, tb) in root_children {
            if extra_per_space > 0.0 {
                justify(&mut f, extra_per_space, &mut acc);
            }
            if tb {
                // top/bottom: place relative to line box.
                let is_top = matches!(&f.kind, FragKind::Box { style, .. } if style.vertical_align == VerticalAlign::Top);
                let st_h = f.h;
                let mt = match &f.kind {
                    FragKind::Box { style, .. } => edges(style, cb.w).0.m[0],
                    _ => 0.0,
                };
                f.y = if is_top { mt } else { lh - st_h - mt };
                if let FragKind::Box { style, .. } = &f.kind {
                    f.y += crate::flow::rel_offset(style, cb.w, cb.h).1;
                }
                f.x += shift;
                line.children.push(f);
                continue;
            }
            offset_y(&mut f, baseline_in_line);
            f.x += shift;
            line.children.push(f);
        }
        let _ = bottom;
        // Outside markers: to the left of the first line's start.
        for &mk in markers {
            if let BoxKind::Marker(text) = &self.t.get(mk).kind {
                let s = self.style(mk).clone();
                let (w, glyphs) = self.word_width(&s, text);
                let m = self.shaper.metrics(&font_key(&s));
                let gap = if text.chars().count() == 1 {
                    s.font_size * 0.5
                } else {
                    0.0
                };
                line.children.push(Fragment {
                    kind: FragKind::Text {
                        text: text.clone(),
                        glyphs,
                        size: s.font_size,
                        color: s.color,
                        style: s.clone(),
                        ascent: m.ascent,
                        descent: m.descent,
                    },
                    x: if root.rtl { avail + gap } else { -w - gap },
                    y: baseline_in_line,
                    w,
                    h: 0.0,
                    children: vec![],
                    baseline: None,
                });
            }
        }
        let _ = cb;
        // Children y were in root-baseline space; convert nested pieces to relative coords.
        for c in &mut line.children {
            relativize(c);
        }
        if !content && line.children.is_empty() {
            return (None, 0.0, y);
        }
        (
            Some(line),
            if content { lh } else { 0.0 },
            y + baseline_in_line,
        )
    }

    /// Width of the inline content starting at `toks[from]` up to the next break
    /// opportunity (a wrapping space, a forced break, or after a wrapping atomic inline).
    fn unbreakable_width(
        &mut self,
        toks: &[Tok],
        from: usize,
        root: BoxId,
        cbw: f32,
        cbh: Option<f32>,
    ) -> f32 {
        // Bounded scan: long nowrap runs would otherwise make line breaking quadratic.
        // Beyond the bound the remaining glued content is ignored (approximation).
        const MAX_SCAN: usize = 64;
        let mut w = 0.0;
        for t in toks[from.min(toks.len())..].iter().take(MAX_SCAN) {
            match t {
                Tok::Word { b, text } => w += self.word_width(&self.style(*b), text).0,
                Tok::Space { b, text, .. } => {
                    if wraps(self.style(*b).white_space) {
                        break;
                    }
                    w += self.space_width(*b, text);
                }
                Tok::Start(sb) => w += self.edge_w(*sb, cbw, true),
                Tok::End(eb) => w += self.edge_w(*eb, cbw, false),
                Tok::Atomic(ab) => {
                    if wraps(self.style(root).white_space) {
                        break;
                    }
                    w += self.atomic_size_hint(*ab, cbw, cbh).1;
                }
                Tok::Break => break,
                Tok::Float(_) | Tok::Abs(_) | Tok::Marker(_) => {}
            }
        }
        w
    }

    #[allow(clippy::too_many_arguments)]
    fn inline_piece(
        &self,
        s: &Rc<ComputedStyle>,
        b: Option<BoxId>,
        start_x: f32,
        end_x: f32,
        base: f32,
        v: VBox,
        e: &crate::flow::Edges,
        first: bool,
        last: bool,
        children: Vec<(Fragment, bool)>,
    ) -> Fragment {
        // Border box of the piece: content area (ascent+descent) plus padding and borders.
        let bl = if first { e.b[3] } else { 0.0 };
        let br = if last { e.b[1] } else { 0.0 };
        let _ = (bl, br);
        let top = base - v.asc - e.p[0] - e.b[0];
        let h = v.asc + v.desc + e.p[0] + e.p[2] + e.b[0] + e.b[2];
        let mut f = Fragment {
            kind: FragKind::InlineBox {
                node: b.and_then(|x| self.t.get(x).node),
                style: s.clone(),
                first,
                last,
            },
            x: start_x,
            y: top,
            w: (end_x - start_x).max(0.0),
            h,
            children: children.into_iter().map(|(f, _)| f).collect(),
            baseline: None,
        };
        // Relative positioning of inline boxes moves the piece and its contents.
        if s.position == aeris_style::Position::Relative {
            let dx = s.inset[3]
                .resolve(Some(0.0))
                .or(s.inset[1].resolve(Some(0.0)).map(|v| -v))
                .unwrap_or(0.0);
            let dy = s.inset[0]
                .resolve(None)
                .or(s.inset[2].resolve(None).map(|v| -v))
                .unwrap_or(0.0);
            f.x += dx;
            f.y += dy;
            for c in &mut f.children {
                c.x += dx;
                c.y += dy;
            }
        }
        f
    }
}

/// Fragments were built with y relative to the root baseline; shift to line-box coordinates.
fn offset_y(f: &mut Fragment, dy: f32) {
    f.y += dy;
    if matches!(f.kind, FragKind::InlineBox { .. }) {
        for c in &mut f.children {
            offset_y(c, dy);
        }
    }
}

/// Make children of inline pieces relative to their piece (built in line coordinates).
fn relativize(f: &mut Fragment) {
    if matches!(f.kind, FragKind::InlineBox { .. }) {
        for c in &mut f.children {
            relativize(c);
            c.x -= f.x;
            c.y -= f.y;
        }
    }
}

fn count_spaces(v: &[(Fragment, bool)]) -> usize {
    let mut n = 0;
    for (f, _) in v {
        n += count_spaces_f(f);
    }
    n
}
fn count_spaces_f(f: &Fragment) -> usize {
    match &f.kind {
        FragKind::Text { text, .. } if text.trim().is_empty() => 1,
        FragKind::InlineBox { .. } => f.children.iter().map(count_spaces_f).sum(),
        _ => 0,
    }
}

fn justify(f: &mut Fragment, extra: f32, acc: &mut f32) {
    match &f.kind {
        FragKind::Text { text, .. } => {
            f.x += *acc;
            if text.trim().is_empty() {
                *acc += extra;
                f.w += extra;
            }
        }
        FragKind::InlineBox { .. } => {
            let start = *acc;
            f.x += start;
            for c in &mut f.children {
                justify(c, extra, acc);
                c.x -= start;
            }
            f.w += *acc - start;
        }
        _ => f.x += *acc,
    }
}
