use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};

use iced::advanced::text::{Paragraph as _, Renderer as _, Text as AdvText};
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, layout, mouse, overlay, renderer};
use iced::widget::{
    Column, Space, button, column, container, keyed_column, row, scrollable, text, text_editor,
    tooltip,
};
use iced::{
    Alignment, Border, Color, Element, Event, Length, Pixels, Point, Rectangle, Renderer, Size,
    Theme, Vector, alignment,
};
use ti_basic::{Access, Kind};
use ti_library::DraftOrigin;

use crate::app::{App, CODE_ID, CODE_SCROLL_ID, EditorAction as Edit, Message};
use crate::editor::{CompileState, Editor, LINES_PER_PAGE, Mode, Template};
use crate::files::FileAction as File;
use crate::highlight::{TiBasicHighlightSettings, TiBasicHighlighter};
use crate::i18n::Language;
use crate::icon::{self, Icon};
use crate::math;
use crate::ui::{
    CODE, Palette, SANS, SEMIBOLD, Tone, action, action_if, button_style, clipped_text, content,
    divider, heading, input, panel, quiet_action,
};

const CODE_FONT_SIZE: f32 = 15.0;
const CODE_LINE_HEIGHT: f32 = 22.0;
const CODE_PAD_TOP: f32 = 11.0;
const CODE_PAD_BOTTOM: f32 = 11.0;
const CODE_PAD_LEFT: f32 = 10.0;
const CODE_PAD_RIGHT: f32 = 12.0;

#[cfg(test)]
mod problem_tree_tests {
    use super::*;
    use iced::advanced::renderer::Headless;

    #[test]
    fn narrow_routine_rows_draw_text_for_both_themes() {
        for dark in [false, true] {
            let p = crate::ui::palette(dark);
            let theme = Theme::custom(
                "Test".to_owned(),
                iced::theme::Palette {
                    background: p.field,
                    text: p.text,
                    primary: p.green,
                    success: p.green,
                    warning: p.warning,
                    danger: p.danger,
                },
            );
            for width in [102, 117, 153, 167, 229] {
                let frame = Size::new(width, 32);
                let viewport = Rectangle::with_size(Size::new(width as f32, 32.0));
                let draw = |name| {
                    let mut renderer = crate::ui::tests::renderer();
                    let mut item = tree_child_item(
                        name,
                        Message::Editor(Edit::Select(0, 0)),
                        true,
                        "LibPriv",
                        CompileState::Uncompiled,
                        Language::German,
                        p,
                    );
                    let mut tree = Tree::new(&item);
                    let node = item.as_widget_mut().layout(
                        &mut tree,
                        &renderer,
                        &layout::Limits::new(Size::ZERO, viewport.size()),
                    );
                    item.as_widget().draw(
                        &tree,
                        &mut renderer,
                        &theme,
                        &renderer::Style { text_color: p.text },
                        Layout::new(&node),
                        mouse::Cursor::Unavailable,
                        &viewport,
                    );
                    renderer.screenshot(frame, 1.0, p.field)
                };
                let labeled = draw("ƒ  äußerstlangefun".to_owned());
                let empty = draw(String::new());
                let different = labeled
                    .chunks_exact(4)
                    .zip(empty.chunks_exact(4))
                    .enumerate()
                    .any(|(position, (left, right))| {
                        let x = position % width as usize;
                        (26..width as usize - 47).contains(&x) && left != right
                    });
                assert!(
                    different,
                    "routine name disappeared at width {width}, dark mode {dark}"
                );
            }
        }
    }
}

pub fn document(app: &App, p: Palette) -> Element<'_, Message> {
    let lang = app.language;
    let s = lang.strings();
    let Some(editor) = app.editor() else {
        return content(column![
            heading(s.program_editor, "", p),
            action(s.new_document, Message::New, true, p)
        ]);
    };
    let title = format!(
        "{}.tns{}",
        editor.name,
        if editor.dirty { " *" } else { "" }
    );
    let is_device = matches!(editor.origin, DraftOrigin::Device { .. });
    let save_label = if is_device {
        s.compile_and_upload
    } else {
        s.compile_and_save
    };
    let save_all_label = if is_device {
        s.compile_and_upload_all
    } else {
        s.compile_and_save_all
    };
    let has_definitions = editor
        .document
        .problems
        .iter()
        .any(|prob| !prob.definitions.is_empty());
    let can_save = !app.file_busy
        && editor.document.read_only().is_none()
        && (!is_device || !app.usb_busy);
    let ai_banner = app
        .ai_activity
        .as_ref()
        .filter(|activity| activity.editor_id == editor.id)
        .map(|activity| {
            container(
                row![
                    icon::draw(Icon::Check, 14.0, p.green),
                    clipped_text(
                        activity.summary.clone(),
                        SEMIBOLD,
                        13.0,
                        Some(p.green),
                        p,
                    ),
                    action_if(
                        s.undo,
                        (activity.can_undo
                            && editor.document.read_only().is_none()
                            && !app.file_busy)
                            .then_some(Message::UndoAiActivity),
                        false,
                        p,
                    ),
                    action_if(
                        s.save,
                        (editor.dirty && can_save).then_some(Message::Files(File::SaveAll)),
                        true,
                        p,
                    ),
                    quiet_action(s.ok, Message::DismissAiActivity, p),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([8, 12])
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(p.tint.into()),
                border: Border::default()
                    .width(1)
                    .rounded(6)
                    .color(p.tint_border),
                ..Default::default()
            })
        });
    let file_tools = row![
        toolbar_action_if(
            s.save_copy,
            (!app.file_busy).then_some(Message::Files(File::Save(true))),
            false,
            p,
        ),
        toolbar_action_if(
            s.send_to_device,
            (!app.file_busy
                && !app.usb_busy
                && app.device().is_some()
                && editor.document.read_only().is_none())
            .then_some(Message::Files(File::Transfer)),
            false,
            p,
        ),
        toolbar_action_if(
            save_label,
            can_save.then_some(Message::Files(File::Save(false))),
            false,
            p,
        ),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let compile_tools = row![
        toolbar_action_if(
            s.check_syntax,
            editor
                .routine()
                .is_some()
                .then_some(Message::Editor(Edit::Check)),
            false,
            p,
        ),
        toolbar_action_if(
            s.compile_all,
            has_definitions.then_some(Message::Editor(Edit::CompileAll)),
            false,
            p,
        ),
        toolbar_action_if(
            save_all_label,
            (can_save && has_definitions).then_some(Message::Files(File::SaveAll)),
            true,
            p,
        ),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let split = Element::new(SplitPane {
        left: container(tree(editor, lang, p)).clip(true).into(),
        right: container(code(app, editor, p)).clip(true).into(),
        left_width: app.problems_width,
        min_left: 160.0,
        min_right: 280.0,
        divider_color: p.border,
        hover_color: p.focus,
    });
    let dimensions = panel(split, p.panel, p.border, 8)
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true);
    let header = column![
        row![
            clipped_text(title, SEMIBOLD, 28.0, Some(p.text), p),
            file_tools,
        ]
        .spacing(12)
        .align_y(Alignment::Center),
        row![
            clipped_text(editor.origin_label(lang), SANS, 13.0, Some(p.muted), p),
            compile_tools,
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    ]
    .spacing(6);
    content(
        column![header]
            .extend(ai_banner.map(Element::from))
            .push(dimensions),
    )
}

fn toolbar_action_if(
    label: impl Into<String>,
    message: Option<Message>,
    primary: bool,
    p: Palette,
) -> Element<'static, Message> {
    let tone = if primary {
        Tone::Primary
    } else {
        Tone::Secondary
    };
    button(
        text(label.into())
            .font(SEMIBOLD)
            .size(13)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .padding([7, 10])
    .on_press_maybe(message)
    .style(move |_, status| button_style(tone, status, p))
    .into()
}

struct SplitPane<'a> {
    left: Element<'a, Message>,
    right: Element<'a, Message>,
    left_width: f32,
    min_left: f32,
    min_right: f32,
    divider_color: Color,
    hover_color: Color,
}

#[derive(Default)]
struct SplitState {
    dragging: bool,
    grab_offset: f32,
}

impl SplitPane<'_> {
    fn clamped_left(&self, total_width: f32) -> f32 {
        let max_left = (total_width - self.min_right - 1.0).max(self.min_left);
        self.left_width.clamp(self.min_left, max_left)
    }
}

impl Widget<Message, Theme, Renderer> for SplitPane<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<SplitState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(SplitState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.left), Tree::new(&self.right)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.left, &self.right]);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let total = limits.max();
        let left_w = self.clamped_left(total.width);
        let right_w = (total.width - left_w - 1.0).max(0.0);

        let left_limits = layout::Limits::new(
            Size::new(left_w, limits.min().height),
            Size::new(left_w, total.height),
        );
        let right_limits = layout::Limits::new(
            Size::new(right_w, limits.min().height),
            Size::new(right_w, total.height),
        );

        let (left_tree, right_tree) = tree.children.split_at_mut(1);
        let left_node = self
            .left
            .as_widget_mut()
            .layout(&mut left_tree[0], renderer, &left_limits);
        let right_node = self
            .right
            .as_widget_mut()
            .layout(&mut right_tree[0], renderer, &right_limits)
            .move_to(Point::new(left_w + 1.0, 0.0));

        layout::Node::with_children(total, vec![left_node, right_node])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let mut children = layout.children();
        if let (Some(left_layout), Some(right_layout)) = (children.next(), children.next()) {
            let (left_tree, right_tree) = tree.children.split_at_mut(1);
            self.left
                .as_widget_mut()
                .operate(&mut left_tree[0], left_layout, renderer, operation);
            self.right
                .as_widget_mut()
                .operate(&mut right_tree[0], right_layout, renderer, operation);
        }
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
        let bounds = layout.bounds();
        let left_w = self.clamped_left(bounds.width);
        let split_x = bounds.x + left_w;
        let grab_rect = Rectangle {
            x: split_x - 4.0,
            y: bounds.y,
            width: 9.0,
            height: bounds.height,
        };
        let state = tree.state.downcast_mut::<SplitState>();

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(pos) = cursor.position_over(grab_rect) {
                    state.dragging = true;
                    state.grab_offset = pos.x - split_x;
                    shell.capture_event();
                    return;
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                state.dragging = false;
                shell.capture_event();
                return;
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.dragging => {
                let max_left = (bounds.width - self.min_right - 1.0).max(self.min_left);
                let next_width =
                    (position.x - state.grab_offset - bounds.x).clamp(self.min_left, max_left);
                shell.publish(Message::ResizeProblems(next_width));
                shell.capture_event();
                return;
            }
            _ => {}
        }

        let mut children = layout.children();
        if let (Some(left_layout), Some(right_layout)) = (children.next(), children.next()) {
            let (left_tree, right_tree) = tree.children.split_at_mut(1);
            self.left.as_widget_mut().update(
                &mut left_tree[0],
                event,
                left_layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
            self.right.as_widget_mut().update(
                &mut right_tree[0],
                event,
                right_layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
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
        let bounds = layout.bounds();
        let left_w = self.clamped_left(bounds.width);
        let split_x = bounds.x + left_w;
        let grab_rect = Rectangle {
            x: split_x - 4.0,
            y: bounds.y,
            width: 9.0,
            height: bounds.height,
        };
        let state = tree.state.downcast_ref::<SplitState>();
        if state.dragging || cursor.is_over(grab_rect) {
            return mouse::Interaction::ResizingHorizontally;
        }
        let mut children = layout.children();
        if let (Some(left_layout), Some(right_layout)) = (children.next(), children.next()) {
            if cursor.is_over(left_layout.bounds()) {
                return self.left.as_widget().mouse_interaction(
                    &tree.children[0],
                    left_layout,
                    cursor,
                    viewport,
                    renderer,
                );
            }
            if cursor.is_over(right_layout.bounds()) {
                return self.right.as_widget().mouse_interaction(
                    &tree.children[1],
                    right_layout,
                    cursor,
                    viewport,
                    renderer,
                );
            }
        }
        mouse::Interaction::default()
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
        let bounds = layout.bounds();
        let left_w = self.clamped_left(bounds.width);
        let split_x = bounds.x + left_w;
        let grab_rect = Rectangle {
            x: split_x - 4.0,
            y: bounds.y,
            width: 9.0,
            height: bounds.height,
        };
        let state = tree.state.downcast_ref::<SplitState>();

        let mut children = layout.children();
        if let (Some(left_layout), Some(right_layout)) = (children.next(), children.next()) {
            self.left.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                left_layout,
                cursor,
                viewport,
            );
            self.right.as_widget().draw(
                &tree.children[1],
                renderer,
                theme,
                style,
                right_layout,
                cursor,
                viewport,
            );
        }

        let active = state.dragging || cursor.is_over(grab_rect);
        renderer.fill_quad(
            renderer::Quad {
                bounds: Rectangle {
                    x: split_x,
                    y: bounds.y,
                    width: if active { 2.0 } else { 1.0 },
                    height: bounds.height,
                },
                ..Default::default()
            },
            if active {
                self.hover_color
            } else {
                self.divider_color
            },
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let mut children = layout.children();
        let left_layout = children.next()?;
        let right_layout = children.next()?;
        let (left_tree, right_tree) = tree.children.split_at_mut(1);
        let left_overlay = self.left.as_widget_mut().overlay(
            &mut left_tree[0],
            left_layout,
            renderer,
            viewport,
            translation,
        );
        let right_overlay = self.right.as_widget_mut().overlay(
            &mut right_tree[0],
            right_layout,
            renderer,
            viewport,
            translation,
        );
        left_overlay.or(right_overlay)
    }
}

fn tree(editor: &Editor, lang: Language, p: Palette) -> Element<'_, Message> {
    let s = lang.strings();
    let mut list = Column::new().spacing(4).width(Length::Fill);
    for (number, problem) in editor.document.problems.iter().enumerate() {
        let expanded = editor.expanded_problems.contains(&number);
        let problem_active = editor.problem == number;
        let title = lang.problem_title(problem.number, &problem.title);
        let chevron = button(icon::draw(
            if expanded {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            },
            13.0,
            if problem_active { p.green } else { p.muted },
        ))
        .padding([6, 4])
        .on_press(Message::Editor(Edit::ToggleProblem(number)))
        .style(move |_, status| button_style(Tone::Quiet, status, p));

        let problem_btn = button(
            row![
                clipped_text(title, SEMIBOLD, 14.0, None, p),
                text(problem.definitions.len().to_string())
                    .size(11)
                    .color(p.muted)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([6, 8])
        .on_press(Message::Editor(Edit::Select(number, 0)))
        .style(move |_, status| {
            let tone = if problem_active && problem.definitions.is_empty() {
                Tone::Selected
            } else {
                Tone::Quiet
            };
            button_style(tone, status, p)
        });

        list = list.push(
            row![chevron, problem_btn]
                .spacing(2)
                .align_y(Alignment::Center),
        );

        if expanded {
            let mut branch = Column::new().spacing(2).width(Length::Fill);
            if problem.definitions.is_empty()
                && problem.foreign_pages == 0
                && problem.read_only.is_none()
            {
                branch = branch.push(
                    container(text(s.no_definitions).size(12).color(p.muted)).padding([4, 8]),
                );
            }
            for (index, definition) in problem.definitions.iter().enumerate() {
                let routine = &definition.routine;
                let access = match routine.access {
                    Access::Local => "",
                    Access::Public => "LibPub",
                    Access::Private => "LibPriv",
                };
                let symbol = if routine.kind == Kind::Function {
                    "ƒ"
                } else {
                    "›"
                };
                let selected = problem_active && editor.definition == index;
                let compile_state = editor.compile_state(number, index);
                branch = branch.push(tree_child_item(
                    format!("{symbol}  {}", routine.name),
                    Message::Editor(Edit::Select(number, index)),
                    selected,
                    access,
                    compile_state,
                    lang,
                    p,
                ));
            }
            if problem.foreign_pages != 0 {
                branch = branch.push(
                    container(
                        text(lang.more_applications(problem.foreign_pages))
                            .size(12)
                            .color(p.muted),
                    )
                    .padding([4, 8]),
                );
            }
            if let Some(reason) = &problem.read_only {
                branch = branch
                    .push(container(text(reason).size(12).color(p.danger)).padding([4, 8]));
            }
            list = list.push(
                container(Element::new(TreeBranch {
                    left_indent: 14.0,
                    line_color: p.tree_guide,
                    child: branch.into(),
                }))
                .padding(iced::Padding {
                    top: 0.0,
                    right: 0.0,
                    bottom: 2.0,
                    left: 8.0,
                }),
            );
        }
    }

    let editable = editor.document.read_only().is_none();
    let scrolled_tree = scrollable(container(list).padding(iced::Padding {
        top: 0.0,
        right: 10.0,
        bottom: 0.0,
        left: 0.0,
    }))
    .height(Length::Fill)
    .width(Length::Fill);

    let contents = column![
        text(s.problems).font(SEMIBOLD).size(16).color(p.text),
        divider(p.border),
        scrolled_tree,
        divider(p.border),
        row![
            action_if(
                s.add_problem,
                editable.then_some(Message::Editor(Edit::Problem)),
                false,
                p,
            ),
            action_if(
                s.add_function,
                editable.then_some(Message::Editor(Edit::Routine)),
                false,
                p,
            ),
        ]
        .spacing(6),
    ]
    .spacing(9)
    .padding([13, 10]);
    container(contents)
        .style(move |_| container::background(p.field))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

struct TreeBranch<'a> {
    left_indent: f32,
    line_color: Color,
    child: Element<'a, Message>,
}

impl Widget<Message, Theme, Renderer> for TreeBranch<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.child)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.child));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let total_width = limits.max().width;
        let child_width = (total_width - self.left_indent).max(20.0);
        let child_limits = layout::Limits::new(
            Size::new(child_width, 0.0),
            Size::new(child_width, limits.max().height),
        );
        let child_node = self
            .child
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, &child_limits)
            .move_to(Point::new(self.left_indent, 0.0));
        let height = child_node.size().height;
        layout::Node::with_children(Size::new(total_width, height), vec![child_node])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(child_layout) = layout.children().next() {
            self.child
                .as_widget_mut()
                .operate(&mut tree.children[0], child_layout, renderer, operation);
        }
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
        if let Some(child_layout) = layout.children().next() {
            self.child.as_widget_mut().update(
                &mut tree.children[0],
                event,
                child_layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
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
        if let Some(child_layout) = layout.children().next() {
            return self.child.as_widget().mouse_interaction(
                &tree.children[0],
                child_layout,
                cursor,
                viewport,
                renderer,
            );
        }
        mouse::Interaction::default()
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
        let bounds = layout.bounds();
        let trunk_x = bounds.x + 4.0;
        if let Some(child_layout) = layout.children().next() {
            let mut last_y = bounds.y;
            let mut ticks = Vec::new();
            for item_layout in child_layout.children() {
                let mid_y = item_layout.bounds().center_y();
                last_y = last_y.max(mid_y);
                ticks.push(mid_y);
            }
            let trunk_height = if ticks.is_empty() {
                bounds.height
            } else {
                (last_y - bounds.y + 1.0).clamp(0.0, bounds.height)
            };
            if trunk_height > 0.0 {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: trunk_x,
                            y: bounds.y,
                            width: 1.5,
                            height: trunk_height,
                        },
                        ..Default::default()
                    },
                    self.line_color,
                );
            }
            for mid_y in ticks {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: trunk_x,
                            y: mid_y,
                            width: (self.left_indent - 6.0).max(4.0),
                            height: 1.5,
                        },
                        ..Default::default()
                    },
                    self.line_color,
                );
            }
            self.child.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                child_layout,
                cursor,
                viewport,
            );
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let child_layout = layout.children().next()?;
        self.child.as_widget_mut().overlay(
            &mut tree.children[0],
            child_layout,
            renderer,
            viewport,
            translation,
        )
    }
}

fn tree_child_item(
    label: String,
    message: Message,
    selected: bool,
    access: &'static str,
    compile_state: CompileState,
    lang: Language,
    p: Palette,
) -> Element<'static, Message> {
    let s = lang.strings();
    let tone = if selected {
        Tone::Selected
    } else {
        Tone::Quiet
    };
    let (star_color, star_tip) = match compile_state {
        CompileState::Compiled => (p.green, s.compiled),
        CompileState::Uncompiled => (p.warning, s.uncompiled),
        CompileState::Error => (p.danger_accent, s.compile_error),
    };
    let star = tooltip(
        icon::draw(Icon::Star, 12.0, star_color),
        container(text(star_tip).size(12).color(p.text))
            .padding([4, 7])
            .style(move |_| {
                container::background(p.panel)
                    .border(Border::default().color(p.border).width(1).rounded(5))
            }),
        tooltip::Position::Right,
    );
    let mut header = row![
        star,
        clipped_text(
            label,
            if selected { SEMIBOLD } else { SANS },
            14.0,
            None,
            p,
        ),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    if !access.is_empty() {
        header = header.push(
            container(
                text(access)
                    .size(11)
                    .font(SEMIBOLD)
                    .wrapping(text::Wrapping::None)
                    .color(if selected { p.green } else { p.muted }),
            )
            .padding([1, 5])
            .style(move |_| container::Style {
                background: Some(if selected { p.panel } else { p.tint }.into()),
                border: Border::default()
                    .width(1)
                    .rounded(4)
                    .color(if selected { p.tint_border } else { p.border }),
                ..Default::default()
            }),
        );
    }

    button(header)
        .width(Length::Fill)
        .padding([6, 8])
        .on_press(message)
        .style(move |_, status| button_style(tone, status, p))
        .into()
}

fn code<'a>(app: &'a App, editor: &'a Editor, p: Palette) -> Element<'a, Message> {
    let lang = app.language;
    let s = lang.strings();
    let Some(routine) = editor.routine() else {
        let note = editor.document.read_only().or_else(|| {
            editor
                .document
                .problems
                .get(editor.problem)
                .and_then(|problem| problem.read_only.as_deref())
        });
        let (title, body) = if let Some(reason) = note {
            (s.read_only_doc, reason)
        } else {
            (s.no_tibasic_def, s.create_func_or_prgm)
        };
        return container(
            column![
                text(title).font(SEMIBOLD).size(23).color(p.text),
                text(body).color(p.muted).size(14),
                action_if(
                    s.add_function,
                    note.is_none().then_some(Message::Editor(Edit::Routine)),
                    true,
                    p,
                ),
            ]
            .spacing(13)
            .padding(23),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::background(p.panel))
        .into();
    };
    let can_edit = editor.writable() && !app.file_busy;
    let mut name = input(s.function_name_placeholder, &routine.name, p)
        .font(CODE)
        .size(14);
    let mut params = input(s.params_placeholder, &editor.params, p).font(CODE).size(14);
    if can_edit {
        name = name.on_input(|name| Message::Editor(Edit::Name(name)));
        params = params.on_input(|params| Message::Editor(Edit::Params(params)));
    }
    let metadata = row![
        column![metadata_label(s.name_col, p), name]
            .spacing(4)
            .width(Length::FillPortion(2)),
        column![metadata_label(s.params_label, p), params]
            .spacing(4)
            .width(Length::FillPortion(2)),
        column![
            metadata_label(s.type_label, p),
            row![
                segment(
                    "Func",
                    routine.kind == Kind::Function,
                    can_edit,
                    Edit::Kind(Kind::Function),
                    p,
                ),
                segment(
                    "Prgm",
                    routine.kind == Kind::Program,
                    can_edit,
                    Edit::Kind(Kind::Program),
                    p,
                ),
            ]
            .spacing(4)
        ]
        .spacing(4),
        column![
            metadata_label(s.access_label, p),
            row![
                segment(
                    s.local_label,
                    routine.access == Access::Local,
                    can_edit,
                    Edit::Access(Access::Local),
                    p,
                ),
                segment(
                    "LibPriv",
                    routine.access == Access::Private,
                    can_edit && editor.problem == 0,
                    Edit::Access(Access::Private),
                    p,
                ),
                segment(
                    "LibPub",
                    routine.access == Access::Public,
                    can_edit && editor.problem == 0,
                    Edit::Access(Access::Public),
                    p,
                ),
            ]
            .spacing(4)
        ]
        .spacing(4),
    ]
    .spacing(10)
    .align_y(Alignment::End);

    let mode = row![
        segment(
            s.source_mode,
            editor.mode == Mode::Source,
            true,
            Edit::Mode(Mode::Source),
            p,
        ),
        segment(
            s.formulas_mode,
            editor.mode == Mode::Inline,
            true,
            Edit::Mode(Mode::Inline),
            p,
        ),
        Space::new().width(8),
        segment(s.copy, false, true, Edit::Copy, p),
        segment(s.paste, false, can_edit, Edit::Paste, p),
        Space::new().width(Length::Fill),
        segment(
            s.fraction,
            false,
            can_edit,
            Edit::Template(Template::Fraction),
            p,
        ),
        segment("√", false, can_edit, Edit::Template(Template::Root), p),
        segment("x^n", false, can_edit, Edit::Template(Template::Power), p),
        segment("Matrix", false, can_edit, Edit::Template(Template::Matrix), p),
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    let text_area = if editor.mode == Mode::Inline {
        inline(editor, &routine.body, can_edit, lang, p)
    } else {
        source_with_gutter(editor, &routine.body, app.dark_mode, p)
    };

    let compile_status = match editor.current_compile_state() {
        CompileState::Compiled => text(s.compiled).size(12).color(p.green),
        CompileState::Uncompiled => text(s.uncompiled_local).size(12).color(p.warning),
        CompileState::Error => text(s.compile_error).size(12).color(p.danger_accent),
    };

    let diagnostics: Element<'a, Message> = if let Some(issue) = &editor.diagnostic {
        container(
            row![
                text(issue.to_string())
                    .font(SEMIBOLD)
                    .color(p.danger_accent)
                    .size(13)
                    .width(Length::Fill),
                action(s.jump_to_error, Message::Editor(Edit::Diagnostic), false, p),
                compile_status,
            ]
            .align_y(Alignment::Center)
            .spacing(10),
        )
        .padding([7, 10])
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(p.danger_line_bg.into()),
            border: Border::default()
                .width(1)
                .rounded(6)
                .color(p.danger_accent.scale_alpha(0.55)),
            ..Default::default()
        })
        .into()
    } else if editor.checked {
        row![
            row![
                icon::draw(Icon::Check, 14.0, p.green),
                text(s.syntax_valid)
                    .font(SEMIBOLD)
                    .color(p.green)
                    .size(14),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill),
            compile_status,
        ]
        .align_y(Alignment::Center)
        .into()
    } else if !editor.writable() {
        row![
            text(s.readonly_def_hint)
                .color(p.muted)
                .size(13)
                .width(Length::Fill),
            compile_status,
        ]
        .align_y(Alignment::Center)
        .into()
    } else {
        let line = match editor.mode {
            Mode::Inline => editor.selected_line,
            Mode::Source => editor.source.cursor().position.line,
        };
        row![
            text(lang.line_number(line + 1))
                .size(13)
                .color(p.muted)
                .width(Length::Fill),
            compile_status,
        ]
        .align_y(Alignment::Center)
        .into()
    };
    let title = row![
        clipped_text(routine.signature(), CODE, 17.0, Some(p.text), p),
        action(s.test_locally, Message::Editor(Edit::Try), false, p),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    container(
        column![
            title,
            metadata,
            divider(p.border),
            mode,
            text_area,
            diagnostics
        ]
        .spacing(9)
        .padding([13, 15]),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| container::background(p.panel))
    .into()
}

fn metadata_label(label: &'static str, p: Palette) -> Element<'static, Message> {
    text(label).font(SEMIBOLD).size(13).color(p.muted).into()
}

fn segment(
    label: &str,
    active: bool,
    enabled: bool,
    edit: Edit,
    p: Palette,
) -> Element<'static, Message> {
    let tone = if active {
        Tone::Selected
    } else {
        Tone::Secondary
    };
    button(text(label.to_owned()).font(SEMIBOLD).size(13))
        .padding([7, 8])
        .on_press_maybe(enabled.then_some(Message::Editor(edit)))
        .style(move |_, status| button_style(tone, status, p))
        .into()
}

fn inline<'a>(
    editor: &'a Editor,
    source: &'a str,
    editable: bool,
    lang: Language,
    p: Palette,
) -> Element<'a, Message> {
    let s = lang.strings();
    let selected_page = editor.selected_line / LINES_PER_PAGE;
    let count = editor.line_count();
    let first = selected_page * LINES_PER_PAGE;
    let last = (first + LINES_PER_PAGE).min(count);
    let bad_line = editor.diagnostic.as_ref().map(|diagnostic| diagnostic.line);
    let lines = Column::with_children((first..last).map(|index| {
        let range = editor.line_range(index).expect("indexed source line");
        let line = &source[range.clone()];
        let selected = editor.selected_line == index;
        inline_line(
            editor.formula(index, line),
            line,
            range.start,
            index,
            LineFlags {
                editable,
                selected,
                error: bad_line == Some(index + 1),
                fraction: if selected {
                    editor.selected_fraction.clone()
                } else {
                    None
                },
            },
            p,
        )
    }))
    .width(Length::Fill)
    .padding(5)
    .spacing(3)
    .clip(true);
    let document_id = BuildHasherDefault::<DefaultHasher>::default().hash_one(&editor.id);
    let scroller = keyed_column([(
        (
            document_id,
            editor.problem,
            editor.definition,
            selected_page,
        ),
        scrollable(lines)
            .height(Length::Fill)
            .width(Length::Fill)
            .into(),
    )]);

    let nav = row![
        action_if(
            s.add_line,
            editable.then_some(Message::Editor(Edit::AddLine(editor.selected_line))),
            false,
            p,
        ),
        action_if(
            s.remove_line,
            editable.then_some(Message::Editor(Edit::DeleteLine)),
            false,
            p,
        ),
        Space::new().width(Length::Fill),
    ]
    .spacing(5);
    let nav = if editable && editor.selected_fraction.is_some() {
        nav.push(action(
            s.remove_fraction,
            Message::Editor(Edit::DeleteFraction),
            false,
            p,
        ))
    } else {
        nav
    };
    let nav = if count > LINES_PER_PAGE {
        nav.push(action_if(
            s.prev_lines,
            (selected_page > 0).then_some(Message::Editor(Edit::Line(
                selected_page.saturating_sub(1) * LINES_PER_PAGE,
            ))),
            false,
            p,
        ))
        .push(action_if(
            s.next_lines,
            ((selected_page + 1) * LINES_PER_PAGE < count).then_some(Message::Editor(Edit::Line(
                (selected_page + 1) * LINES_PER_PAGE,
            ))),
            false,
            p,
        ))
    } else {
        nav
    };
    column![
        panel(scroller, p.field, p.border, 7)
            .width(Length::Fill)
            .height(Length::Fill),
        nav,
    ]
    .spacing(5)
    .height(Length::Fill)
    .into()
}

struct LineFlags {
    editable: bool,
    selected: bool,
    error: bool,
    fraction: Option<std::ops::Range<usize>>,
}

fn inline_line(
    parts: &[math::Part],
    line: &str,
    offset: usize,
    index: usize,
    flags: LineFlags,
    p: Palette,
) -> Element<'static, Message> {
    let number = button(
        text((index + 1).to_string())
            .font(CODE)
            .size(13)
            .width(Length::Fill)
            .align_x(alignment::Horizontal::Right)
            .color(if flags.error {
                p.danger_accent
            } else if flags.selected {
                p.green
            } else {
                p.muted
            }),
    )
    .padding([3, 6])
    .width(42)
    .on_press(Message::Editor(Edit::Line(index)))
    .style(move |_, status| button_style(Tone::Quiet, status, p));
    let formula = math::line(
        parts,
        line,
        offset,
        index,
        flags.editable,
        flags.selected,
        flags.error,
        flags.fraction,
    );
    let row = row![number, formula]
        .align_y(Alignment::Center)
        .spacing(6)
        .padding([3, 4]);
    container(row)
        .width(Length::Fill)
        .style(move |_| {
            if flags.error {
                container::Style {
                    background: Some(p.danger_line_bg.into()),
                    border: Border::default()
                        .width(1)
                        .rounded(4)
                        .color(p.danger_accent.scale_alpha(0.6)),
                    ..Default::default()
                }
            } else if flags.selected {
                container::background(p.tint.scale_alpha(0.58))
            } else {
                container::background(p.field)
            }
        })
        .into()
}

fn source_with_gutter<'a>(
    editor: &'a Editor,
    source: &'a str,
    dark: bool,
    p: Palette,
) -> Element<'a, Message> {
    let line_count = source.split('\n').count().max(1);
    let digits = line_count.to_string().len().max(3);
    let gutter_width = (digits as f32 * 8.6 + 18.0).round();
    let doc_hash = BuildHasherDefault::<DefaultHasher>::default().hash_one(&editor.id);
    let doc_key = (doc_hash, editor.problem, editor.definition, editor.revision);
    let cursor_line = editor.source.cursor().position.line;
    let error_line = editor
        .diagnostic
        .as_ref()
        .and_then(|d| d.line.checked_sub(1));

    let editor_widget = text_editor(&editor.source)
        .id(CODE_ID)
        .placeholder("TI-Basic")
        .font(CODE)
        .size(CODE_FONT_SIZE)
        .line_height(text::LineHeight::Absolute(Pixels(CODE_LINE_HEIGHT)))
        .wrapping(text::Wrapping::WordOrGlyph)
        .padding(iced::Padding {
            top: CODE_PAD_TOP,
            right: CODE_PAD_RIGHT,
            bottom: CODE_PAD_BOTTOM,
            left: CODE_PAD_LEFT,
        })
        .height(Length::Shrink)
        .min_height(360.0)
        .highlight_with::<TiBasicHighlighter>(
            TiBasicHighlightSettings {
                doc_key: (doc_hash, editor.problem, editor.definition),
                dark,
            },
            crate::highlight::format,
        )
        .on_action(|action| Message::Editor(Edit::Source(action)))
        .style(move |_, _| text_editor::Style {
            background: Color::TRANSPARENT.into(),
            border: Border::default(),
            placeholder: p.muted,
            value: p.text,
            selection: p.selection,
        });

    let code_with_gutter = Element::new(CodeWithGutter {
        child: editor_widget.into(),
        source,
        doc_key,
        cursor_line,
        error_line,
        line_count,
        gutter_width,
        palette: p,
    });

    let scroller = scrollable(code_with_gutter)
        .id(CODE_SCROLL_ID)
        .width(Length::Fill)
        .height(Length::Fill);

    container(scroller)
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .style(move |_| container::Style {
            background: Some(p.field.into()),
            border: Border::default().rounded(6).width(1).color(p.border),
            ..Default::default()
        })
        .into()
}

struct CodeWithGutter<'a> {
    child: Element<'a, Message>,
    source: &'a str,
    doc_key: (u64, usize, usize, u64),
    cursor_line: usize,
    error_line: Option<usize>,
    line_count: usize,
    gutter_width: f32,
    palette: Palette,
}

#[derive(Default)]
struct GutterState {
    cache_key: Option<((u64, usize, usize, u64), u32)>,
    line_y: Vec<f32>,
    last_cursor_line: usize,
}

impl GutterState {
    fn ensure_lines(
        &mut self,
        source: &str,
        doc_key: (u64, usize, usize, u64),
        text_area_width: f32,
    ) {
        let width_key = text_area_width.round().max(1.0) as u32;
        if self.cache_key == Some((doc_key, width_key)) {
            return;
        }
        self.cache_key = Some((doc_key, width_key));
        self.line_y.clear();
        let mut y = 0.0f32;
        for line in source.split('\n') {
            self.line_y.push(y);
            let height = if line.is_empty() {
                CODE_LINE_HEIGHT
            } else {
                let p = <Renderer as iced::advanced::text::Renderer>::Paragraph::with_text(
                    AdvText {
                        content: line,
                        bounds: Size::new(text_area_width, f32::INFINITY),
                        size: Pixels(CODE_FONT_SIZE),
                        line_height: text::LineHeight::Absolute(Pixels(CODE_LINE_HEIGHT)),
                        font: CODE,
                        align_x: text::Alignment::Default,
                        align_y: alignment::Vertical::Top,
                        shaping: text::Shaping::Advanced,
                        wrapping: text::Wrapping::WordOrGlyph,
                    },
                );
                let visual_lines = (p.min_bounds().height / CODE_LINE_HEIGHT)
                    .round()
                    .max(1.0);
                visual_lines * CODE_LINE_HEIGHT
            };
            y += height;
        }
    }
}

impl Widget<Message, Theme, Renderer> for CodeWithGutter<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<GutterState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(GutterState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.child)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.child));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn size_hint(&self) -> Size<Length> {
        self.child.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let total_width = limits.max().width;
        let editor_width = (total_width - self.gutter_width).max(40.0);
        let child_limits = layout::Limits::new(
            Size::new(editor_width, limits.min().height),
            Size::new(editor_width, limits.max().height),
        );
        let child_node =
            self.child
                .as_widget_mut()
                .layout(&mut tree.children[0], renderer, &child_limits);
        let text_area_width = (child_node.size().width - CODE_PAD_LEFT - CODE_PAD_RIGHT).max(20.0);
        let state = tree.state.downcast_mut::<GutterState>();
        state.ensure_lines(self.source, self.doc_key, text_area_width);
        let height = child_node.size().height;
        layout::Node::with_children(
            Size::new(total_width, height),
            vec![child_node.move_to(Point::new(self.gutter_width, 0.0))],
        )
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(child_layout) = layout.children().next() {
            self.child
                .as_widget_mut()
                .operate(&mut tree.children[0], child_layout, renderer, operation);
        }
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
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<GutterState>();
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event
            && let Some(pos) = cursor.position_over(Rectangle {
                x: bounds.x,
                y: bounds.y,
                width: self.gutter_width,
                height: bounds.height,
            })
        {
            let rel_y = (pos.y - bounds.y - CODE_PAD_TOP).max(0.0);
            let line = state
                .line_y
                .partition_point(|&top| top <= rel_y)
                .saturating_sub(1)
                .min(self.line_count.saturating_sub(1));
            shell.publish(Message::Editor(Edit::GotoLine(line)));
            shell.capture_event();
            return;
        }
        if let Some(child_layout) = layout.children().next() {
            self.child.as_widget_mut().update(
                &mut tree.children[0],
                event,
                child_layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
        if self.cursor_line != state.last_cursor_line {
            state.last_cursor_line = self.cursor_line;
            if let Some(&line_top) = state.line_y.get(self.cursor_line) {
                let abs_top = bounds.y + CODE_PAD_TOP + line_top;
                let abs_bottom = abs_top + CODE_LINE_HEIGHT;
                if abs_top < viewport.y {
                    let target = (CODE_PAD_TOP + line_top - CODE_LINE_HEIGHT * 0.5).max(0.0);
                    shell.publish(Message::Editor(Edit::ScrollCodeTo(target)));
                } else if abs_bottom > viewport.y + viewport.height {
                    let target = (CODE_PAD_TOP + line_top + CODE_LINE_HEIGHT + CODE_PAD_BOTTOM
                        - viewport.height)
                        .max(0.0);
                    shell.publish(Message::Editor(Edit::ScrollCodeTo(target)));
                }
            }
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
        let bounds = layout.bounds();
        if cursor.is_over(Rectangle {
            x: bounds.x,
            y: bounds.y,
            width: self.gutter_width,
            height: bounds.height,
        }) {
            return mouse::Interaction::Pointer;
        }
        if let Some(child_layout) = layout.children().next() {
            return self.child.as_widget().mouse_interaction(
                &tree.children[0],
                child_layout,
                cursor,
                viewport,
                renderer,
            );
        }
        mouse::Interaction::default()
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
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<GutterState>();
        let p = self.palette;
        let gutter_top = viewport.y.min(bounds.y);
        let gutter_bottom = (viewport.y + viewport.height).max(bounds.y + bounds.height);
        let gutter_rect = Rectangle {
            x: bounds.x,
            y: gutter_top,
            width: self.gutter_width,
            height: (gutter_bottom - gutter_top).max(0.0),
        };
        renderer.fill_quad(
            renderer::Quad {
                bounds: gutter_rect,
                ..Default::default()
            },
            p.gutter,
        );
        renderer.fill_quad(
            renderer::Quad {
                bounds: Rectangle {
                    x: bounds.x + self.gutter_width - 1.0,
                    y: gutter_rect.y,
                    width: 1.0,
                    height: gutter_rect.height,
                },
                ..Default::default()
            },
            p.border,
        );

        let visible_top = (viewport.y - bounds.y - CODE_PAD_TOP - CODE_LINE_HEIGHT).max(0.0);
        let visible_bottom = (viewport.y + viewport.height - bounds.y - CODE_PAD_TOP).max(0.0);
        let first_line = state
            .line_y
            .partition_point(|&top| top < visible_top)
            .saturating_sub(1);
        for (line_idx, &line_top) in state.line_y.iter().enumerate().skip(first_line) {
            if line_top > visible_bottom {
                break;
            }
            let y = bounds.y + CODE_PAD_TOP + line_top;
            let is_cursor = line_idx == self.cursor_line;
            let is_error = self.error_line == Some(line_idx);
            let row_h = state
                .line_y
                .get(line_idx + 1)
                .map_or(CODE_LINE_HEIGHT, |&next| {
                    (next - line_top).max(CODE_LINE_HEIGHT)
                });
            if is_error {
                // Full-row red background across code area
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: bounds.x + self.gutter_width,
                            y,
                            width: (bounds.width - self.gutter_width).max(0.0),
                            height: row_h,
                        },
                        ..Default::default()
                    },
                    p.danger_line_bg,
                );
                // Gutter error background + left accent bar + top/bottom borders
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: bounds.x,
                            y,
                            width: self.gutter_width - 1.0,
                            height: row_h,
                        },
                        ..Default::default()
                    },
                    p.danger_gutter_bg,
                );
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: bounds.x,
                            y,
                            width: 3.0,
                            height: row_h,
                        },
                        ..Default::default()
                    },
                    p.danger_accent,
                );
                let edge = p.danger_accent.scale_alpha(0.45);
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: bounds.x,
                            y,
                            width: bounds.width,
                            height: 1.0,
                        },
                        ..Default::default()
                    },
                    edge,
                );
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: bounds.x,
                            y: y + row_h - 1.0,
                            width: bounds.width,
                            height: 1.0,
                        },
                        ..Default::default()
                    },
                    edge,
                );
            } else if is_cursor {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: bounds.x + self.gutter_width,
                            y,
                            width: (bounds.width - self.gutter_width).max(0.0),
                            height: row_h,
                        },
                        ..Default::default()
                    },
                    p.cursor_line_bg,
                );
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: bounds.x,
                            y,
                            width: self.gutter_width - 1.0,
                            height: row_h,
                        },
                        ..Default::default()
                    },
                    p.tint.scale_alpha(0.7),
                );
            }

            let label = (line_idx + 1).to_string();
            let num_color = if is_error {
                p.danger_accent
            } else if is_cursor {
                p.green
            } else {
                p.muted
            };
            renderer.fill_text(
                AdvText {
                    content: label,
                    bounds: Size::new(self.gutter_width - 12.0, CODE_LINE_HEIGHT),
                    size: Pixels(13.0),
                    line_height: text::LineHeight::Absolute(Pixels(CODE_LINE_HEIGHT)),
                    font: CODE,
                    align_x: text::Alignment::Right,
                    align_y: alignment::Vertical::Top,
                    shaping: text::Shaping::Basic,
                    wrapping: text::Wrapping::None,
                },
                Point::new(bounds.x + self.gutter_width - 10.0, y),
                num_color,
                *viewport,
            );
        }

        if let Some(child_layout) = layout.children().next() {
            self.child.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                child_layout,
                cursor,
                viewport,
            );
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let child_layout = layout.children().next()?;
        self.child.as_widget_mut().overlay(
            &mut tree.children[0],
            child_layout,
            renderer,
            viewport,
            translation,
        )
    }
}
