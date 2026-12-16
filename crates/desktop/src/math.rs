use std::ops::Range;

use iced::advanced::widget::{Operation, Tree, Widget};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, layout, renderer};
use iced::widget::{Column, Row, Space, container, mouse_area, scrollable, text, text_input};
use iced::{
    Alignment, Border, Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme,
    mouse,
};
use ti_basic::{Expr, ExprKind, expression_layout};
use ti_library::NumberDisplay;

use crate::app::{EditorAction, Message};
use crate::calculator::Action as Calc;
use crate::editor::Field;
use crate::ui::CODE;

pub mod latex;

#[derive(Debug, Clone)]
pub enum Part {
    Text {
        range: Range<usize>,
        operand: bool,
        wrap: bool,
    },
    Fraction {
        range: Range<usize>,
        numerator: Operand,
        denominator: Operand,
    },
    Power(Vec<Part>, Vec<Part>),
    Root(Vec<Part>, Vec<Part>),
    Matrix(Vec<Vec<Vec<Part>>>),
}

#[derive(Debug, Clone)]
pub struct Operand {
    range: Range<usize>,
    parts: Vec<Part>,
}

pub const HOLE: &str = "□";

pub fn is_hole(value: &str) -> bool {
    matches!(value, "" | "?" | HOLE)
}

fn ungroup(expr: &Expr) -> &Expr {
    match &expr.kind {
        ExprKind::Group(value) => value,
        _ => expr,
    }
}

fn is_root(name: &Expr, args: &[Expr]) -> bool {
    matches!(&name.kind, ExprKind::Name(name)
        if (name.eq_ignore_ascii_case("sqrt") && args.len() == 1)
            || (name.eq_ignore_ascii_case("root") && (1..=2).contains(&args.len())))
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
        ExprKind::Binary("/", numerator, denominator) => Part::Fraction {
            range: expr.span.clone(),
            numerator: Operand {
                range: ungroup(numerator).span.clone(),
                parts: operand(numerator, true),
            },
            denominator: Operand {
                range: ungroup(denominator).span.clone(),
                parts: operand(denominator, true),
            },
        },
        ExprKind::Binary("^", base, power) => {
            Part::Power(operand(base, false), operand(power, true))
        }
        ExprKind::Apply(_, values) => {
            let degree = values
                .get(1)
                .map_or_else(Vec::new, |value| operand(value, true));
            Part::Root(operand(&values[0], true), degree)
        }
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

fn visit_parts(parts: &[Part], visit: &mut impl FnMut(&Part)) {
    for part in parts {
        visit(part);
        match part {
            Part::Text { .. } => {}
            Part::Fraction {
                numerator,
                denominator,
                ..
            } => {
                visit_parts(&numerator.parts, visit);
                visit_parts(&denominator.parts, visit);
            }
            Part::Power(a, b) | Part::Root(a, b) => {
                visit_parts(a, visit);
                visit_parts(b, visit);
            }
            Part::Matrix(rows) => {
                for cell in rows.iter().flatten() {
                    visit_parts(cell, visit);
                }
            }
        }
    }
}

fn within(container: &Range<usize>, value: &Range<usize>) -> bool {
    container.start <= value.start && value.end <= container.end
}

pub fn is_fraction(parts: &[Part], selection: &Range<usize>) -> bool {
    let mut found = false;
    visit_parts(parts, &mut |part| {
        found |= matches!(part, Part::Fraction { range, .. } if range == selection);
    });
    found
}

pub fn protected_fraction(
    parts: &[Part],
    deleted: Range<usize>,
    explicit_selection: bool,
) -> Option<Range<usize>> {
    let mut target: Option<Range<usize>> = None;
    visit_parts(parts, &mut |part| {
        if let Part::Fraction {
            range,
            numerator,
            denominator,
        } = part
            && deleted.start < range.end
            && range.start < deleted.end
            && !(explicit_selection && within(&deleted, range))
            && !within(&numerator.range, &deleted)
            && !within(&denominator.range, &deleted)
            && target
                .as_ref()
                .is_none_or(|current| range.len() < current.len())
        {
            target = Some(range.clone());
        }
    });
    target
}

pub fn fraction_operand(parts: &[Part], at: usize, up: bool) -> Option<Range<usize>> {
    let mut target: Option<(usize, Range<usize>)> = None;
    visit_parts(parts, &mut |part| {
        if let Part::Fraction {
            range,
            numerator,
            denominator,
        } = part
        {
            let (from, to) = if up {
                (denominator, numerator)
            } else {
                (numerator, denominator)
            };
            if from.range.start <= at
                && at <= from.range.end
                && target.as_ref().is_none_or(|(size, _)| range.len() < *size)
            {
                target = Some((range.len(), to.range.clone()));
            }
        }
    });
    target.map(|(_, range)| range)
}

pub fn operand_at(parts: &[Part], selection: &Range<usize>) -> Option<Range<usize>> {
    let mut target: Option<Range<usize>> = None;
    visit_parts(parts, &mut |part| {
        if let Part::Fraction {
            numerator,
            denominator,
            ..
        } = part
        {
            for operand in [numerator, denominator] {
                if within(&operand.range, selection)
                    && target
                        .as_ref()
                        .is_none_or(|current| operand.range.len() < current.len())
                {
                    target = Some(operand.range.clone());
                }
            }
        }
    });
    target
}

pub fn field_at(line: &str, line_index: usize, start: usize, column: usize) -> Option<Field> {
    let mut fields = Vec::new();
    visit_parts(&layout(line), &mut |part| {
        if let Part::Text {
            range,
            wrap,
            operand,
        } = part
        {
            fields.push(Field {
                line: line_index,
                index: fields.len(),
                range: start + range.start..start + range.end,
                wrap: *wrap,
                operand: *operand,
            });
        }
    });
    let column = start + column;
    fields.into_iter().min_by_key(|field| {
        let field = &field.range;
        if field.contains(&column) || field.is_empty() && field.start == column {
            (0, 0)
        } else {
            (
                1,
                field.start.abs_diff(column).min(field.end.abs_diff(column)),
            )
        }
    })
}

pub fn diagnostic_field(line: &str, column: usize) -> usize {
    field_at(line, 0, 0, column).map_or(0, |field| field.index)
}

pub fn line(
    pieces: &[Part],
    source: &str,
    start: usize,
    number: usize,
    editable: bool,
    active: bool,
    highlight: bool,
    selection: Option<Range<usize>>,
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
        font_size: 15.0,
        ink: None,
        input: false,
        selection,
        numbers: None,
    };
    let formula = builder.row(pieces, full);
    if full {
        formula
    } else {
        scroll_formula(formula)
    }
}

pub fn scroll_formula(formula: Element<'static, Message>) -> Element<'static, Message> {
    scrollable(formula)
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new()
                .width(4)
                .scroller_width(4)
                .spacing(2),
        ))
        .width(Length::Fill)
        .into()
}

pub fn result_display(
    parts: &[Part],
    source: &str,
    font_size: u32,
    ink: Option<Color>,
    numbers: NumberDisplay,
) -> Element<'static, Message> {
    display(parts, source, font_size, ink, false, None, Some(numbers))
}

pub fn calculator_display(
    parts: &[Part],
    source: &str,
    font_size: u32,
    ink: Color,
    input: bool,
    selection: Option<Range<usize>>,
) -> Element<'static, Message> {
    display(parts, source, font_size, Some(ink), input, selection, None)
}

fn display(
    parts: &[Part],
    source: &str,
    font_size: u32,
    ink: Option<Color>,
    input: bool,
    selection: Option<Range<usize>>,
    numbers: Option<NumberDisplay>,
) -> Element<'static, Message> {
    let mut builder = Render {
        source,
        start: 0,
        number: 0,
        index: 0,
        editable: false,
        active: false,
        highlight: false,
        font_size: font_size as f32,
        ink,
        input,
        selection,
        numbers,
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
    font_size: f32,
    ink: Option<Color>,
    input: bool,
    selection: Option<Range<usize>>,
    numbers: Option<NumberDisplay>,
}

impl Render<'_> {
    fn row(&mut self, parts: &[Part], full: bool) -> Element<'static, Message> {
        let children: Vec<_> = parts.iter().map(|part| self.part(part, full)).collect();
        if parts.len() > 1
            && parts
                .iter()
                .any(|part| matches!(part, Part::Fraction { .. }))
        {
            Element::new(FormulaView {
                children,
                placement: Placement::Row(
                    parts
                        .iter()
                        .map(|part| matches!(part, Part::Fraction { .. }))
                        .collect(),
                ),
                select: None,
                selected: false,
                ink: self.ink,
            })
        } else {
            Row::with_children(children)
                .align_y(Alignment::Center)
                .spacing(2)
                .into()
        }
    }

    fn smaller(&mut self, parts: &[Part]) -> Element<'static, Message> {
        let size = self.font_size;
        self.font_size = (size * 0.83).max(11.0);
        let row = self.row(parts, false);
        self.font_size = size;
        row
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
                    let value = if *operand && is_hole(value) {
                        HOLE
                    } else {
                        value
                    };
                    let value = self.numbers.map_or_else(
                        || value.to_owned(),
                        |display| crate::numbers::expression(value, display),
                    );
                    let label = text(value)
                        .font(CODE)
                        .size(self.font_size)
                        .wrapping(text::Wrapping::None);
                    return if self.input && *operand {
                        mouse_area(container(label).padding([0, 2]))
                            .interaction(mouse::Interaction::Text)
                            .on_press(Message::Calculator(Calc::FocusOperand(range.clone())))
                            .into()
                    } else {
                        label.into()
                    };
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
                        (value.chars().count().max(2) as f32 * self.font_size * 0.65 + 12.0)
                            .clamp(28.0, 620.0),
                    )
                };
                let input = if *operand && is_hole(value) {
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
                                    HOLE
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
                let focus = Message::Editor(EditorAction::FocusField(field.clone()));
                let input = text_input(if operand { HOLE } else { "" }, input)
                    .id(field.id())
                    .width(width)
                    .size(self.font_size)
                    .font(CODE)
                    .padding([3, 5])
                    .on_input(move |value| {
                        Message::Editor(EditorAction::Field(field.clone(), value))
                    })
                    .on_submit(Message::Editor(EditorAction::AddLine(self.number)))
                    .style(move |theme, status| field_style(theme, status, operand, highlight));
                mouse_area(input).on_release(focus).into()
            }
            Fraction {
                range,
                numerator,
                denominator,
            } => {
                let select = if self.input {
                    Some(Message::Calculator(Calc::SelectFraction(range.clone())))
                } else if self.editable {
                    Some(Message::Editor(EditorAction::SelectFraction(
                        self.number,
                        range.clone(),
                    )))
                } else {
                    None
                };
                Element::new(FormulaView {
                    children: vec![
                        self.smaller(&numerator.parts),
                        self.smaller(&denominator.parts),
                    ],
                    placement: Placement::Fraction {
                        gap: (self.font_size * 0.38).max(6.0),
                        inset: 3.0,
                    },
                    select,
                    selected: self.selection.as_ref() == Some(range),
                    ink: self.ink,
                })
            }
            Power(base, exponent) => {
                let base = self.row(base, false);
                let exponent = self.smaller(exponent);
                let superscript = Column::new().push(exponent).push(Space::new().height(9));
                Row::new()
                    .push(base)
                    .push(superscript)
                    .align_y(Alignment::Center)
                    .into()
            }
            Root(body, degree) => {
                let value = self.row(body, false);
                let mut radical = Row::new();
                if !degree.is_empty() {
                    radical = radical.push(
                        Column::new()
                            .push(self.smaller(degree))
                            .push(Space::new().height(self.font_size * 0.6)),
                    );
                }
                radical
                    .align_y(Alignment::Center)
                    .push(text("√").size(self.font_size + 5.0))
                    .push(Element::new(FormulaView {
                        children: vec![Space::new().into(), value],
                        placement: Placement::Fraction {
                            gap: 2.0,
                            inset: 1.0,
                        },
                        select: None,
                        selected: false,
                        ink: self.ink,
                    }))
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

enum Placement {
    Row(Vec<bool>),
    Fraction { gap: f32, inset: f32 },
}

struct FormulaView {
    children: Vec<Element<'static, Message>>,
    placement: Placement,
    select: Option<Message>,
    selected: bool,
    ink: Option<Color>,
}

impl FormulaView {
    fn bar_area(&self, layout: Layout<'_>) -> Option<Rectangle> {
        let Placement::Fraction { gap, .. } = self.placement else {
            return None;
        };
        let bounds = layout.bounds();
        let numerator = layout.children().next().unwrap().bounds();
        Some(Rectangle {
            x: bounds.x,
            y: numerator.y + numerator.height,
            width: bounds.width,
            height: gap,
        })
    }
}

impl Widget<Message, Theme, Renderer> for FormulaView {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn children(&self) -> Vec<Tree> {
        self.children.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.children);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let inset = match self.placement {
            Placement::Fraction { inset, .. } => inset,
            Placement::Row(_) => 0.0,
        };
        let child_limits = layout::Limits::new(
            Size::ZERO,
            Size::new(
                (limits.max().width - 2.0 * inset).max(0.0),
                limits.max().height,
            ),
        );
        let mut nodes: Vec<_> = self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .map(|(child, tree)| child.as_widget_mut().layout(tree, renderer, &child_limits))
            .collect();
        let size = match &self.placement {
            Placement::Fraction { gap, .. } => {
                let width = nodes[0].size().width.max(nodes[1].size().width) + 2.0 * inset;
                let bottom_y = nodes[0].size().height + gap;
                for (node, y) in nodes.iter_mut().zip([0.0, bottom_y]) {
                    node.move_to_mut(Point::new((width - node.size().width) / 2.0, y));
                }
                Size::new(width, bottom_y + nodes[1].size().height)
            }
            Placement::Row(fractions) => {
                let axes: Vec<_> = nodes
                    .iter()
                    .zip(fractions)
                    .map(|(node, fraction)| {
                        if *fraction {
                            let operands = node.children();
                            (operands[0].size().height + operands[1].bounds().y) / 2.0
                        } else {
                            node.size().height / 2.0
                        }
                    })
                    .collect();
                let above = axes.iter().copied().fold(0.0, f32::max);
                let mut x = 0.0;
                let mut below: f32 = 0.0;
                for (node, axis) in nodes.iter_mut().zip(axes) {
                    node.move_to_mut(Point::new(x, above - axis));
                    below = below.max(node.size().height - axis);
                    x += node.size().width + 2.0;
                }
                Size::new(x - 2.0, above + below)
            }
        };
        layout::Node::with_children(size, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            for ((operand, tree), layout) in self
                .children
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                operand
                    .as_widget_mut()
                    .operate(tree, layout, renderer, operation);
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        for ((operand, tree), layout) in self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            operand.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
        if let Some(select) = &self.select
            && matches!(
                event,
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            )
            && cursor.is_over(*viewport)
            && self.bar_area(layout).is_some_and(|bar| cursor.is_over(bar))
            && !shell.is_event_captured()
        {
            shell.publish(select.clone());
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if self.select.is_some()
            && self.bar_area(layout).is_some_and(|bar| cursor.is_over(bar))
            && cursor.is_over(*viewport)
        {
            return mouse::Interaction::Pointer;
        }
        self.children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((operand, tree), layout)| {
                operand
                    .as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let accent = self.ink.map_or_else(
            || theme.palette().primary,
            |_| Color::from_rgb8(26, 101, 80),
        );
        if self.selected {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: layout.bounds(),
                    border: Border::default().color(accent).width(1).rounded(4),
                    ..Default::default()
                },
                accent.scale_alpha(0.15),
            );
        }
        if let Some(bar) = self.bar_area(layout) {
            let thickness = if self.selected { 2.0 } else { 1.0 };
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        y: bar.y + (bar.height - thickness) / 2.0,
                        height: thickness,
                        ..bar
                    },
                    ..Default::default()
                },
                if self.selected {
                    accent
                } else {
                    self.ink.unwrap_or(style.text_color).scale_alpha(0.8)
                },
            );
        }
        for ((operand, tree), layout) in self
            .children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
        {
            operand
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
    }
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
