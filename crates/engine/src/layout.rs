//! Where a page lands on the sheet.

use jambatan_core::{Orientation, Scaling};

/// The sheet as the driver describes it. Lengths are micrometres; the raster
/// covers the printable area only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sheet {
    pub paper_w: f64,
    pub paper_h: f64,
    /// Top-left corner of the printable area on the paper.
    pub off_x: f64,
    pub off_y: f64,
    pub area_w: f64,
    pub area_h: f64,
    /// Raster resolution.
    pub dpi_x: f64,
    pub dpi_y: f64,
}

impl Sheet {
    pub fn px_w(&self) -> u32 {
        (self.area_w / 25_400.0 * self.dpi_x).round().max(1.0) as u32
    }
    pub fn px_h(&self) -> u32 {
        (self.area_h / 25_400.0 * self.dpi_y).round().max(1.0) as u32
    }
}

/// Maps page micrometres (origin top left, y down) to raster pixels:
/// `x' = a·x + c·y + e`, `y' = b·x + d·y + f`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
    pub rotated: bool,
}

impl Placement {
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }
}

/// `photo`: a picture without a meaningful page size, so it fills the sheet
/// instead of printing at some arbitrary size.
pub fn place(
    page_w: f64,
    page_h: f64,
    sheet: &Sheet,
    scaling: Scaling,
    orientation: Option<Orientation>,
    photo: bool,
) -> Placement {
    let landscape = |w: f64, h: f64| w > h * 1.005;
    let sheet_landscape = landscape(sheet.paper_w, sheet.paper_h);
    let rotated = match orientation {
        Some(o) => (o == Orientation::Landscape) != sheet_landscape,
        None => {
            landscape(page_w, page_h) != sheet_landscape
                && (landscape(page_w, page_h) || landscape(page_h, page_w))
        }
    };
    let (w, h) = if rotated { (page_h, page_w) } else { (page_w, page_h) };

    let near = |a: f64, b: f64| (a - b).abs() <= 2_000.0;
    let same_size = near(w, sheet.paper_w) && near(h, sheet.paper_h);
    let area_center = (
        sheet.off_x + sheet.area_w / 2.0,
        sheet.off_y + sheet.area_h / 2.0,
    );
    let paper_center = (sheet.paper_w / 2.0, sheet.paper_h / 2.0);
    let fit = (sheet.area_w / w).min(sheet.area_h / h);

    let (scale, center) = match scaling {
        // The document was laid out for this paper and has its own margins.
        Scaling::Auto if same_size && !photo => (1.0, paper_center),
        Scaling::Auto if photo => (fit, area_center),
        Scaling::Auto if fit < 1.0 => (fit, area_center),
        Scaling::Auto | Scaling::Actual => (1.0, paper_center),
        Scaling::Fit => (fit, area_center),
        Scaling::Fill => ((sheet.paper_w / w).max(sheet.paper_h / h), paper_center),
    };

    // Position on the paper, then relative to the printable area, in pixels.
    let left = center.0 - w * scale / 2.0 - sheet.off_x;
    let top = center.1 - h * scale / 2.0 - sheet.off_y;
    let kx = sheet.dpi_x / 25_400.0;
    let ky = sheet.dpi_y / 25_400.0;
    if rotated {
        // A quarter turn clockwise: (x, y) → (page_h − y, x).
        Placement {
            a: 0.0,
            b: scale * ky,
            c: -scale * kx,
            d: 0.0,
            e: (left + page_h * scale) * kx,
            f: top * ky,
            rotated,
        }
    } else {
        Placement {
            a: scale * kx,
            b: 0.0,
            c: 0.0,
            d: scale * ky,
            e: left * kx,
            f: top * ky,
            rotated,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A4: (f64, f64) = (210_000.0, 297_000.0);

    fn sheet() -> Sheet {
        Sheet {
            paper_w: A4.0,
            paper_h: A4.1,
            off_x: 5_000.0,
            off_y: 5_000.0,
            area_w: 200_000.0,
            area_h: 287_000.0,
            dpi_x: 254.0,
            dpi_y: 254.0,
        }
    }

    fn close(a: (f64, f64), b: (f64, f64)) {
        assert!((a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01, "{a:?} != {b:?}");
    }

    #[test]
    fn matching_paper_prints_at_exact_size() {
        let p = place(A4.0, A4.1, &sheet(), Scaling::Auto, None, false);
        // 254 dpi is 0.01 px per µm; the printable area starts 5 mm in.
        close(p.apply(0.0, 0.0), (-50.0, -50.0));
        close(p.apply(5_000.0, 5_000.0), (0.0, 0.0));
    }

    #[test]
    fn landscape_page_turns_to_follow_the_paper() {
        let p = place(A4.1, A4.0, &sheet(), Scaling::Auto, None, false);
        assert!(p.rotated);
        close(p.apply(0.0, 0.0), (2050.0, -50.0));
        close(p.apply(A4.1, 0.0), (2050.0, 2920.0));
        close(p.apply(0.0, A4.0), (-50.0, -50.0));
    }

    #[test]
    fn big_pages_shrink_and_small_pages_stay() {
        let big = place(420_000.0, 594_000.0, &sheet(), Scaling::Auto, None, false);
        let (x0, y0) = big.apply(0.0, 0.0);
        let (x1, y1) = big.apply(420_000.0, 594_000.0);
        assert!(x0 >= -0.01 && y0 >= -0.01 && x1 <= 2000.01 && y1 <= 2870.01);
        let small = place(50_000.0, 80_000.0, &sheet(), Scaling::Auto, None, false);
        assert!((small.a - 0.01).abs() < 1e-9);
        let fit = place(50_000.0, 80_000.0, &sheet(), Scaling::Fit, None, false);
        assert!(fit.a > 0.03);
        let photo = place(50_000.0, 80_000.0, &sheet(), Scaling::Auto, None, true);
        assert_eq!(photo.a, fit.a);
    }

    #[test]
    fn fill_covers_the_paper() {
        let p = place(100_000.0, 100_000.0, &sheet(), Scaling::Fill, None, false);
        let (x0, y0) = p.apply(0.0, 0.0);
        let (x1, y1) = p.apply(100_000.0, 100_000.0);
        assert!(x0 <= -50.0 && y0 <= -49.9 && x1 >= 2050.0 && y1 >= 2919.9);
    }

    #[test]
    fn explicit_orientation_wins() {
        let p = place(A4.0, A4.1, &sheet(), Scaling::Auto, Some(Orientation::Landscape), false);
        assert!(p.rotated);
    }
}
