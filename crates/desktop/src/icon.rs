use iced::advanced::widget::{Tree, Widget};
use iced::advanced::{Layout, Renderer as _, layout, mouse, renderer};
use iced::{Border, Color, Element, Length, Rectangle, Renderer, Size, Theme};

use crate::app::Message;

#[derive(Clone, Copy)]
pub enum Icon {
    Mark,
    Folder,
    Device,
    Document,
    Calculator,
    Search,
    Space,
}

pub fn draw(icon: Icon, size: f32, color: Color) -> Element<'static, Message> {
    Element::new(Symbol { icon, size, color })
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
        let mut quad = |[x, y, width, height]: [f32; 4], stroke: f32, radius: f32| {
            let frame = Rectangle {
                x: bounds.x + x * scale,
                y: bounds.y + y * scale,
                width: width * scale,
                height: height * scale,
            };
            let border = Border::default()
                .color(self.color)
                .width(stroke * scale)
                .rounded(radius * scale);
            let fill = if stroke > 0.0 {
                Color::TRANSPARENT
            } else {
                self.color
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
        match self.icon {
            Icon::Mark => {
                quad([6.0, 5.0, 6.5, 2.1], 0.0, 1.0);
                quad([4.0, 11.0, 16.0, 2.1], 0.0, 1.0);
                quad([12.0, 17.0, 6.5, 2.1], 0.0, 1.0);
            }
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
        }
    }
}
