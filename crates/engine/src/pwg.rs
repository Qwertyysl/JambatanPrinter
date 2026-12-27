//! PWG Raster (PWG 5102.4), the format driverless clients may send.

use anyhow::{Context, Result, bail, ensure};
use image::RgbImage;

const HEADER: usize = 1796;
/// About A3 at 1200 dpi. Larger claims are treated as damaged files.
const MAX_PIXELS: u64 = 300_000_000;

pub struct PwgPage {
    pub image: RgbImage,
    pub dpi: (u32, u32),
}

pub struct PwgReader<'a> {
    data: &'a [u8],
    pos: usize,
}

struct Header {
    width: usize,
    height: usize,
    bits: u32,
    bytes_per_line: usize,
    space: u32,
    dpi: (u32, u32),
}

impl<'a> PwgReader<'a> {
    pub fn new(data: &'a [u8]) -> Result<Self> {
        ensure!(data.starts_with(b"RaS2"), "not a PWG raster file");
        Ok(Self { data, pos: 4 })
    }

    /// The next page, or `None` at the end.
    pub fn next_page(&mut self) -> Result<Option<PwgPage>> {
        if self.pos >= self.data.len() {
            return Ok(None);
        }
        let h = self.header()?;
        let mut img = RgbImage::new(h.width as u32, h.height as u32);
        let bytes_per_pixel = (h.bits as usize / 8).max(1);
        let mut line = vec![0u8; h.bytes_per_line];
        let mut y = 0;
        while y < h.height {
            let repeat = self.byte()? as usize + 1;
            self.line(&mut line, bytes_per_pixel, white(h.space))?;
            for _ in 0..repeat.min(h.height - y) {
                let start = y * h.width * 3;
                let row = &mut img.as_mut()[start..start + h.width * 3];
                expand(&line, row, &h);
                y += 1;
            }
        }
        Ok(Some(PwgPage { image: img, dpi: h.dpi }))
    }

    fn header(&mut self) -> Result<Header> {
        let raw = self
            .data
            .get(self.pos..self.pos + HEADER)
            .context("the raster file is cut short")?;
        self.pos += HEADER;
        let n = |at: usize| u32::from_be_bytes(raw[at..at + 4].try_into().unwrap());
        let h = Header {
            dpi: (n(276), n(280)),
            width: n(372) as usize,
            height: n(376) as usize,
            bits: n(388),
            bytes_per_line: n(392) as usize,
            space: n(400),
        };
        ensure!(
            h.width > 0 && h.height > 0 && (h.width as u64 * h.height as u64) <= MAX_PIXELS,
            "the raster page size is not plausible"
        );
        ensure!((36..=4800).contains(&h.dpi.0) && (36..=4800).contains(&h.dpi.1), "bad resolution");
        let samples = match h.space {
            1 | 19 | 20 => 3,
            0 | 3 | 18 => 1,
            other => bail!("unsupported raster colour space {other}"),
        };
        ensure!(
            matches!((samples, h.bits), (3, 24) | (3, 48) | (1, 1) | (1, 8) | (1, 16)),
            "unsupported raster depth {}",
            h.bits
        );
        ensure!(
            h.bytes_per_line as u64 == (h.width as u64 * h.bits as u64).div_ceil(8),
            "the raster header contradicts itself"
        );
        Ok(h)
    }

    fn byte(&mut self) -> Result<u8> {
        let b = *self.data.get(self.pos).context("the raster file is cut short")?;
        self.pos += 1;
        Ok(b)
    }

    fn line(&mut self, out: &mut [u8], bpp: usize, white: u8) -> Result<()> {
        let mut x = 0;
        while x < out.len() {
            let n = self.byte()?;
            match n {
                128 => {
                    out[x..].fill(white);
                    x = out.len();
                }
                0..=127 => {
                    let px = self.take(bpp)?;
                    for _ in 0..=n {
                        ensure!(x + bpp <= out.len(), "damaged raster line");
                        out[x..x + bpp].copy_from_slice(px);
                        x += bpp;
                    }
                }
                _ => {
                    let len = (257 - n as usize) * bpp;
                    ensure!(x + len <= out.len(), "damaged raster line");
                    out[x..x + len].copy_from_slice(self.take(len)?);
                    x += len;
                }
            }
        }
        Ok(())
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let s = self
            .data
            .get(self.pos..self.pos + n)
            .context("the raster file is cut short")?;
        self.pos += n;
        Ok(s)
    }
}

/// Black (`K`) counts ink, so zero is white; every other space counts light.
fn white(space: u32) -> u8 {
    if space == 3 { 0 } else { 0xff }
}

fn expand(line: &[u8], row: &mut [u8], h: &Header) {
    let ink = h.space == 3;
    match h.bits {
        24 => row.copy_from_slice(&line[..row.len()]),
        48 => {
            for (d, s) in row.iter_mut().zip(line.chunks_exact(2)) {
                *d = s[0];
            }
        }
        1 | 8 | 16 => {
            for (x, d) in row.chunks_exact_mut(3).enumerate() {
                let v = match h.bits {
                    1 => if line[x / 8] & (0x80 >> (x % 8)) != 0 { 255 } else { 0 },
                    8 => line[x],
                    _ => line[x * 2],
                };
                d.fill(if ink { 255 - v } else { v });
            }
        }
        _ => unreachable!("checked in header()"),
    }
}

#[cfg(test)]
pub(crate) fn sample(width: u32, height: u32, dpi: u32, body: &[u8]) -> Vec<u8> {
    let mut h = vec![0u8; HEADER];
    let mut set = |at: usize, v: u32| h[at..at + 4].copy_from_slice(&v.to_be_bytes());
    set(276, dpi);
    set(280, dpi);
    set(372, width);
    set(376, height);
    set(384, 8);
    set(388, 24);
    set(392, width.wrapping_mul(3));
    set(400, 19);
    let mut out = b"RaS2".to_vec();
    out.extend(h);
    out.extend(body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_runs_literals_and_repeated_lines() {
        // Four pixels wide, three lines: two equal lines (2 red, 2 literal),
        // then one line cleared to white.
        let body = [
            1, 1, 255, 0, 0, 255, 0, 0, 255, 0, 255, 0, // line ×2
            0, 128,
        ];
        let f = sample(4, 3, 300, &body);
        let mut r = PwgReader::new(&f).unwrap();
        let p = r.next_page().unwrap().unwrap();
        assert_eq!(p.dpi, (300, 300));
        assert_eq!(p.image.get_pixel(1, 1).0, [255, 0, 0]);
        assert_eq!(p.image.get_pixel(2, 0).0, [0, 0, 255]);
        assert_eq!(p.image.get_pixel(3, 1).0, [0, 255, 0]);
        assert_eq!(p.image.get_pixel(0, 2).0, [255, 255, 255]);
        assert!(r.next_page().unwrap().is_none());
    }

    #[test]
    fn damaged_files_are_errors_not_crashes() {
        let good = sample(4, 1, 300, &[0, 3, 1, 2, 3]);
        for cut in [5, 1000, good.len() - 1] {
            assert!(PwgReader::new(&good[..cut]).unwrap().next_page().is_err());
        }
        assert!(PwgReader::new(&sample(4, 1, 300, &[0, 9, 1, 2, 3])).unwrap().next_page().is_err());
        assert!(PwgReader::new(&sample(u32::MAX, 9, 300, &[])).unwrap().next_page().is_err());
        assert!(PwgReader::new(b"nope").is_err());
    }
}
