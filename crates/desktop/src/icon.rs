use iced::advanced::widget::{Tree, Widget};
use iced::advanced::{Layout, Renderer as _, layout, mouse, renderer};
use iced::{Border, Color, Element, Length, Rectangle, Renderer, Size, Theme, color, window};

use crate::app::Message;

#[derive(Clone, Copy)]
pub enum Icon {
    Mark,
    Folder,
    Device,
    Document,
    Calculator,
    Variables,
    Search,
    Space,
    ChevronRight,
    ChevronDown,
    ArrowUp,
    Check,
    Close,
    Settings,
    Star,
}

pub fn draw(icon: Icon, size: f32, color: Color) -> Element<'static, Message> {
    Element::new(Symbol { icon, size, color })
}

pub fn window() -> Option<window::Icon> {
    let pixels = include_bytes!("../assets/ti-respire.rgba");
    window::icon::from_rgba(pixels.to_vec(), 64, 64).ok()
}

struct Symbol {
    icon: Icon,
    size: f32,
    color: Color,
}

impl Widget<Message, Theme, Renderer> for Symbol {
    fn size(&self) -> Size<Length> {
        Size::new(self.size.into(), self.size.into())
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, self.size, self.size)
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let scale = bounds.width.min(bounds.height) / 24.0;
        let mut quad = |[x, y, width, height]: [f32; 4], stroke: f32, radius: f32, color| {
            let frame = Rectangle {
                x: bounds.x + x * scale,
                y: bounds.y + y * scale,
                width: width * scale,
                height: height * scale,
            };
            let border = Border::default()
                .color(color)
                .width(stroke * scale)
                .rounded(radius * scale);
            let fill = if stroke > 0.0 {
                Color::TRANSPARENT
            } else {
                color
            };
            renderer.fill_quad(
                renderer::Quad {
                    bounds: frame,
                    border,
                    ..Default::default()
                },
                fill,
            );
        };
        if matches!(self.icon, Icon::Mark) {
            let cream = color!(0xfff8e6);
            let mint = color!(0x7ff5ad);
            quad([0.0, 0.0, 24.0, 24.0], 0.0, 5.0, color!(0x184f47));
            quad([5.6, 2.8, 12.8, 18.4], 1.0, 3.1, cream);
            quad([7.5, 5.3, 9.0, 5.8], 0.8, 1.2, cream);
            for (x, y) in [
                (9.55, 6.85),
                (10.15, 7.3),
                (10.75, 7.75),
                (10.15, 8.2),
                (9.55, 8.65),
            ] {
                quad([x, y, 0.94, 0.94], 0.0, 0.45, mint);
            }
            quad([12.1, 8.8, 2.4, 0.7], 0.0, 0.35, mint);
            for (x, y, color) in [
                (10.8, 12.2, cream),
                (8.2, 14.8, cream),
                (13.4, 14.8, cream),
                (10.8, 17.4, mint),
            ] {
                quad([x, y, 2.4, 2.2], 0.0, 0.6, color);
            }
            return;
        }
        let mut quad = |bounds, stroke, radius| quad(bounds, stroke, radius, self.color);
        let mut stroke_line = |x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32| {
            let steps = ((x1 - x0).hypot(y1 - y0) * 1.6).ceil().max(2.0) as usize;
            let half = thickness * 0.5;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let x = x0 + (x1 - x0) * t - half;
                let y = y0 + (y1 - y0) * t - half;
                quad([x, y, thickness, thickness], 0.0, half);
            }
        };
        match self.icon {
            Icon::Mark => unreachable!(),
            Icon::Folder => {
                quad([3.0, 6.0, 9.0, 4.0], 0.0, 1.2);
                quad([3.0, 8.0, 18.0, 11.0], 1.7, 1.7);
                quad([3.5, 11.5, 17.0, 1.5], 0.0, 0.6);
            }
            Icon::Device => {
                quad([8.0, 3.5, 8.0, 4.0], 1.6, 1.3);
                quad([6.0, 6.5, 12.0, 10.0], 1.65, 3.0);
                quad([11.15, 16.0, 1.7, 4.8], 0.0, 0.6);
            }
            Icon::Document | Icon::Calculator => {
                quad([5.0, 3.0, 14.0, 18.0], 1.65, 2.0);
                if matches!(self.icon, Icon::Calculator) {
                    quad([8.0, 6.4, 8.0, 2.25], 0.0, 0.65);
                    for (x, y) in [(8.0, 11.4), (13.5, 11.4), (8.0, 15.5), (13.5, 15.5)] {
                        quad([x, y, 2.6, 2.1], 0.0, 0.4);
                    }
                } else {
                    quad([8.3, 8.1, 7.4, 1.55], 0.0, 0.5);
                    quad([8.3, 12.0, 7.4, 1.55], 0.0, 0.5);
                    quad([8.3, 15.9, 4.7, 1.55], 0.0, 0.5);
                }
            }
            Icon::Variables => {
                quad([4.0, 4.0, 16.0, 16.0], 1.65, 2.5);
                quad([7.5, 8.0, 2.2, 2.2], 0.0, 0.6);
                quad([11.2, 8.35, 5.5, 1.5], 0.0, 0.5);
                quad([7.5, 13.8, 2.2, 2.2], 0.0, 0.6);
                quad([11.2, 14.15, 5.5, 1.5], 0.0, 0.5);
            }
            Icon::Search => {
                quad([3.3, 3.4, 13.3, 13.3], 1.75, 6.6);
                for n in 0..5 {
                    let step = 14.5 + n as f32 * 0.95;
                    quad([step, step, 2.1, 2.1], 0.0, 0.7);
                }
            }
            Icon::Space => {
                quad([3.0, 8.5, 2.0, 7.0], 0.0, 0.8);
                quad([19.0, 8.5, 2.0, 7.0], 0.0, 0.8);
                quad([3.1, 13.6, 17.8, 2.0], 0.0, 0.8);
            }
            Icon::ChevronRight => {
                stroke_line(9.0, 6.5, 15.0, 12.0, 2.2);
                stroke_line(15.0, 12.0, 9.0, 17.5, 2.2);
            }
            Icon::ChevronDown => {
                stroke_line(6.5, 9.0, 12.0, 15.0, 2.2);
                stroke_line(12.0, 15.0, 17.5, 9.0, 2.2);
            }
            Icon::ArrowUp => {
                stroke_line(12.0, 5.5, 12.0, 18.5, 2.0);
                stroke_line(12.0, 5.5, 7.0, 10.5, 2.0);
                stroke_line(12.0, 5.5, 17.0, 10.5, 2.0);
            }
            Icon::Check => {
                stroke_line(5.5, 12.5, 10.0, 17.0, 2.2);
                stroke_line(10.0, 17.0, 18.5, 7.5, 2.2);
            }
            Icon::Close => {
                stroke_line(7.0, 7.0, 17.0, 17.0, 2.1);
                stroke_line(17.0, 7.0, 7.0, 17.0, 2.1);
            }
            Icon::Settings => {
                for i in 0..8 {
                    let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
                    let (dy, dx) = angle.sin_cos();
                    stroke_line(
                        12.0 + 7.3 * dx,
                        12.0 + 7.3 * dy,
                        12.0 + 9.5 * dx,
                        12.0 + 9.5 * dy,
                        3.0,
                    );
                }
                quad([4.2, 4.2, 15.6, 15.6], 1.8, 7.8);
                quad([9.0, 9.0, 6.0, 6.0], 1.6, 3.0);
            }
            Icon::Star => {
                let cx = 12.0_f32;
                let cy = 12.0_f32;
                let r = 8.2_f32;
                for k in 0..5 {
                    let angle = -std::f32::consts::FRAC_PI_2
                        + (k as f32) * (2.0 * std::f32::consts::PI / 5.0);
                    let px = cx + r * angle.cos();
                    let py = cy + r * angle.sin();
                    stroke_line(cx, cy, px, py, 2.4);
                }
                quad([9.4, 9.4, 5.2, 5.2], 0.0, 2.6);
            }
        }
    }
}
