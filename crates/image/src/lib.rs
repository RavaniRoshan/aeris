//! Image decoding with resource limits (ADR 0008). PNG only; other formats report
//! `Unsupported`. Output is premultiplied RGBA8.
#![forbid(unsafe_code)]

pub const MAX_SIDE: u32 = 16384;
pub const MAX_PIXELS: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Premultiplied RGBA8, row-major.
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    Unsupported(&'static str),
    Invalid(String),
    LimitExceeded(&'static str),
}

pub fn decode(bytes: &[u8]) -> Result<Image, ImageError> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return decode_png(bytes);
    }
    if bytes.starts_with(b"GIF8") {
        return Err(ImageError::Unsupported("GIF images"));
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        return Err(ImageError::Unsupported("JPEG images"));
    }
    Err(ImageError::Unsupported("image format"))
}

fn decode_png(bytes: &[u8]) -> Result<Image, ImageError> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    dec.set_limits(png::Limits {
        bytes: (MAX_PIXELS * 8) as usize,
    });
    let mut reader = dec
        .read_info()
        .map_err(|e| ImageError::Invalid(e.to_string()))?;
    let info = reader.info();
    let (w, h) = (info.width, info.height);
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || w as u64 * h as u64 > MAX_PIXELS {
        return Err(ImageError::LimitExceeded("image dimensions"));
    }
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let frame = reader
        .next_frame(&mut buf)
        .map_err(|e| ImageError::Invalid(e.to_string()))?;
    let data = &buf[..frame.buffer_size()];
    let n = (w * h) as usize;
    let mut rgba = Vec::with_capacity(n * 4);
    let px = |r: u8, g: u8, b: u8, a: u8, out: &mut Vec<u8>| {
        let m = |c: u8| ((c as u16 * a as u16 + 127) / 255) as u8;
        out.extend_from_slice(&[m(r), m(g), m(b), a]);
    };
    match frame.color_type {
        png::ColorType::Rgba => {
            for p in data.as_chunks::<4>().0.iter().take(n) {
                px(p[0], p[1], p[2], p[3], &mut rgba);
            }
        }
        png::ColorType::Rgb => {
            for p in data.as_chunks::<3>().0.iter().take(n) {
                px(p[0], p[1], p[2], 255, &mut rgba);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for p in data.as_chunks::<2>().0.iter().take(n) {
                px(p[0], p[0], p[0], p[1], &mut rgba);
            }
        }
        png::ColorType::Grayscale => {
            for p in data.iter().take(n) {
                px(*p, *p, *p, 255, &mut rgba);
            }
        }
        png::ColorType::Indexed => return Err(ImageError::Invalid("unexpanded palette".into())),
    }
    if rgba.len() != n * 4 {
        return Err(ImageError::Invalid("short image data".into()));
    }
    Ok(Image {
        width: w,
        height: h,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(w: u32, h: u32, ct: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        {
            let mut e = png::Encoder::new(&mut out, w, h);
            e.set_color(ct);
            e.set_depth(png::BitDepth::Eight);
            let mut wr = e.write_header().unwrap();
            wr.write_image_data(data).unwrap();
        }
        out
    }

    #[test]
    fn decodes_color_types_premultiplied() {
        let rgba = encode(1, 1, png::ColorType::Rgba, &[255, 0, 0, 128]);
        assert_eq!(decode(&rgba).unwrap().rgba, vec![128, 0, 0, 128]);
        let rgb = encode(2, 1, png::ColorType::Rgb, &[0, 255, 0, 1, 2, 3]);
        assert_eq!(
            decode(&rgb).unwrap().rgba,
            vec![0, 255, 0, 255, 1, 2, 3, 255]
        );
        let g = encode(1, 1, png::ColorType::Grayscale, &[7]);
        assert_eq!(decode(&g).unwrap().rgba, vec![7, 7, 7, 255]);
    }

    #[test]
    fn rejects_bad_input_without_panicking() {
        let ok = encode(4, 4, png::ColorType::Rgb, &[9; 48]);
        for cut in [8, 20, 33, ok.len() - 5] {
            assert!(decode(&ok[..cut]).is_err());
        }
        assert!(matches!(decode(b"GIF89a"), Err(ImageError::Unsupported(_))));
        assert!(decode(b"").is_err());
    }
}
