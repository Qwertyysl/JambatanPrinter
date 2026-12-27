//! The drawings on the two large boxes, made of a few shapes each.

use eframe::egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};
use jambatan_node::Role;

struct Pen<'a> {
    on: &'a Painter,
    zero: Pos2,
    /// Points per unit.
    scale: f32,
    line: Stroke,
    back: Color32,
    paper: Color32,
}

/// The size that the drawings are made for.
pub const SIZE: (f32, f32) = (200.0, 96.0);

pub fn draw(on: &Painter, area: Rect, r: Role, line: Color32, back: Color32, paper: Color32) {
    let scale = (area.width() / SIZE.0).min(area.height() / SIZE.1);
    let pen = Pen { on, zero: area.min, scale, line: Stroke::new(2.4 * scale, line), back, paper };
    match r {
        // The printer stands next to the computer and hangs on its cable.
        Role::Server => {
            pen.screen(0.0, 8.0, 84.0, 56.0);
            pen.lines(&[(42.0, 64.0), (42.0, 78.0)]);
            pen.lines(&[(24.0, 79.0), (60.0, 79.0)]);
            pen.lines(&[(84.0, 46.0), (98.0, 46.0), (98.0, 60.0), (112.0, 60.0)]);
            pen.printer(112.0, 24.0);
        }
        // A laptop that sends a page away.
        Role::Client => {
            pen.screen(12.0, 14.0, 78.0, 50.0);
            pen.area(&[(4.0, 70.0), (98.0, 70.0), (90.0, 80.0), (12.0, 80.0)]);
            pen.page(36.0, 24.0, 30.0, 30.0);
            for x in [106.0, 118.0, 130.0] {
                pen.lines(&[(x, 48.0), (x + 6.0, 48.0)]);
            }
            pen.lines(&[(140.0, 40.0), (148.0, 48.0), (140.0, 56.0)]);
            pen.page(158.0, 26.0, 32.0, 42.0);
        }
        Role::None => {}
    }
}

impl Pen<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.zero + vec2(x, y) * self.scale
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32, round: f32, fill: Color32) {
        let r = Rect::from_min_max(self.at(x, y), self.at(x + w, y + h));
        self.on.rect(r, CornerRadius::from(round * self.scale), fill, self.line, StrokeKind::Middle);
    }

    fn lines(&self, points: &[(f32, f32)]) {
        self.on.add(Shape::line(points.iter().map(|p| self.at(p.0, p.1)).collect(), self.line));
    }

    fn area(&self, points: &[(f32, f32)]) {
        self.on.add(Shape::convex_polygon(points.iter().map(|p| self.at(p.0, p.1)).collect(), self.back, self.line));
    }

    fn screen(&self, x: f32, y: f32, w: f32, h: f32) {
        self.rect(x, y, w, h, 5.0, self.back);
    }

    /// A sheet with a few lines of text.
    fn page(&self, x: f32, y: f32, w: f32, h: f32) {
        self.rect(x, y, w, h, 1.5, self.paper);
        let mut at = y + 9.0;
        while at < y + h - 5.0 {
            self.lines(&[(x + 7.0, at), (x + w - 7.0, at)]);
            at += 8.0;
        }
    }

    fn printer(&self, x: f32, y: f32) {
        self.rect(x + 18.0, y - 16.0, 44.0, 26.0, 1.5, self.paper);
        self.rect(x, y + 8.0, 80.0, 36.0, 6.0, self.back);
        self.page(x + 16.0, y + 30.0, 48.0, 26.0);
        self.on.circle_filled(self.at(x + 69.0, y + 19.0), 3.0 * self.scale, self.line.color);
    }
}

