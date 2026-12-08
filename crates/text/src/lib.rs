//! System font discovery (fontdb), shaping (rustybuzz) and glyph outlines (ttf-parser). ADR 0003.
//! Fonts are discovered on the local system and never bundled. No web fonts.
#![forbid(unsafe_code)]

use aeris_layout::{FontKey, FontMetrics, Glyph, GlyphOutlines, OutlineSink, Shaped, Shaper};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

struct Face {
    data: Arc<Vec<u8>>,
    index: u32,
    upem: f32,
    ascent: f32,
    descent: f32,
}

/// (families, weight, italic)
type QueryKey = (Vec<String>, u16, bool);

pub struct SystemFonts {
    db: fontdb::Database,
    faces: RefCell<Vec<Face>>,
    loaded: RefCell<HashMap<fontdb::ID, u32>>,
    fallback_cache: RefCell<HashMap<char, Option<u32>>>,
    query_cache: RefCell<HashMap<QueryKey, Option<u32>>>,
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

impl SystemFonts {
    pub fn load() -> Result<Self, FontError> {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        if db.is_empty() {
            return Err(FontError::NoFonts);
        }
        let pick = |db: &fontdb::Database, list: &[&str]| {
            list.iter()
                .find(|n| {
                    db.faces()
                        .any(|f| f.families.iter().any(|(fam, _)| fam == *n))
                })
                .map(|s| s.to_string())
        };
        if let Some(n) = pick(&db, SERIF) {
            db.set_serif_family(n);
        }
        if let Some(n) = pick(&db, SANS) {
            db.set_sans_serif_family(n.clone());
            db.set_cursive_family(n.clone());
            db.set_fantasy_family(n);
        }
        if let Some(n) = pick(&db, MONO) {
            db.set_monospace_family(n);
        }
        Ok(SystemFonts {
            db,
            faces: RefCell::new(vec![]),
            loaded: RefCell::new(HashMap::new()),
            fallback_cache: RefCell::new(HashMap::new()),
            query_cache: RefCell::new(HashMap::new()),
        })
    }

    pub fn face_count(&self) -> usize {
        self.db.len()
    }

    fn load_face(&self, id: fontdb::ID) -> Option<u32> {
        if let Some(i) = self.loaded.borrow().get(&id) {
            return Some(*i);
        }
        let (data, index) = self.db.with_face_data(id, |d, i| (d.to_vec(), i))?;
        let f = ttf_parser::Face::parse(&data, index).ok()?;
        let upem = f.units_per_em() as f32;
        let (ascent, descent) = (f.ascender() as f32, -(f.descender() as f32));
        let mut faces = self.faces.borrow_mut();
        let i = faces.len() as u32;
        faces.push(Face {
            data: Arc::new(data),
            index,
            upem,
            ascent,
            descent,
        });
        self.loaded.borrow_mut().insert(id, i);
        Some(i)
    }

    fn primary(&self, key: &FontKey) -> Option<u32> {
        let ck = (key.families.clone(), key.weight, key.italic);
        if let Some(v) = self.query_cache.borrow().get(&ck) {
            return *v;
        }
        let fams: Vec<fontdb::Family> = key
            .families
            .iter()
            .map(|f| match f.to_ascii_lowercase().as_str() {
                "serif" => fontdb::Family::Serif,
                "sans-serif" | "system-ui" | "ui-sans-serif" => fontdb::Family::SansSerif,
                "monospace" | "ui-monospace" => fontdb::Family::Monospace,
                "cursive" => fontdb::Family::Cursive,
                "fantasy" => fontdb::Family::Fantasy,
                _ => fontdb::Family::Name(f),
            })
            .chain(std::iter::once(fontdb::Family::Serif))
            .collect();
        let q = fontdb::Query {
            families: &fams,
            weight: fontdb::Weight(key.weight),
            stretch: fontdb::Stretch::Normal,
            style: if key.italic {
                fontdb::Style::Italic
            } else {
                fontdb::Style::Normal
            },
        };
        let r = self.db.query(&q).and_then(|id| self.load_face(id));
        self.query_cache.borrow_mut().insert(ck, r);
        r
    }

    fn has_glyph(&self, face: u32, c: char) -> bool {
        let faces = self.faces.borrow();
        let f = &faces[face as usize];
        ttf_parser::Face::parse(&f.data, f.index)
            .ok()
            .and_then(|p| p.glyph_index(c))
            .is_some()
    }

    fn fallback(&self, c: char) -> Option<u32> {
        if let Some(v) = self.fallback_cache.borrow().get(&c) {
            return *v;
        }
        let ids: Vec<fontdb::ID> = self.db.faces().map(|f| f.id).collect();
        let mut r = None;
        for id in ids {
            let covers = self.db.with_face_data(id, |d, i| {
                ttf_parser::Face::parse(d, i)
                    .ok()
                    .and_then(|p| p.glyph_index(c))
                    .is_some()
            });
            if covers == Some(true) {
                r = self.load_face(id);
                break;
            }
        }
        self.fallback_cache.borrow_mut().insert(c, r);
        r
    }

    fn shape_run(&self, face: u32, text: &str, size: f32, x0: f32, out: &mut Vec<Glyph>) -> f32 {
        let faces = self.faces.borrow();
        let f = &faces[face as usize];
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
    }
}

impl Shaper for SystemFonts {
    fn shape(&self, text: &str, key: &FontKey) -> Shaped {
        let Some(primary) = self.primary(key) else {
            return Shaped {
                width: 0.0,
                glyphs: vec![],
            };
        };
        // Split into runs by covering face (primary first, then per-character fallback).
        let mut runs: Vec<(u32, String)> = vec![];
        for c in text.chars() {
            let face = if self.has_glyph(primary, c) || c.is_whitespace() {
                primary
            } else {
                self.fallback(c).unwrap_or(primary)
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
        match self.primary(key) {
            Some(i) => {
                let faces = self.faces.borrow();
                let f = &faces[i as usize];
                FontMetrics {
                    ascent: f.ascent * key.size / f.upem,
                    descent: f.descent * key.size / f.upem,
                }
            }
            None => FontMetrics {
                ascent: key.size * 0.8,
                descent: key.size * 0.2,
            },
        }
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

impl GlyphOutlines for SystemFonts {
    fn units_per_em(&self, font: u32) -> Option<f32> {
        self.faces.borrow().get(font as usize).map(|f| f.upem)
    }
    fn outline(&self, font: u32, glyph: u16, sink: &mut dyn OutlineSink) -> bool {
        let faces = self.faces.borrow();
        let Some(f) = faces.get(font as usize) else {
            return false;
        };
        let Ok(p) = ttf_parser::Face::parse(&f.data, f.index) else {
            return false;
        };
        p.outline_glyph(ttf_parser::GlyphId(glyph), &mut Bridge(sink))
            .is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn bold_is_wider_or_equal_and_fallback_finds_cjk_if_installed() {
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
        // Fallback: a CJK character either finds a covering face or reports glyph id 0 (.notdef).
        let s = f.shape("\u{4e2d}", &k);
        assert_eq!(s.glyphs.len(), 1);
    }
}
