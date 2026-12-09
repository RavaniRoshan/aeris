//! CPU reference rasterizer for display lists (tiny-skia, ADR 0003).
#![forbid(unsafe_code)]

use aeris_layout::{DisplayList, GlyphOutlines, Item, OutlineSink, Rgba};
use std::collections::HashMap;
use tiny_skia::{FillRule, Mask, Paint, PathBuilder, Pixmap, Rect, Transform};

/// Hard bound on output surface size (pixels). Larger documents are clipped to this height.
pub const MAX_DIM: u32 = 16384;
pub const MAX_PIXELS: u64 = 64 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum RasterError {
    LimitExceeded(&'static str),
    Encode,
}

/// Clip mask built for a clip rectangle.
type CachedMask = Option<((f32, f32, f32, f32), Mask)>;

struct PB(PathBuilder);
impl OutlineSink for PB {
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
        self.0.cubic_to(x1, y1, x2, y2, x, y)
    }
    fn close(&mut self) {
        self.0.close()
    }
}

fn color(c: Rgba) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.0, c.1, c.2, c.3)
}

pub struct Raster {
    pub pixmap: Pixmap,
    /// True if the document was taller than the allowed surface and was clipped.
    pub clipped: bool,
}

/// Rasterize `dl`. `max_height` optionally clips to a viewport.
pub fn rasterize(
    dl: &DisplayList,
    fonts: &dyn GlyphOutlines,
    max_height: Option<u32>,
) -> Result<Raster, RasterError> {
    let w = dl.width.ceil().max(1.0);
    if w > MAX_DIM as f32 {
        return Err(RasterError::LimitExceeded("width"));
    }
    let w = w as u32;
    let mut h = dl.height.ceil().max(1.0).min(MAX_DIM as f32) as u32;
    let mut clipped = dl.height.ceil() > MAX_DIM as f32;
    if let Some(m) = max_height {
        if h > m {
            h = m;
            clipped = true;
        }
    }
    if w as u64 * h as u64 > MAX_PIXELS {
        return Err(RasterError::LimitExceeded("pixels"));
    }
    let mut pm = Pixmap::new(w, h).ok_or(RasterError::LimitExceeded("pixmap allocation"))?;
    pm.fill(color(dl.background));
    let mut cache: HashMap<(u32, u16), Option<tiny_skia::Path>> = HashMap::new();
    // Clip stack of device-space rectangles (intersected); a mask is built lazily for paths.
    let mut clips: Vec<(f32, f32, f32, f32)> = vec![];
    let mut image_cache: HashMap<u32, Option<Pixmap>> = HashMap::new();
    let mut mask: CachedMask = None;
    let full = (0.0f32, 0.0f32, w as f32, h as f32);
    for it in &dl.items {
        let clip = *clips.last().unwrap_or(&full);
        let clipped_rect = |x: f32, y: f32, rw: f32, rh: f32| -> Option<Rect> {
            let x0 = x.max(clip.0);
            let y0 = y.max(clip.1);
            let x1 = (x + rw).min(clip.0 + clip.2);
            let y1 = (y + rh).min(clip.1 + clip.3);
            if x1 <= x0 || y1 <= y0 {
                return None;
            }
            Rect::from_xywh(x0, y0, x1 - x0, y1 - y0)
        };
        let clip_mask = |mask: &mut CachedMask| -> Option<Mask> {
            if clips.is_empty() {
                return None;
            }
            if mask.as_ref().is_some_and(|(r, _)| *r == clip) {
                return mask.as_ref().map(|(_, m)| m.clone());
            }
            let mut m = Mask::new(w, h)?;
            let r = Rect::from_xywh(clip.0, clip.1, clip.2.max(0.0), clip.3.max(0.0))?;
            m.fill_path(
                &PathBuilder::from_rect(r),
                FillRule::Winding,
                false,
                Transform::identity(),
            );
            *mask = Some((clip, m.clone()));
            Some(m)
        };
        match it {
            Item::Rect {
                x,
                y,
                w: rw,
                h: rh,
                color: c,
            } => {
                if let Some(r) = clipped_rect(*x, *y, *rw, *rh) {
                    let mut p = Paint::default();
                    p.set_color(color(*c));
                    p.anti_alias = false;
                    pm.fill_rect(r, &p, Transform::identity(), None);
                }
            }
            Item::Poly { points, color: c } => {
                let mut b = PathBuilder::new();
                for (i, (px, py)) in points.iter().enumerate() {
                    if i == 0 {
                        b.move_to(*px, *py);
                    } else {
                        b.line_to(*px, *py);
                    }
                }
                b.close();
                if let Some(path) = b.finish() {
                    let mut p = Paint::default();
                    p.set_color(color(*c));
                    p.anti_alias = false;
                    let m = clip_mask(&mut mask);
                    pm.fill_path(
                        &path,
                        &p,
                        FillRule::Winding,
                        Transform::identity(),
                        m.as_ref(),
                    );
                }
            }
            Item::PushClip { x, y, w: cw, h: ch } => {
                let x0 = x.max(clip.0);
                let y0 = y.max(clip.1);
                let x1 = (x + cw).min(clip.0 + clip.2).max(x0);
                let y1 = (y + ch).min(clip.1 + clip.3).max(y0);
                clips.push((x0, y0, x1 - x0, y1 - y0));
            }
            Item::PopClip => {
                clips.pop();
            }
            Item::Image {
                x,
                y,
                w: aw,
                h: ah,
                ox,
                oy,
                tw,
                th,
                image,
            } => {
                let Some(img) = dl.images.get(*image as usize) else {
                    continue;
                };
                let pix = image_cache.entry(*image).or_insert_with(|| {
                    let size = tiny_skia::IntSize::from_wh(img.width, img.height)?;
                    if img.rgba.len() != (img.width * img.height * 4) as usize {
                        return None;
                    }
                    Pixmap::from_vec(img.rgba.to_vec(), size)
                });
                let Some(pix) = pix.as_ref() else { continue };
                let Some(r) = clipped_rect(*x, *y, *aw, *ah) else {
                    continue;
                };
                if *tw <= 0.0 || *th <= 0.0 {
                    continue;
                }
                let t = Transform::from_row(
                    tw / img.width as f32,
                    0.0,
                    0.0,
                    th / img.height as f32,
                    *ox,
                    *oy,
                );
                let pat = tiny_skia::Pattern::new(
                    pix.as_ref(),
                    tiny_skia::SpreadMode::Repeat,
                    tiny_skia::FilterQuality::Nearest,
                    1.0,
                    t,
                );
                let p = Paint {
                    shader: pat,
                    anti_alias: false,
                    ..Default::default()
                };
                pm.fill_rect(r, &p, Transform::identity(), None);
            }
            Item::Glyphs {
                x,
                y,
                size,
                color: c,
                glyphs,
            } => {
                if *y - size * 2.0 > h as f32 || *y + size * 2.0 < clip.1 {
                    continue;
                }
                let mut p = Paint::default();
                p.set_color(color(*c));
                p.anti_alias = true;
                let m = clip_mask(&mut mask);
                for g in glyphs {
                    let path = cache.entry((g.font, g.id)).or_insert_with(|| {
                        let mut b = PB(PathBuilder::new());
                        if fonts.outline(g.font, g.id, &mut b) {
                            b.0.finish()
                        } else {
                            None
                        }
                    });
                    let (Some(path), Some(upem)) = (path.as_ref(), fonts.units_per_em(g.font))
                    else {
                        continue;
                    };
                    let s = size / upem;
                    let t = Transform::from_row(s, 0.0, 0.0, -s, x + g.x, y + g.y);
                    pm.fill_path(path, &p, FillRule::Winding, t, m.as_ref());
                }
            }
        }
    }
    Ok(Raster {
        pixmap: pm,
        clipped,
    })
}

impl Raster {
    pub fn png(&self) -> Result<Vec<u8>, RasterError> {
        self.pixmap.encode_png().map_err(|_| RasterError::Encode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aeris_layout::Item;

    struct NoFonts;
    impl GlyphOutlines for NoFonts {
        fn units_per_em(&self, _: u32) -> Option<f32> {
            None
        }
        fn outline(&self, _: u32, _: u16, _: &mut dyn OutlineSink) -> bool {
            false
        }
    }
    struct Square;
    impl GlyphOutlines for Square {
        fn units_per_em(&self, _: u32) -> Option<f32> {
            Some(1000.0)
        }
        fn outline(&self, _: u32, _: u16, s: &mut dyn OutlineSink) -> bool {
            s.move_to(0.0, 0.0);
            s.line_to(1000.0, 0.0);
            s.line_to(1000.0, 1000.0);
            s.line_to(0.0, 1000.0);
            s.close();
            true
        }
    }

    fn px(r: &Raster, x: u32, y: u32) -> (u8, u8, u8, u8) {
        let c = r.pixmap.pixel(x, y).unwrap().demultiply();
        (c.red(), c.green(), c.blue(), c.alpha())
    }

    #[test]
    fn background_rects_and_glyphs() {
        let dl = DisplayList {
            width: 20.0,
            height: 20.0,
            background: Rgba(255, 255, 255, 255),
            items: vec![
                Item::Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 10.0,
                    h: 10.0,
                    color: Rgba(255, 0, 0, 255),
                },
                Item::Glyphs {
                    x: 10.0,
                    y: 20.0,
                    size: 10.0,
                    color: Rgba(0, 0, 255, 255),
                    glyphs: vec![aeris_layout::Glyph {
                        font: 0,
                        id: 1,
                        x: 0.0,
                        y: 0.0,
                    }],
                },
            ],
            images: vec![],
        };
        let r = rasterize(&dl, &Square, None).unwrap();
        assert_eq!(px(&r, 5, 5), (255, 0, 0, 255));
        assert_eq!(px(&r, 15, 5), (255, 255, 255, 255));
        // Glyph square spans baseline-1em .. baseline, i.e. y 10..20, x 10..20.
        assert_eq!(px(&r, 15, 15), (0, 0, 255, 255));
        assert!(r.png().unwrap().starts_with(b"\x89PNG"));
        // Without outlines nothing is drawn for glyphs.
        let r = rasterize(&dl, &NoFonts, None).unwrap();
        assert_eq!(px(&r, 15, 15), (255, 255, 255, 255));
    }

    #[test]
    fn limits_and_clipping() {
        let dl = DisplayList {
            width: 20000.0,
            height: 10.0,
            background: Rgba(0, 0, 0, 255),
            items: vec![],
            images: vec![],
        };
        assert_eq!(
            rasterize(&dl, &NoFonts, None).err(),
            Some(RasterError::LimitExceeded("width"))
        );
        let dl = DisplayList {
            width: 10.0,
            height: 100.0,
            background: Rgba(0, 0, 0, 255),
            items: vec![],
            images: vec![],
        };
        let r = rasterize(&dl, &NoFonts, Some(50)).unwrap();
        assert!(r.clipped);
        assert_eq!(r.pixmap.height(), 50);
    }
}
