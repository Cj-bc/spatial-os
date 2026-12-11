//! Images a model file uses as its surface's color (PNG or JPEG). The host draws only
//! a color per vertex, so a viewer looks a texture up at each vertex: the finer the
//! model, the closer that comes to the picture.

use std::io::Cursor;

/// The largest picture read, in pixels along a side.
const MAX_SIDE: usize = 8192;

pub struct Image {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

impl Image {
    /// Reads a PNG or JPEG file.
    pub fn decode(bytes: &[u8]) -> Result<Image, String> {
        if bytes.starts_with(b"\x89PNG") {
            png_image(bytes)
        } else if bytes.starts_with(&[0xff, 0xd8]) {
            jpeg_image(bytes)
        } else {
            Err("a texture is neither PNG nor JPEG".into())
        }
    }

    /// The color at (`u`, `v`), each 0..1 across the picture and repeating outside it,
    /// mixed from the four nearest pixels. Channels are 0..1.
    pub fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let x = u.rem_euclid(1.0) * self.width as f32 - 0.5;
        let y = v.rem_euclid(1.0) * self.height as f32 - 0.5;
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let wrap = |i: f32, n: usize| (i as isize).rem_euclid(n as isize) as usize;
        let pixel = |dx: f32, dy: f32| {
            let i = (wrap(y0 + dy, self.height) * self.width + wrap(x0 + dx, self.width)) * 4;
            [0, 1, 2, 3].map(|k| self.rgba[i + k] as f32 / 255.0)
        };
        let (a, b, c, d) = (
            pixel(0.0, 0.0),
            pixel(1.0, 0.0),
            pixel(0.0, 1.0),
            pixel(1.0, 1.0),
        );
        [0, 1, 2, 3].map(|k| {
            let top = a[k] + (b[k] - a[k]) * fx;
            let bottom = c[k] + (d[k] - c[k]) * fx;
            top + (bottom - top) * fy
        })
    }
}

fn png_image(bytes: &[u8]) -> Result<Image, String> {
    use png::{BitDepth, ColorType, Transformations};
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("a PNG texture: {e}"))?;
    let (width, height) = {
        let info = reader.info();
        (info.width as usize, info.height as usize)
    };
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err("a texture is too large".into());
    }
    let size = reader
        .output_buffer_size()
        .ok_or("a texture is too large")?;
    let mut buf = vec![0; size];
    let frame = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("a PNG texture: {e}"))?;
    if frame.bit_depth != BitDepth::Eight {
        return Err("a PNG texture has an unusual bit depth".into());
    }
    let channels = match frame.color_type {
        ColorType::Grayscale => 1,
        ColorType::GrayscaleAlpha => 2,
        ColorType::Rgb => 3,
        ColorType::Rgba => 4,
        ColorType::Indexed => return Err("a PNG texture kept its palette".into()),
    };
    let rgba = buf[..width * height * channels]
        .chunks_exact(channels)
        .flat_map(|p| match *p {
            [l] => [l, l, l, 255],
            [l, a] => [l, l, l, a],
            [r, g, b] => [r, g, b, 255],
            [r, g, b, a] => [r, g, b, a],
            _ => unreachable!("channels is 1 to 4"),
        })
        .collect();
    Ok(Image {
        width,
        height,
        rgba,
    })
}

fn jpeg_image(bytes: &[u8]) -> Result<Image, String> {
    use zune_core::bytestream::ZCursor;
    use zune_core::colorspace::ColorSpace;
    use zune_core::options::DecoderOptions;
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_max_width(MAX_SIDE)
        .set_max_height(MAX_SIDE);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    let rgba = decoder
        .decode()
        .map_err(|e| format!("a JPEG texture: {e:?}"))?;
    let info = decoder.info().ok_or("a JPEG texture has no size")?;
    let (width, height) = (info.width as usize, info.height as usize);
    if rgba.len() != width * height * 4 {
        return Err("a JPEG texture did not decode to RGBA".into());
    }
    Ok(Image {
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A PNG of `width` by `height` RGBA pixels.
    pub fn png_file(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, width, height);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(rgba).unwrap();
        out
    }

    #[test]
    fn reads_a_png_and_samples_between_pixels() {
        // Red on the left, blue on the right.
        let img = Image::decode(&png_file(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255])).unwrap();
        assert_eq!(img.sample(0.25, 0.5), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(img.sample(0.75, 0.5), [0.0, 0.0, 1.0, 1.0]);
        let middle = img.sample(0.5, 0.5);
        assert!((middle[0] - 0.5).abs() < 1e-5 && (middle[2] - 0.5).abs() < 1e-5);
        assert_eq!(img.sample(1.25, -3.5), img.sample(0.25, 0.5), "it repeats");
    }

    #[test]
    fn refuses_what_is_not_a_picture() {
        assert!(Image::decode(b"GIF89a").is_err());
        assert!(Image::decode(b"\x89PNG\r\n\x1a\n").is_err());
        assert!(Image::decode(&[0xff, 0xd8, 0xff]).is_err());
    }
}
