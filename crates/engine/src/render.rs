//! Opens documents and draws their pages.

use crate::layout::{self, Placement, Sheet};
use crate::pwg::PwgReader;
use anyhow::{Context, Result, anyhow, ensure};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage, imageops};
use jambatan_core::{DocFormat, Settings};
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

/// More pages than this is a mistake or an attack.
pub const MAX_PAGES: usize = 5_000;
const UM_PER_PT: f64 = 25_400.0 / 72.0;

/// Drawn pixels, top row first, opaque RGBA.
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pixels: Pixels,
}

enum Pixels {
    Drawn(Pixmap),
    Plain(Vec<u8>),
}

impl Raster {
    pub fn rgba(&self) -> &[u8] {
        match &self.pixels {
            // The background is opaque, so premultiplied and plain colour are
            // the same.
            Pixels::Drawn(p) => p.data_as_u8_slice(),
            Pixels::Plain(v) => v,
        }
    }
}

enum Kind {
    Pdf(Box<Pdf>),
    Photo(RgbImage),
    Pwg { data: Vec<u8> },
}

pub struct Document {
    kind: Kind,
    /// Width and height in micrometres.
    pages: Vec<(f64, f64)>,
}

impl Document {
    pub fn open(path: &Path, format: DocFormat) -> Result<Self> {
        let data = std::fs::read(path).context("cannot read the document")?;
        Self::from_bytes(data, format)
    }

    pub fn from_bytes(data: Vec<u8>, format: DocFormat) -> Result<Self> {
        guarded(|| Self::parse(data, format))
    }

    fn parse(data: Vec<u8>, format: DocFormat) -> Result<Self> {
        match format {
            DocFormat::Pdf => {
                let pdf = Pdf::new(data).map_err(|e| {
                    let e = format!("{e:?}");
                    if e.to_lowercase().contains("password") || e.to_lowercase().contains("decrypt") {
                        anyhow!("the PDF is protected with a password")
                    } else {
                        anyhow!("the PDF cannot be read ({e})")
                    }
                })?;
                let pages: Vec<_> = pdf
                    .pages()
                    .iter()
                    .map(|p| {
                        let (w, h) = p.render_dimensions();
                        (w as f64 * UM_PER_PT, h as f64 * UM_PER_PT)
                    })
                    .collect();
                ensure!(!pages.is_empty(), "the PDF has no pages");
                ensure!(pages.len() <= MAX_PAGES, "the PDF has too many pages");
                ensure!(
                    pages.iter().all(|p| p.0 >= 1_000.0 && p.1 >= 1_000.0),
                    "the PDF has a page without a size"
                );
                Ok(Self { kind: Kind::Pdf(Box::new(pdf)), pages })
            }
            DocFormat::Jpeg | DocFormat::Png => {
                let mut dec = ImageReader::new(Cursor::new(data))
                    .with_guessed_format()?
                    .into_decoder()
                    .context("the picture cannot be read")?;
                let turn = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
                let mut img = DynamicImage::from_decoder(dec).context("the picture is damaged")?;
                img.apply_orientation(turn);
                let img = on_white(img);
                // Pictures rarely carry a true size. Only the shape matters,
                // because they are fitted to the paper.
                let um = 25_400.0 / 150.0;
                let pages = vec![(img.width() as f64 * um, img.height() as f64 * um)];
                Ok(Self { kind: Kind::Photo(img), pages })
            }
            DocFormat::PwgRaster => {
                let mut pages = Vec::new();
                let mut r = PwgReader::new(&data)?;
                while let Some(p) = r.next_page()? {
                    pages.push((
                        p.image.width() as f64 * 25_400.0 / p.dpi.0 as f64,
                        p.image.height() as f64 * 25_400.0 / p.dpi.1 as f64,
                    ));
                    ensure!(pages.len() <= MAX_PAGES, "the document has too many pages");
                }
                ensure!(!pages.is_empty(), "the document has no pages");
                Ok(Self { kind: Kind::Pwg { data }, pages })
            }
            DocFormat::Raw => Err(anyhow!("printer data has no pages to draw")),
        }
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Width and height of a page in micrometres.
    pub fn page_size(&self, index: usize) -> (f64, f64) {
        self.pages[index]
    }

    pub fn is_photo(&self) -> bool {
        matches!(self.kind, Kind::Photo(_))
    }

    /// Whether any of the pages has colour, judged on small previews.
    pub fn has_color(&self, pages: &[usize]) -> bool {
        struct Look<'a> {
            doc: &'a Document,
            found: bool,
        }
        impl PageSink for Look<'_> {
            fn begin(&mut self, index: usize) -> Result<Sheet> {
                Ok(preview_sheet(self.doc.pages[index], 36.0))
            }
            fn band(&mut self, _: u32, r: &Raster) -> Result<()> {
                self.found = r.rgba().chunks_exact(4).any(is_colored);
                // Stop at the first coloured page.
                ensure!(!self.found, "found");
                Ok(())
            }
        }
        let mut look = Look { doc: self, found: false };
        let _ = self.draw(pages, &Settings::default(), &mut look);
        look.found
    }

    /// Draws pages one at a time, each as one or more bands from top to
    /// bottom, so that memory stays bounded whatever the paper size.
    pub fn draw(&self, pages: &[usize], settings: &Settings, sink: &mut dyn PageSink) -> Result<()> {
        let page = |i: usize, sink: &mut dyn PageSink, band: &mut dyn FnMut(&Sheet, &Placement) -> Result<Raster>| {
            let sheet = sink.begin(i)?;
            let (w, h) = self.pages[i];
            let place = layout::place(w, h, &sheet, settings.scaling, settings.orientation, self.is_photo());
            let total = sheet.px_h();
            let step = (BAND_PIXELS / sheet.px_w()).clamp(1, 32_768);
            let mut y = 0;
            while y < total {
                let rows = step.min(total - y);
                let mut s = sheet;
                s.area_h = rows as f64 * 25_400.0 / s.dpi_y;
                let mut p = place;
                p.f -= y as f64;
                sink.band(y, &band(&s, &p)?)?;
                y += rows;
            }
            sink.end()
        };
        match &self.kind {
            Kind::Pdf(pdf) => {
                let cache = RenderCache::new();
                let interp = InterpreterSettings::default();
                for &i in pages {
                    page(i, sink, &mut |s, p| {
                        guarded(|| draw_pdf(pdf, i, &cache, &interp, s, p))
                            .with_context(|| format!("page {} cannot be drawn", i + 1))
                    })?;
                }
            }
            Kind::Photo(img) => {
                for &i in pages {
                    let mut src = None;
                    page(i, sink, &mut |s, p| Ok(draw_image(img, &mut src, self.pages[i], s, p)))?;
                }
            }
            Kind::Pwg { data } => {
                let mut reader = PwgReader::new(data)?;
                let mut at = 0;
                let mut current: Option<(usize, RgbImage)> = None;
                for &i in pages {
                    if i < at && current.as_ref().is_none_or(|c| c.0 != i) {
                        // Going back means reading from the start again.
                        reader = PwgReader::new(data)?;
                        at = 0;
                    }
                    while at <= i {
                        let p = reader.next_page()?.context("the document is cut short")?;
                        current = Some((at, p.image));
                        at += 1;
                    }
                    let img = &current.as_ref().context("missing page")?.1;
                    let mut src = None;
                    page(i, sink, &mut |s, p| Ok(draw_image(img, &mut src, self.pages[i], s, p)))?;
                }
            }
        }
        Ok(())
    }
}

/// Receives drawn pages.
pub trait PageSink {
    /// A page of the document is about to be drawn; tells how the sheet looks.
    fn begin(&mut self, index: usize) -> Result<Sheet>;
    /// Part of the page, starting `y` pixels from the top.
    fn band(&mut self, y: u32, raster: &Raster) -> Result<()>;
    fn end(&mut self) -> Result<()> {
        Ok(())
    }
}

/// An A4 page at 600 dpi takes two bands of about 70 MB.
const BAND_PIXELS: u32 = 18_000_000;

/// A sheet exactly the size of the page, for previews.
pub fn preview_sheet((w, h): (f64, f64), dpi: f64) -> Sheet {
    Sheet {
        paper_w: w,
        paper_h: h,
        off_x: 0.0,
        off_y: 0.0,
        area_w: w,
        area_h: h,
        dpi_x: dpi,
        dpi_y: dpi,
    }
}

pub(crate) fn is_colored(px: &[u8]) -> bool {
    // Conversions between colour spaces leave neutral greys slightly off.
    let (max, min) = (px[0].max(px[1]).max(px[2]), px[0].min(px[1]).min(px[2]));
    max - min > 6
}

/// Documents come from other people. A bug in a parser must cost one job, not
/// the whole service.
fn guarded<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err(anyhow!("the document is damaged")))
}

fn draw_pdf<'a>(
    pdf: &'a Pdf,
    index: usize,
    cache: &RenderCache<'a>,
    interp: &InterpreterSettings,
    sheet: &Sheet,
    p: &Placement,
) -> Result<Raster> {
    let page = &pdf.pages()[index];
    let (w, h) = (sheet.px_w(), sheet.px_h());
    let (w16, h16) = (
        u16::try_from(w).context("the paper is too large")?,
        u16::try_from(h).context("the paper is too large")?,
    );
    let mut ctx = RenderContext::new(w16, h16);
    let transform = Affine::new([p.a, p.b, p.c, p.d, p.e, p.f])
        * Affine::scale(UM_PER_PT)
        * page.initial_transform(true).to_kurbo();
    let settings = RenderSettings { hinting: false, ..Default::default() };
    hayro::render_into(page, cache, interp, &settings, &mut ctx, transform);
    ctx.flush();
    let mut px = Pixmap::new(w16, h16);
    ctx.render_with(
        &mut px,
        &mut Resources::default(),
        RasterizerSettings { target_init: TargetInit::Clear(WHITE), ..Default::default() },
    );
    Ok(Raster { width: w, height: h, pixels: Pixels::Drawn(px) })
}

/// `prepared` keeps the turned and shrunk picture between bands of one page.
fn draw_image(
    img: &RgbImage,
    prepared: &mut Option<RgbImage>,
    (page_w, page_h): (f64, f64),
    sheet: &Sheet,
    p: &Placement,
) -> Raster {
    let (w, h) = (sheet.px_w(), sheet.px_h());
    let (x0, y0) = p.apply(0.0, 0.0);
    let (x1, y1) = p.apply(page_w, page_h);
    let (left, right) = (x0.min(x1).round() as i64, x0.max(x1).round() as i64);
    let (top, bottom) = (y0.min(y1).round() as i64, y0.max(y1).round() as i64);
    let (tw, th) = ((right - left).max(1) as u32, (bottom - top).max(1) as u32);
    let src = prepared.get_or_insert_with(|| {
        let turned = if p.rotated { imageops::rotate90(img) } else { img.clone() };
        let (sw, sh) = turned.dimensions();
        // Shrink once with proper averaging; enlarging happens per band.
        if tw < sw || th < sh {
            imageops::resize(&turned, tw.min(sw), th.min(sh), imageops::FilterType::Triangle)
        } else {
            turned
        }
    });
    let (sw, sh) = src.dimensions();
    let raw = src.as_raw();
    // Position in the source for each target pixel, as index and 8-bit weight.
    let map = |n: i64, target: u32, source: u32| -> (usize, usize, u32) {
        let at = ((n as f64 + 0.5) * source as f64 / target as f64 - 0.5).clamp(0.0, (source - 1) as f64);
        let i = at as usize;
        (i, (i + 1).min(source as usize - 1), ((at - i as f64) * 256.0) as u32)
    };
    let mut out = vec![255u8; w as usize * h as usize * 4];
    let (from, to) = (left.max(0), right.min(w as i64));
    let columns: Vec<_> = (from..to).map(|x| map(x - left, tw, sw)).collect();
    for y in top.max(0)..bottom.min(h as i64) {
        let (r0, r1, fy) = map(y - top, th, sh);
        let (r0, r1) = (r0 * sw as usize, r1 * sw as usize);
        let start = (y as usize * w as usize + from as usize) * 4;
        for (d, &(c0, c1, fx)) in out[start..].chunks_exact_mut(4).zip(&columns) {
            for k in 0..3 {
                let px = |r: usize, c: usize| raw[(r + c) * 3 + k] as u32;
                let upper = px(r0, c0) * (256 - fx) + px(r0, c1) * fx;
                let lower = px(r1, c0) * (256 - fx) + px(r1, c1) * fx;
                d[k] = ((upper * (256 - fy) + lower * fy + 32_768) >> 16) as u8;
            }
        }
    }
    Raster { width: w, height: h, pixels: Pixels::Plain(out) }
}

fn on_white(img: DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.into_rgb8();
    }
    let src = img.into_rgba8();
    RgbImage::from_fn(src.width(), src.height(), |x, y| {
        let [r, g, b, a] = src.get_pixel(x, y).0;
        let mix = |c: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32) + 127) / 255) as u8;
        image::Rgb([mix(r), mix(g), mix(b)])
    })
}

/// The resolution to draw at: the printer's own, divided by a whole number so
/// that tiles meet exactly, and capped to keep spool files reasonable.
pub fn render_dpi(device: u32, pages: usize) -> u32 {
    let cap = if pages > 20 { 300 } else { 600 };
    let device = device.max(1);
    // 720 dpi printers get 360, 1200 dpi printers get 600.
    device / device.div_ceil(cap).max(1)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A PDF with coloured rectangles at known places. Coordinates in points
    /// from the bottom left, as PDF has them.
    pub fn pdf(w: f64, h: f64, pages: &[&str]) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut at = Vec::new();
        let mut obj = |out: &mut Vec<u8>, body: String| {
            at.push(out.len());
            let n = at.len();
            out.extend(format!("{n} 0 obj\n{body}\nendobj\n").bytes());
        };
        let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", 3 + i * 2)).collect();
        obj(&mut out, "<< /Type /Catalog /Pages 2 0 R >>".into());
        obj(&mut out, format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()));
        for (i, c) in pages.iter().enumerate() {
            obj(
                &mut out,
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Contents {} 0 R /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >>",
                    4 + i * 2
                ),
            );
            obj(&mut out, format!("<< /Length {} >>\nstream\n{c}\nendstream", c.len()));
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1).bytes());
        for a in &at {
            out.extend(format!("{a:010} 00000 n \n").bytes());
        }
        out.extend(
            format!("trailer << /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", at.len() + 1).bytes(),
        );
        out
    }

    struct Whole {
        sheet: Sheet,
        rows: Vec<u8>,
        bands: usize,
    }

    impl PageSink for Whole {
        fn begin(&mut self, _: usize) -> Result<Sheet> {
            Ok(self.sheet)
        }
        fn band(&mut self, y: u32, r: &Raster) -> Result<()> {
            assert_eq!(self.rows.len(), y as usize * r.width as usize * 4);
            self.rows.extend_from_slice(r.rgba());
            self.bands += 1;
            Ok(())
        }
    }

    fn px(r: &Whole, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * r.sheet.px_w() + x) * 4) as usize;
        r.rows[i..i + 3].try_into().unwrap()
    }

    fn draw_one(d: &Document, sheet: Sheet) -> Whole {
        let mut w = Whole { sheet, rows: vec![], bands: 0 };
        d.draw(&[0], &Settings::default(), &mut w).unwrap();
        assert_eq!(w.rows.len(), (sheet.px_w() * sheet.px_h() * 4) as usize);
        w
    }

    #[test]
    fn pdf_marks_land_where_they_should() {
        // A red square, 1 inch, whose top left corner is 1 inch from the top
        // left of an A4 page.
        let data = pdf(595.0, 842.0, &["1 0 0 rg 72 698 72 72 re f"]);
        let d = Document::from_bytes(data, DocFormat::Pdf).unwrap();
        let mut s = preview_sheet(d.page_size(0), 100.0);
        let r = draw_one(&d, s);
        assert_eq!(px(&r, 150, 150), [255, 0, 0]);
        assert_eq!(px(&r, 95, 150), [255, 255, 255]);
        assert_eq!(px(&r, 205, 150), [255, 255, 255]);
        // Same page on a printer that cannot print the outer 1/4 inch: the
        // square stays at the same place on the paper.
        s.off_x = 6_350.0;
        s.off_y = 6_350.0;
        s.area_w -= 12_700.0;
        s.area_h -= 12_700.0;
        let r = draw_one(&d, s);
        assert_eq!(px(&r, 80, 80), [255, 0, 0]);
        assert_eq!(px(&r, 70, 80), [255, 255, 255]);
    }

    #[test]
    fn large_sheets_come_in_bands_without_seams() {
        // A slanted line crosses every row; each row must have it once.
        let data = pdf(595.0, 842.0, &["4 w 0 0 1 RG 0 0 m 595 842 l S"]);
        let d = Document::from_bytes(data, DocFormat::Pdf).unwrap();
        let r = draw_one(&d, preview_sheet(d.page_size(0), 600.0));
        assert_eq!(r.bands, 2);
        let (w, h) = (r.sheet.px_w(), r.sheet.px_h());
        for y in (50..h - 50).step_by(7).chain(3600..3640) {
            let x = (h - y) as u64 * w as u64 / h as u64;
            assert_eq!(px(&r, x as u32, y), [0, 0, 255], "row {y}");
        }
    }

    #[test]
    fn colour_is_detected_on_the_chosen_pages_only() {
        let data = pdf(200.0, 200.0, &["0.5 g 10 10 90 90 re f", "0 0 1 rg 10 10 90 90 re f"]);
        let d = Document::from_bytes(data, DocFormat::Pdf).unwrap();
        assert_eq!(d.page_count(), 2);
        assert!(!d.has_color(&[0]));
        assert!(d.has_color(&[0, 1]));
    }

    #[test]
    fn damaged_documents_are_errors() {
        for f in [DocFormat::Pdf, DocFormat::Png, DocFormat::Jpeg, DocFormat::PwgRaster] {
            assert!(Document::from_bytes(b"garbage".to_vec(), f).is_err());
            assert!(Document::from_bytes(Vec::new(), f).is_err());
        }
        let data = pdf(200.0, 200.0, &["0 g"]);
        let _ = Document::from_bytes(data[..data.len() / 2].to_vec(), DocFormat::Pdf);
    }

    #[test]
    fn photos_fill_the_sheet_and_transparency_is_white() {
        let mut img = image::RgbaImage::from_pixel(300, 100, image::Rgba([0, 0, 255, 255]));
        img.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let d = Document::from_bytes(png, DocFormat::Png).unwrap();
        // Portrait sheet: the wide picture is turned and spans the length.
        let r = draw_one(&d, preview_sheet((100_000.0, 300_000.0), 25.4));
        assert_eq!(px(&r, 50, 5), [0, 0, 255]);
        assert_eq!(px(&r, 50, 295), [0, 0, 255]);
        assert_eq!(px(&r, 99, 0), [255, 255, 255]);
    }

    #[test]
    fn render_resolution_divides_the_device_resolution() {
        assert_eq!(render_dpi(600, 1), 600);
        assert_eq!(render_dpi(1200, 1), 600);
        assert_eq!(render_dpi(720, 1), 360);
        assert_eq!(render_dpi(1200, 50), 300);
        assert_eq!(render_dpi(203, 1), 203);
    }
}
