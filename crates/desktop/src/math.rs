use std::ops::Range;

use iced::widget::{Column, Row, Space, container, mouse_area, text, text_input};
use iced::{Alignment, Border, Color, Element, Length, mouse};
use ti_basic::{Expr, ExprKind, expression_layout};

use crate::app::{EditorAction, Message};
use crate::editor::Field;
use crate::ui::CODE;

#[derive(Debug, Clone)]
pub enum Part {
    Text {
        range: Range<usize>,
        operand: bool,
        wrap: bool,
    },
    Fraction(Vec<Part>, Vec<Part>),
    Power(Vec<Part>, Vec<Part>),
    Root(Vec<Part>),
    Matrix(Vec<Vec<Vec<Part>>>),
}

fn is_root(name: &Expr, args: &[Expr]) -> bool {
    matches!(&name.kind, ExprKind::Name(name) if name.eq_ignore_ascii_case("sqrt"))
        && args.len() == 1
}

fn top_formats<'a>(expr: &'a Expr, out: &mut Vec<&'a Expr>) {
    match &expr.kind {
        ExprKind::Binary("/" | "^", _, _) | ExprKind::Matrix(_) => out.push(expr),
        ExprKind::Apply(name, args) if is_root(name, args) => out.push(expr),
        ExprKind::Group(value) | ExprKind::Unary(_, value) => top_formats(value, out),
        ExprKind::Binary(_, left, right) => {
            top_formats(left, out);
            top_formats(right, out);
        }
        ExprKind::Apply(name, args) | ExprKind::Index(name, args) => {
            top_formats(name, out);
            for arg in args {
                top_formats(arg, out);
            }
        }
        ExprKind::List(values) => {
            for value in values {
                top_formats(value, out);
            }
        }
        _ => {}
    }
}

fn split(range: Range<usize>, expressions: &[Expr], operand: bool, wrap: bool) -> Vec<Part> {
    let mut formats = Vec::new();
    for expression in expressions {
        top_formats(expression, &mut formats);
    }
    formats.sort_by_key(|expr| expr.span.start);
    let mut parts = Vec::new();
    let mut offset = range.start;
    for expr in formats {
        if expr.span.start < offset || expr.span.end > range.end {
            continue;
        }
        if offset < expr.span.start {
            parts.push(Part::Text {
                range: offset..expr.span.start,
                operand,
                wrap: false,
            });
        }
        parts.push(shape(expr));
        offset = expr.span.end;
    }
    if offset < range.end || parts.is_empty() {
        parts.push(Part::Text {
            range: offset..range.end,
            operand,
            wrap,
        });
    }
    parts
}

fn operand(expr: &Expr, hide_group: bool) -> Vec<Part> {
    if hide_group && let ExprKind::Group(value) = &expr.kind {
        return split(value.span.clone(), std::slice::from_ref(value), true, false);
    }
    split(
        expr.span.clone(),
        std::slice::from_ref(expr),
        true,
        !matches!(expr.kind, ExprKind::Group(_)),
    )
}

fn shape(expr: &Expr) -> Part {
    match &expr.kind {
        ExprKind::Binary("/", numerator, denominator) => {
            Part::Fraction(operand(numerator, true), operand(denominator, true))
        }
        ExprKind::Binary("^", base, power) => {
            Part::Power(operand(base, false), operand(power, true))
        }
        ExprKind::Apply(_, values) => Part::Root(operand(&values[0], false)),
        ExprKind::Matrix(rows) => Part::Matrix(
            rows.iter()
                .map(|row| row.iter().map(|cell| operand(cell, true)).collect())
                .collect(),
        ),
        _ => unreachable!("only formatted expressions are converted"),
    }
}

pub fn layout(line: &str) -> Vec<Part> {
    split(0..line.len(), &expression_layout(line), false, false)
}

pub fn diagnostic_field(line: &str, column: usize) -> usize {
    fn visit(part: &Part, fields: &mut Vec<Range<usize>>) {
        match part {
            Part::Text { range, .. } => fields.push(range.clone()),
            Part::Fraction(a, b) | Part::Power(a, b) => {
                for part in a.iter().chain(b) {
                    visit(part, fields);
                }
            }
            Part::Root(a) => {
                for part in a {
                    visit(part, fields);
                }
            }
            Part::Matrix(rows) => {
                for part in rows.iter().flatten().flatten() {
                    visit(part, fields);
                }
            }
        }
    }
    let mut fields = Vec::new();
    for part in &layout(line) {
        visit(part, &mut fields);
    }
    fields
        .iter()
        .enumerate()
        .min_by_key(|(_, field)| {
            if field.contains(&column) || field.is_empty() && field.start == column {
                (0, 0)
            } else {
                (
                    1,
                    field.start.abs_diff(column).min(field.end.abs_diff(column)),
                )
            }
        })
        .map_or(0, |(index, _)| index)
}

pub fn line(
    pieces: &[Part],
    source: &str,
    start: usize,
    number: usize,
    editable: bool,
    active: bool,
    highlight: bool,
) -> Element<'static, Message> {
    let full = matches!(pieces, [Part::Text { .. }]);
    let mut builder = Render {
        source,
        start,
        number,
        index: 0,
        editable,
        active,
        highlight,
        font_size: 15,
    };
    builder.row(pieces, full)
}

pub fn display_parts(parts: &[Part], source: &str, font_size: u32) -> Element<'static, Message> {
    let mut builder = Render {
        source,
        start: 0,
        number: 0,
        index: 0,
        editable: false,
        active: false,
        highlight: false,
        font_size,
    };
    builder.row(parts, false)
}

struct Render<'a> {
    source: &'a str,
    start: usize,
    number: usize,
    index: usize,
    editable: bool,
    active: bool,
    highlight: bool,
    font_size: u32,
}

impl Render<'_> {
    fn row(&mut self, parts: &[Part], full: bool) -> Element<'static, Message> {
        Row::with_children(parts.iter().map(|part| self.part(part, full)))
            .align_y(Alignment::Center)
            .spacing(2)
            .into()
    }

    fn width(&self, parts: &[Part]) -> f32 {
        parts
            .iter()
            .map(|part| match part {
                Part::Text { range, .. } => {
                    let chars = self
                        .source
                        .get(range.clone())
                        .map_or(0, |value| value.chars().count());
                    if self.editable {
                        (chars.max(2) as f32 * 8.9 + 12.0).clamp(34.0, 620.0)
                    } else {
                        chars as f32 * self.font_size as f32 * 0.62
                    }
                }
                Part::Fraction(a, b) => self.width(a).max(self.width(b)) + 6.0,
                Part::Power(a, b) => self.width(a) + self.width(b),
                Part::Root(body) => self.width(body) + 16.0,
                Part::Matrix(rows) => {
                    rows.iter()
                        .map(|row| row.iter().map(|cell| self.width(cell) + 6.0).sum::<f32>())
                        .fold(0.0, f32::max)
                        + 14.0
                }
            })
            .sum::<f32>()
            + (parts.len().saturating_sub(1) as f32) * 2.0
    }

    fn part(&mut self, part: &Part, full: bool) -> Element<'static, Message> {
        use Part::*;
        match part {
            Text {
                range,
                operand,
                wrap,
            } => {
                let value = self.source.get(range.clone()).unwrap_or("");
                if !self.editable {
                    return text(value.to_owned())
                        .font(CODE)
                        .size(self.font_size)
                        .into();
                }
                let index = self.index;
                self.index += 1;
                let field = Field {
                    line: self.number,
                    index,
                    range: self.start + range.start..self.start + range.end,
                    wrap: *wrap,
                    operand: *operand,
                };
                let width = if full {
                    Length::Fill
                } else {
                    Length::Fixed(
                        (value.chars().count().max(2) as f32 * 8.9 + 12.0).clamp(34.0, 620.0),
                    )
                };
                let input = if *operand && value == "□" {
                    ""
                } else {
                    value
                };
                let highlight = self.highlight;
                let operand = *operand;
                if !self.active {
                    return mouse_area(
                        container(
                            text(
                                if input.is_empty() && operand {
                                    "□"
                                } else {
                                    input
                                }
                                .to_owned(),
                            )
                            .font(CODE)
                            .size(self.font_size)
                            .wrapping(text::Wrapping::None),
                        )
                        .width(width)
                        .padding([3, 5])
                        .clip(true)
                        .style(move |theme| {
                            let style =
                                field_style(theme, text_input::Status::Active, operand, highlight);
                            container::Style {
                                background: Some(style.background),
                                border: style.border,
                                ..Default::default()
                            }
                        }),
                    )
                    .interaction(mouse::Interaction::Text)
                    .on_press(Message::Editor(EditorAction::FocusField(field)))
                    .into();
                }
                text_input(if operand { "□" } else { "" }, input)
                    .id(field.id())
                    .width(width)
                    .size(self.font_size)
                    .font(CODE)
                    .padding([3, 5])
                    .on_input(move |value| {
                        Message::Editor(EditorAction::Field(field.clone(), value))
                    })
                    .on_submit(Message::Editor(EditorAction::AddLine(self.number)))
                    .style(move |theme, status| field_style(theme, status, operand, highlight))
                    .into()
            }
            Fraction(top, bottom) => {
                let width = self.width(top).max(self.width(bottom)) + 6.0;
                let numerator = self.row(top, false);
                let denominator = self.row(bottom, false);
                Column::new()
                    .align_x(Alignment::Center)
                    .spacing(2)
                    .push(numerator)
                    .push(rule(width))
                    .push(denominator)
                    .width(width)
                    .into()
            }
            Power(base, exponent) => {
                let base = self.row(base, false);
                let size = self.font_size;
                self.font_size = size.saturating_sub(3);
                let exponent = self.row(exponent, false);
                self.font_size = size;
                let superscript = Column::new().push(exponent).push(Space::new().height(9));
                Row::new()
                    .push(base)
                    .push(superscript)
                    .align_y(Alignment::Center)
                    .into()
            }
            Root(body) => {
                let width = self.width(body);
                let value = self.row(body, false);
                Row::new()
                    .align_y(Alignment::Center)
                    .push(text("√").size(self.font_size + 5))
                    .push(Column::new().push(rule(width)).push(value))
                    .into()
            }
            Matrix(rows) => {
                let rows = Column::with_children(rows.iter().map(|cells| {
                    let line = Row::with_children(cells.iter().map(|cell| self.row(cell, false)))
                        .spacing(6);
                    line.into()
                }))
                .spacing(4);
                container(rows)
                    .padding([4, 7])
                    .style(|theme: &iced::Theme| container::Style {
                        border: Border {
                            width: 1.0,
                            color: theme.palette().primary.scale_alpha(0.7),
                            radius: 4.0.into(),
                        },
                        ..Default::default()
                    })
                    .into()
            }
        }
    }
}

fn rule(width: f32) -> Element<'static, Message> {
    container(Space::new().width(width).height(1))
        .height(1)
        .style(|theme: &iced::Theme| container::background(theme.palette().text.scale_alpha(0.7)))
        .into()
}

fn field_style(
    theme: &iced::Theme,
    status: text_input::Status,
    operand: bool,
    diagnostic: bool,
) -> text_input::Style {
    let mut style = text_input::default(theme, status);
    let pal = theme.palette();
    let accent = pal.primary;
    let active = matches!(
        status,
        text_input::Status::Hovered | text_input::Status::Focused { .. }
    );
    style.value = pal.text;
    style.placeholder = pal.text.scale_alpha(0.45);
    style.selection = accent.scale_alpha(0.3);
    style.background = if diagnostic {
        pal.danger.scale_alpha(0.14).into()
    } else if operand || active {
        accent.scale_alpha(0.09).into()
    } else {
        Color::TRANSPARENT.into()
    };
    style.border = Border {
        radius: 4.0.into(),
        width: if operand || active || diagnostic {
            1.0
        } else {
            0.0
        },
        color: if diagnostic {
            pal.danger
        } else {
            accent.scale_alpha(if active { 0.87 } else { 0.40 })
        },
    };
    style
}
