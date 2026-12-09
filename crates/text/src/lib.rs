//! Fonts, shaping (rustybuzz) and glyph outlines (ttf-parser). ADR 0003.
//!
//! Font data comes from a `FontSource`: `LocalFonts` enumerates system fonts with fontdb (browser
//! process / single-process tools); a sandboxed renderer uses a brokered source that requests
//! bytes for catalog indices over IPC. A face is identified everywhere by its catalog index, so
//! glyph references in display lists are meaningful in both processes. Fonts are never bundled
//! and web fonts are not supported.
#![forbid(unsafe_code)]

use aeris_layout::{FontKey, FontMetrics, Glyph, GlyphOutlines, OutlineSink, Shaped, Shaper};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub struct FaceInfo {
    pub families: Vec<String>,
    pub weight: u16,
    pub italic: bool,
    /// OS/2 width class 1 (ultra-condensed) to 9 (ultra-expanded); 5 is normal.
    pub stretch: u16,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FontCatalog {
    pub faces: Vec<FaceInfo>,
    pub serif: String,
    pub sans_serif: String,
    pub monospace: String,
}

/// Font file bytes plus the face index inside that file.
pub type FontData = (Arc<Vec<u8>>, u32);

pub trait FontSource {
    fn catalog(&self) -> &FontCatalog;
    /// Bytes of the font file containing face `face` and the face index within that file.
    fn load(&self, face: u32) -> Option<FontData>;
    /// A face covering `c`, if any.
    fn fallback(&self, c: char) -> Option<u32>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum FontError {
    NoFonts,
}

const SERIF: &[&str] = &[
    "DejaVu Serif",
    "Liberation Serif",
    "Noto Serif",
    "FreeSerif",
    "Times New Roman",
    "Georgia",
];
const SANS: &[&str] = &[
    "DejaVu Sans",
    "Liberation Sans",
    "Noto Sans",
    "FreeSans",
    "Arial",
    "Helvetica",
    "Segoe UI",
];
const MONO: &[&str] = &[
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
    "FreeMono",
    "Courier New",
    "Consolas",
];

// ---------- local (system) fonts ----------

pub struct LocalFonts {
    db: fontdb::Database,
    ids: Vec<fontdb::ID>,
    catalog: FontCatalog,
    data: RefCell<HashMap<u32, FontData>>,
    fallback_cache: RefCell<HashMap<char, Option<u32>>>,
}

impl LocalFonts {
    pub fn load() -> Result<Self, FontError> {
        Self::load_with(&[])
    }

    /// System fonts plus extra font files (test fixtures such as WPT's Ahem.ttf; never
    /// downloaded or bundled by the browser).
    pub fn load_with(extra: &[std::path::PathBuf]) -> Result<Self, FontError> {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        for p in extra {
            let _ = db.load_font_file(p);
        }
        if db.is_empty() {
            return Err(FontError::NoFonts);
        }
        let mut ids = vec![];
        let mut faces = vec![];
        for f in db.faces() {
            ids.push(f.id);
            faces.push(FaceInfo {
                families: f.families.iter().map(|(n, _)| n.clone()).collect(),
                weight: f.weight.0,
                italic: f.style != fontdb::Style::Normal,
                stretch: f.stretch.to_number(),
            });
        }
        let pick = |list: &[&str]| {
            list.iter()
                .find(|n| faces.iter().any(|f| f.families.iter().any(|x| x == *n)))
                .map(|s| s.to_string())
                .unwrap_or_else(|| faces[0].families.first().cloned().unwrap_or_default())
        };
        let catalog = FontCatalog {
            serif: pick(SERIF),
            sans_serif: pick(SANS),
            monospace: pick(MONO),
            faces,
        };
        Ok(LocalFonts {
            db,
            ids,
            catalog,
            data: RefCell::new(HashMap::new()),
            fallback_cache: RefCell::new(HashMap::new()),
        })
    }
}

impl FontSource for LocalFonts {
    fn catalog(&self) -> &FontCatalog {
        &self.catalog
    }
    fn load(&self, face: u32) -> Option<FontData> {
        if let Some(d) = self.data.borrow().get(&face) {
            return Some(d.clone());
        }
        let id = *self.ids.get(face as usize)?;
        let d = self
            .db
            .with_face_data(id, |d, i| (Arc::new(d.to_vec()), i))?;
        self.data.borrow_mut().insert(face, d.clone());
        Some(d)
    }
    fn fallback(&self, c: char) -> Option<u32> {
        if let Some(v) = self.fallback_cache.borrow().get(&c) {
            return *v;
        }
        let mut r = None;
        for (i, id) in self.ids.iter().enumerate() {
            let covers = self.db.with_face_data(*id, |d, idx| {
                ttf_parser::Face::parse(d, idx)
                    .ok()
                    .and_then(|p| p.glyph_index(c))
                    .is_some()
            });
            if covers == Some(true) {
                r = Some(i as u32);
                break;
            }
        }
        self.fallback_cache.borrow_mut().insert(c, r);
        r
    }
}

// ---------- shaping over any source ----------

struct Face {
    data: Arc<Vec<u8>>,
    index: u32,
    upem: f32,
    /// OS/2 sxHeight, or the height of the 'x' glyph's bounding box, in font units.
    x_height: Option<f32>,
    /// Advance width of '0' in font units.
    zero_advance: Option<f32>,
    ascent: f32,
    descent: f32,
}

/// (families, weight, italic)
type QueryKey = (Vec<String>, u16, bool);

pub struct Fonts<S: FontSource> {
    pub source: S,
    faces: RefCell<HashMap<u32, Option<Face>>>,
    query_cache: RefCell<HashMap<QueryKey, Option<u32>>>,
}

pub type SystemFonts = Fonts<LocalFonts>;

impl SystemFonts {
    pub fn load() -> Result<Self, FontError> {
        Ok(Fonts::new(LocalFonts::load()?))
    }
    pub fn load_with(extra: &[std::path::PathBuf]) -> Result<Self, FontError> {
        Ok(Fonts::new(LocalFonts::load_with(extra)?))
    }
    pub fn face_count(&self) -> usize {
        self.source.catalog().faces.len()
    }
}

/// CSS Fonts 4 section 5.2 weight matching: pick the face index from `cands` closest to `w`.
/// The face for a font key (CSS Fonts 4 section 5.2, subset): the first listed family with
/// faces (generic families map to the catalog's choices; the serif default comes last), then
/// font-stretch (normal requested: the closest width at or below normal, then above), then
/// style (italic if requested), then weight ([`match_weight`]).
pub fn select_face(cat: &FontCatalog, key: &FontKey) -> Option<u32> {
    let names = key
        .families
        .iter()
        .map(|f| match f.to_ascii_lowercase().as_str() {
            "serif" => cat.serif.clone(),
            "sans-serif" | "system-ui" | "ui-sans-serif" | "cursive" | "fantasy" => {
                cat.sans_serif.clone()
            }
            "monospace" | "ui-monospace" => cat.monospace.clone(),
            _ => f.clone(),
        });
    for name in names.chain(std::iter::once(cat.serif.clone())) {
        let fam: Vec<(u32, &FaceInfo)> = cat
            .faces
            .iter()
            .enumerate()
            .filter(|(_, f)| f.families.iter().any(|n| n.eq_ignore_ascii_case(&name)))
            .map(|(i, f)| (i as u32, f))
            .collect();
        let width_rank = |s: u16| if s <= 5 { (0, 5 - s) } else { (1, s - 5) };
        let Some(best) = fam.iter().map(|(_, f)| width_rank(f.stretch)).min() else {
            continue;
        };
        let fam: Vec<&(u32, &FaceInfo)> = fam
            .iter()
            .filter(|(_, f)| width_rank(f.stretch) == best)
            .collect();
        let styled: Vec<(u32, u16)> = fam
            .iter()
            .filter(|(_, f)| f.italic == key.italic)
            .map(|(i, f)| (*i, f.weight))
            .collect();
        let pool: Vec<(u32, u16)> = if styled.is_empty() {
            fam.iter().map(|(i, f)| (*i, f.weight)).collect()
        } else {
            styled
        };
        if let Some(r) = match_weight(&pool, key.weight) {
            return Some(r);
        }
    }
    None
}

pub fn match_weight(cands: &[(u32, u16)], w: u16) -> Option<u32> {
    let below = |x: u16| {
        cands
            .iter()
            .filter(|(_, cw)| *cw <= x)
            .max_by_key(|(_, cw)| *cw)
            .map(|(i, _)| *i)
    };
    let above = |x: u16| {
        cands
            .iter()
            .filter(|(_, cw)| *cw >= x)
            .min_by_key(|(_, cw)| *cw)
            .map(|(i, _)| *i)
    };
    if (400..=500).contains(&w) {
        cands
            .iter()
            .filter(|(_, cw)| *cw >= w && *cw <= 500)
            .min_by_key(|(_, cw)| *cw)
            .map(|(i, _)| *i)
            .or_else(|| below(w))
            .or_else(|| above(w))
    } else if w < 400 {
        below(w).or_else(|| above(w))
    } else {
        above(w).or_else(|| below(w))
    }
}

impl<S: FontSource> Fonts<S> {
    /// (x-height / em, '0' advance / em) of the primary font for the families, for the CSS
    /// `ex` and `ch` units. Missing metrics fall back to 0.5em (CSS Values 4).
    pub fn font_ratios(
        &self,
        families: &[String],
        weight: u16,
        italic: bool,
    ) -> Option<(f32, f32)> {
        let key = FontKey {
            families: families.to_vec(),
            size: 16.0,
            weight,
            italic,
        };
        let i = self.primary(&key)?;
        self.with_face(i, |f| {
            (
                f.x_height.map_or(0.5, |h| h / f.upem),
                f.zero_advance.map_or(0.5, |a| a / f.upem),
            )
        })
    }

    pub fn new(source: S) -> Self {
        Fonts {
            source,
            faces: RefCell::new(HashMap::new()),
            query_cache: RefCell::new(HashMap::new()),
        }
    }

    fn with_face<R>(&self, i: u32, f: impl FnOnce(&Face) -> R) -> Option<R> {
        if !self.faces.borrow().contains_key(&i) {
            let face = self.source.load(i).and_then(|(data, index)| {
                let p = ttf_parser::Face::parse(&data, index).ok()?;
                let (upem, ascent, descent) = (
                    p.units_per_em() as f32,
                    p.ascender() as f32,
                    -(p.descender() as f32),
                );
                let glyph = |c: char| p.glyph_index(c);
                let x_height = p
                    .x_height()
                    .filter(|h| *h > 0)
                    .map(|h| h as f32)
                    .or_else(|| {
                        glyph('x')
                            .and_then(|g| p.glyph_bounding_box(g))
                            .map(|b| b.y_max as f32)
                    });
                let zero_advance = glyph('0')
                    .and_then(|g| p.glyph_hor_advance(g))
                    .map(|a| a as f32);
                Some(Face {
                    data: data.clone(),
                    index,
                    upem,
                    x_height,
                    zero_advance,
                    ascent,
                    descent,
                })
            });
            self.faces.borrow_mut().insert(i, face);
        }
        self.faces.borrow().get(&i).and_then(|o| o.as_ref()).map(f)
    }

    fn primary(&self, key: &FontKey) -> Option<u32> {
        let ck = (key.families.clone(), key.weight, key.italic);
        if let Some(v) = self.query_cache.borrow().get(&ck) {
            return *v;
        }
        let r = select_face(self.source.catalog(), key);
        self.query_cache.borrow_mut().insert(ck, r);
        r
    }

    fn has_glyph(&self, face: u32, c: char) -> bool {
        self.with_face(face, |f| {
            ttf_parser::Face::parse(&f.data, f.index)
                .ok()
                .and_then(|p| p.glyph_index(c))
                .is_some()
        })
        .unwrap_or(false)
    }

    fn shape_run(&self, face: u32, text: &str, size: f32, x0: f32, out: &mut Vec<Glyph>) -> f32 {
        self.with_face(face, |f| {
            let Some(rb) = rustybuzz::Face::from_slice(&f.data, f.index) else {
                return 0.0;
            };
            let mut buf = rustybuzz::UnicodeBuffer::new();
            buf.push_str(text);
            buf.guess_segment_properties();
            let gb = rustybuzz::shape(&rb, &[], buf);
            let scale = size / f.upem;
            let mut x = x0;
            for (info, pos) in gb.glyph_infos().iter().zip(gb.glyph_positions()) {
                out.push(Glyph {
                    font: face,
                    id: info.glyph_id as u16,
                    x: x + pos.x_offset as f32 * scale,
                    y: -(pos.y_offset as f32) * scale,
                });
                x += pos.x_advance as f32 * scale;
            }
            x - x0
        })
        .unwrap_or(0.0)
    }
}

impl<S: FontSource> Shaper for Fonts<S> {
    fn shape(&self, text: &str, key: &FontKey) -> Shaped {
        let Some(primary) = self.primary(key) else {
            return Shaped {
                width: 0.0,
                glyphs: vec![],
            };
        };
        let mut runs: Vec<(u32, String)> = vec![];
        for c in text.chars() {
            let face = if c.is_whitespace() || self.has_glyph(primary, c) {
                primary
            } else {
                self.source.fallback(c).unwrap_or(primary)
            };
            match runs.last_mut() {
                Some((f, s)) if *f == face => s.push(c),
                _ => runs.push((face, c.to_string())),
            }
        }
        let mut glyphs = vec![];
        let mut width = 0.0;
        for (face, s) in runs {
            width += self.shape_run(face, &s, key.size, width, &mut glyphs);
        }
        Shaped { width, glyphs }
    }

    fn metrics(&self, key: &FontKey) -> FontMetrics {
        self.primary(key)
            .and_then(|i| {
                self.with_face(i, |f| FontMetrics {
                    ascent: f.ascent * key.size / f.upem,
                    descent: f.descent * key.size / f.upem,
                })
            })
            .unwrap_or(FontMetrics {
                ascent: key.size * 0.8,
                descent: key.size * 0.2,
            })
    }
}

struct Bridge<'a>(&'a mut dyn OutlineSink);
impl ttf_parser::OutlineBuilder for Bridge<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y)
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y)
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1, y1, x, y)
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.curve_to(x1, y1, x2, y2, x, y)
    }
    fn close(&mut self) {
        self.0.close()
    }
}

impl<S: FontSource> GlyphOutlines for Fonts<S> {
    fn units_per_em(&self, font: u32) -> Option<f32> {
        self.with_face(font, |f| f.upem)
    }
    fn outline(&self, font: u32, glyph: u16, sink: &mut dyn OutlineSink) -> bool {
        self.with_face(font, |f| {
            ttf_parser::Face::parse(&f.data, f.index)
                .ok()
                .and_then(|p| p.outline_glyph(ttf_parser::GlyphId(glyph), &mut Bridge(sink)))
                .is_some()
        })
        .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_weight_matching() {
        let c = [(0, 100), (1, 300), (2, 400), (3, 600), (4, 900)];
        assert_eq!(match_weight(&c, 400), Some(2));
        assert_eq!(match_weight(&c, 500), Some(2)); // nothing in 500..=500, then below
        assert_eq!(match_weight(&c, 700), Some(4)); // above first
        assert_eq!(match_weight(&c, 200), Some(0)); // below first
        assert_eq!(match_weight(&[(0, 700)], 300), Some(0));
        assert_eq!(match_weight(&[(5, 450), (6, 500)], 420), Some(5));
    }

    // These tests require at least one system font; they fail (not skip) if none is installed,
    // because rendering cannot work without one. Exact advances are font-dependent and not asserted.
    #[test]
    fn shapes_text_with_system_font() {
        let f = SystemFonts::load().expect("no system fonts installed");
        let key = FontKey {
            families: vec!["sans-serif".into()],
            size: 16.0,
            weight: 400,
            italic: false,
        };
        let s = f.shape("Hello", &key);
        assert_eq!(s.glyphs.len(), 5);
        assert!(s.width > 16.0 && s.width < 80.0, "width {}", s.width);
        assert!(s.glyphs.windows(2).all(|w| w[1].x > w[0].x));
        let m = f.metrics(&key);
        assert!(m.ascent > 8.0 && m.descent > 0.0);
        struct Count(usize);
        impl OutlineSink for Count {
            fn move_to(&mut self, _: f32, _: f32) {
                self.0 += 1
            }
            fn line_to(&mut self, _: f32, _: f32) {}
            fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
            fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
            fn close(&mut self) {}
        }
        let mut c = Count(0);
        assert!(f.outline(s.glyphs[0].font, s.glyphs[0].id, &mut c));
        assert!(c.0 > 0);
    }

    #[test]
    fn face_selection_prefers_normal_stretch_then_style_then_weight() {
        let face = |fams: &[&str], weight: u16, italic: bool, stretch: u16| FaceInfo {
            families: fams.iter().map(|s| s.to_string()).collect(),
            weight,
            italic,
            stretch,
        };
        let cat = FontCatalog {
            faces: vec![
                face(&["DejaVu Sans", "DejaVu Sans Condensed"], 700, false, 3),
                face(&["DejaVu Sans", "DejaVu Sans Condensed"], 400, false, 3),
                face(&["DejaVu Sans"], 700, false, 5),
                face(&["DejaVu Sans"], 400, false, 5),
                face(&["DejaVu Sans"], 400, true, 5),
                face(&["Narrow Only"], 400, false, 2),
            ],
            serif: "DejaVu Sans".into(),
            sans_serif: "DejaVu Sans".into(),
            monospace: "DejaVu Sans".into(),
        };
        let key = |fam: &str, weight: u16, italic: bool| FontKey {
            families: vec![fam.into()],
            size: 16.0,
            weight,
            italic,
        };
        // Condensed faces sharing the family name never win over normal-width ones.
        assert_eq!(select_face(&cat, &key("sans-serif", 700, false)), Some(2));
        assert_eq!(select_face(&cat, &key("sans-serif", 400, false)), Some(3));
        assert_eq!(select_face(&cat, &key("DejaVu Sans", 400, true)), Some(4));
        // The condensed family is still reachable by its own name.
        assert_eq!(
            select_face(&cat, &key("DejaVu Sans Condensed", 700, false)),
            Some(0)
        );
        // A family with only narrow faces still matches.
        assert_eq!(select_face(&cat, &key("Narrow Only", 400, false)), Some(5));
    }

    #[test]
    fn bold_is_wider_or_equal_and_fallback_returns_one_glyph() {
        let f = SystemFonts::load().unwrap();
        let k = FontKey {
            families: vec!["sans-serif".into()],
            size: 16.0,
            weight: 400,
            italic: false,
        };
        let kb = FontKey {
            weight: 700,
            ..k.clone()
        };
        assert!(f.shape("mmmm", &kb).width >= f.shape("mmmm", &k).width);
        let s = f.shape("\u{4e2d}", &k);
        assert_eq!(s.glyphs.len(), 1);
    }
}
