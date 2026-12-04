use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};

use iced::advanced::text::{Paragraph as _, Renderer as _, Text as AdvText};
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, layout, mouse, overlay, renderer};
use iced::widget::{
    Column, Space, button, column, container, keyed_column, pane_grid, row, scrollable, text,
    text_editor,
};
use iced::{
    Alignment, Border, Color, Element, Event, Length, Pixels, Point, Rectangle, Renderer, Size,
    Theme, Vector, alignment, color,
};
use ti_basic::{Access, Kind};
use ti_library::DraftOrigin;

use crate::app::{App, CODE_ID, CODE_SCROLL_ID, EditorAction as Edit, EditorPane, Message};
use crate::editor::{Editor, LINES_PER_PAGE, Mode, Template};
use crate::files::FileAction as File;
use crate::icon::{self, Icon};
use crate::math;
use crate::ui::{
    BORDER, CODE, DANGER, FIELD, FOCUS, GREEN, MUTED, PANEL, SEMIBOLD, TEXT, TINT, Tone, action,
    action_if, button_style, content, divider, heading, input, panel,
};

const CODE_FONT_SIZE: f32 = 15.0;
const CODE_LINE_HEIGHT: f32 = 22.0;
const CODE_PAD_TOP: f32 = 11.0;
const CODE_PAD_BOTTOM: f32 = 11.0;
const CODE_PAD_LEFT: f32 = 10.0;
const CODE_PAD_RIGHT: f32 = 12.0;

pub fn document(app: &App) -> Element<'_, Message> {
    let Some(editor) = app.editor() else {
        return content(column![
            heading("Programmeditor", ""),
            action("Neues Dokument", Message::New, true)
        ]);
    };
    let title = format!(
        "{}.tns{}",
        editor.name,
        if editor.dirty { " *" } else { "" }
    );
    let is_device = matches!(editor.origin, DraftOrigin::Device { .. });
    let save_label = if is_device {
        "Kompilieren & Hochladen"
    } else {
        "Kompilieren & Speichern"
    };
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
                    icon::draw(Icon::Check, 14.0, GREEN),
                    text(&activity.summary)
                        .font(SEMIBOLD)
                        .size(13)
                        .color(GREEN)
                        .width(Length::Fill),
                    action_if(
                        "Rückgängig",
                        (activity.can_undo && editor.writable() && !app.file_busy)
                            .then_some(Message::UndoAiActivity),
                        false
                    ),
                    action_if(
                        "Speichern",
                        (editor.dirty && can_save).then_some(Message::Files(File::Save(false))),
                        true
                    ),
                    crate::ui::quiet_action("OK", Message::DismissAiActivity),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([8, 12])
            .width(Length::Fill)
            .style(|_| container::Style {
                background: Some(TINT.into()),
                border: Border::default()
                    .width(1)
                    .rounded(6)
                    .color(color!(0xbdd0c2)),
                ..Default::default()
            })
        });
    let tools = row![
        action_if(
            "Syntax prüfen",
            editor
                .routine()
                .is_some()
                .then_some(Message::Editor(Edit::Check)),
            false
        ),
        action_if(
            "Kopie …",
            (!app.file_busy).then_some(Message::Files(File::Save(true))),
            false
        ),
        action_if(
            "Auf Gerät …",
            (!app.file_busy
                && !app.usb_busy
                && app.device().is_some()
                && editor.document.read_only().is_none())
            .then_some(Message::Files(File::Transfer)),
            false
        ),
        action_if(
            save_label,
            can_save.then_some(Message::Files(File::Save(false))),
            true
        ),
    ]
    .spacing(7);
    let panes = pane_grid(&app.editor_panes, |_, pane, _| {
        let body = match pane {
            EditorPane::Problems => tree(editor),
            EditorPane::Code => code(app, editor),
        };
        pane_grid::Content::new(container(body).clip(true))
    })
    .spacing(1)
    .min_size(148)
    .on_resize(9, Message::ResizeEditor)
    .style(|theme| {
        let line = pane_grid::Line {
            color: FOCUS,
            width: 1.0,
        };
        pane_grid::Style {
            hovered_split: line,
            picked_split: line,
            ..pane_grid::default(theme)
        }
    });
    let dimensions = panel(panes, BORDER, 8)
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true);
    content(
        column![
            row![heading(title, editor.origin_label()), tools]
                .spacing(10)
                .align_y(Alignment::Center),
        ]
        .extend(ai_banner.map(Element::from))
        .push(dimensions),
    )
}

fn tree(editor: &Editor) -> Element<'_, Message> {
    let mut list = Column::new().spacing(4).width(Length::Fill);
    for (number, problem) in editor.document.problems.iter().enumerate() {
        let expanded = editor.expanded_problems.contains(&number);
        let problem_active = editor.problem == number;
        let title = if problem.title.is_empty() {
            format!("Problem {}", problem.number)
        } else {
            format!("{} · {}", problem.number, problem.title)
        };
        let chevron = button(icon::draw(
            if expanded {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            },
            13.0,
            if problem_active { GREEN } else { MUTED },
        ))
        .padding([6, 4])
        .on_press(Message::Editor(Edit::ToggleProblem(number)))
        .style(|_, status| button_style(Tone::Quiet, status));

        let problem_btn = button(
            row![
                container(
                    text(title)
                        .font(SEMIBOLD)
                        .size(14)
                        .wrapping(iced::widget::text::Wrapping::None)
                )
                .width(Length::Fill)
                .clip(true),
                text(problem.definitions.len().to_string())
                    .size(11)
                    .color(MUTED),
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
            button_style(tone, status)
        });

        list = list.push(
            row![chevron, problem_btn]
                .spacing(2)
                .align_y(Alignment::Center),
        );

        if expanded {
            let mut branch = Column::new().spacing(2).width(Length::Fill);
            if problem.definitions.is_empty() && problem.foreign_pages == 0 && problem.read_only.is_none() {
                branch = branch.push(
                    container(text("Keine Definitionen").size(12).color(MUTED)).padding([4, 8]),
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
                branch = branch.push(tree_child_item(
                    format!("{symbol}  {}", routine.name),
                    Message::Editor(Edit::Select(number, index)),
                    selected,
                    access,
                ));
            }
            if problem.foreign_pages != 0 {
                branch = branch.push(
                    container(
                        text(format!("{} weitere Anwendungen", problem.foreign_pages))
                            .size(12)
                            .color(MUTED),
                    )
                    .padding([4, 8]),
                );
            }
            if let Some(reason) = &problem.read_only {
                branch = branch.push(container(text(reason).size(12).color(DANGER)).padding([4, 8]));
            }
            let guide = container(Space::new().width(1).height(Length::Fill))
                .style(|_| container::background(BORDER));
            list = list.push(
                container(
                    row![guide, branch]
                        .spacing(6)
                        .height(Length::Shrink),
                )
                .padding(iced::Padding {
                    top: 0.0,
                    right: 0.0,
                    bottom: 2.0,
                    left: 11.0,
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
        text("Probleme").font(SEMIBOLD).size(16),
        divider(BORDER),
        scrolled_tree,
        divider(BORDER),
        row![
            action_if(
                "+ Problem",
                editable.then_some(Message::Editor(Edit::Problem)),
                false
            ),
            action_if(
                "+ Funktion",
                editable.then_some(Message::Editor(Edit::Routine)),
                false
            ),
        ]
        .spacing(6),
    ]
    .spacing(9)
    .padding([13, 10]);
    container(contents)
        .style(|_| container::background(FIELD))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn tree_child_item(
    label: String,
    message: Message,
    selected: bool,
    access: &'static str,
) -> Element<'static, Message> {
    let tone = if selected {
        Tone::Selected
    } else {
        Tone::Quiet
    };
    let mut header = row![
        container(
            text(label)
                .font(if selected { SEMIBOLD } else { crate::ui::SANS })
                .size(14)
                .wrapping(iced::widget::text::Wrapping::None)
        )
        .width(Length::Fill)
        .clip(true),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    if !access.is_empty() {
        header = header.push(
            container(
                text(access)
                    .size(11)
                    .font(SEMIBOLD)
                    .color(if selected { GREEN } else { MUTED }),
            )
            .padding([1, 5])
            .style(move |_| container::Style {
                background: Some(if selected { PANEL } else { TINT }.into()),
                border: Border::default()
                    .width(1)
                    .rounded(4)
                    .color(if selected { color!(0xbdd0c2) } else { BORDER }),
                ..Default::default()
            }),
        );
    }

    button(header)
        .width(Length::Fill)
        .padding([6, 8])
        .on_press(message)
        .style(move |_, status| button_style(tone, status))
        .into()
}

fn code<'a>(app: &'a App, editor: &'a Editor) -> Element<'a, Message> {
    let Some(routine) = editor.routine() else {
        let note = editor.document.read_only().or_else(|| {
            editor
                .document
                .problems
                .get(editor.problem)
                .and_then(|problem| problem.read_only.as_deref())
        });
        let (title, body) = if let Some(reason) = note {
            ("Schreibgeschütztes Dokument", reason)
        } else {
            (
                "Dieses Problem hat keine TI-Basic-Definition",
                "Lege eine Funktion oder ein Programm an.",
            )
        };
        return container(
            column![
                text(title).font(SEMIBOLD).size(23),
                text(body).color(MUTED).size(14),
                action_if(
                    "+ Funktion",
                    note.is_none().then_some(Message::Editor(Edit::Routine)),
                    true
                ),
            ]
            .spacing(13)
            .padding(23),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
    };
    let can_edit = editor.writable() && !app.file_busy;
    let mut name = input("Funktionsname", &routine.name).font(CODE).size(14);
    let mut params = input("z. B. a, b", &editor.params).font(CODE).size(14);
    if can_edit {
        name = name.on_input(|name| Message::Editor(Edit::Name(name)));
        params = params.on_input(|params| Message::Editor(Edit::Params(params)));
    }
    let metadata = row![
        column![metadata_label("Name"), name]
            .spacing(4)
            .width(Length::FillPortion(2)),
        column![metadata_label("Parameter"), params]
            .spacing(4)
            .width(Length::FillPortion(2)),
        column![
            metadata_label("Typ"),
            row![
                segment(
                    "Func",
                    routine.kind == Kind::Function,
                    can_edit,
                    Edit::Kind(Kind::Function)
                ),
                segment(
                    "Prgm",
                    routine.kind == Kind::Program,
                    can_edit,
                    Edit::Kind(Kind::Program)
                ),
            ]
            .spacing(4)
        ]
        .spacing(4),
        column![
            metadata_label("Zugriff"),
            row![
                segment(
                    "Lokal",
                    routine.access == Access::Local,
                    can_edit,
                    Edit::Access(Access::Local)
                ),
                segment(
                    "LibPriv",
                    routine.access == Access::Private,
                    can_edit && editor.problem == 0,
                    Edit::Access(Access::Private)
                ),
                segment(
                    "LibPub",
                    routine.access == Access::Public,
                    can_edit && editor.problem == 0,
                    Edit::Access(Access::Public)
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
            "Quelltext",
            editor.mode == Mode::Source,
            true,
            Edit::Mode(Mode::Source)
        ),
        segment(
            "Formeln",
            editor.mode == Mode::Inline,
            true,
            Edit::Mode(Mode::Inline)
        ),
        Space::new().width(8),
        segment("Kopieren", false, true, Edit::Copy),
        segment("Einfügen", false, can_edit, Edit::Paste),
        Space::new().width(Length::Fill),
        segment("Bruch", false, can_edit, Edit::Template(Template::Fraction)),
        segment("√", false, can_edit, Edit::Template(Template::Root)),
        segment("x^n", false, can_edit, Edit::Template(Template::Power)),
        segment("Matrix", false, can_edit, Edit::Template(Template::Matrix)),
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    let text_area = if editor.mode == Mode::Inline {
        inline(editor, &routine.body, can_edit)
    } else {
        source_with_gutter(editor, &routine.body)
    };

    let compile_status = if editor.dirty {
        text("Nicht kompiliert (lokal gesichert)")
            .size(12)
            .color(color!(0x905e22))
    } else {
        text("Kompiliert").size(12).color(MUTED)
    };

    let diagnostics = if let Some(issue) = &editor.diagnostic {
        row![
            text(issue.to_string())
                .color(DANGER)
                .size(13)
                .width(Length::Fill),
            action("Zur Stelle", Message::Editor(Edit::Diagnostic), false),
            compile_status,
        ]
        .align_y(Alignment::Center)
        .spacing(10)
    } else if editor.checked {
        row![
            row![
                icon::draw(Icon::Check, 14.0, GREEN),
                text("Syntax gültig").font(SEMIBOLD).color(GREEN).size(14),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill),
            compile_status,
        ]
        .align_y(Alignment::Center)
    } else if !editor.writable() {
        row![
            text("Diese Definition ist schreibgeschützt (Kopieren möglich)")
                .color(MUTED)
                .size(13)
                .width(Length::Fill),
            compile_status,
        ]
        .align_y(Alignment::Center)
    } else {
        let line = match editor.mode {
            Mode::Inline => editor.selected_line,
            Mode::Source => editor.source.cursor().position.line,
        };
        row![
            text(format!("Zeile {}", line + 1))
                .size(13)
                .color(MUTED)
                .width(Length::Fill),
            compile_status,
        ]
        .align_y(Alignment::Center)
    };
    let title = row![
        text(routine.signature())
            .font(CODE)
            .size(18)
            .wrapping(iced::widget::text::Wrapping::None)
            .width(Length::Fill),
        action("Lokal testen", Message::Editor(Edit::Try), false),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    container(
        column![
            title,
            metadata,
            divider(BORDER),
            mode,
            text_area,
            diagnostics
        ]
        .spacing(9)
        .padding([13, 15]),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(|_| container::background(PANEL))
    .into()
}

fn metadata_label(label: &'static str) -> Element<'static, Message> {
    text(label).font(SEMIBOLD).size(13).color(MUTED).into()
}

fn segment(label: &str, active: bool, enabled: bool, edit: Edit) -> Element<'static, Message> {
    let tone = if active {
        Tone::Selected
    } else {
        Tone::Secondary
    };
    button(text(label.to_owned()).font(SEMIBOLD).size(13))
        .padding([7, 8])
        .on_press_maybe(enabled.then_some(Message::Editor(edit)))
        .style(move |_, status| button_style(tone, status))
        .into()
}

fn inline<'a>(editor: &'a Editor, source: &'a str, editable: bool) -> Element<'a, Message> {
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
            editable,
            selected,
            bad_line == Some(index + 1),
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
            "+ Zeile",
            editable.then_some(Message::Editor(Edit::AddLine(editor.selected_line))),
            false
        ),
        action_if(
            "Zeile entfernen",
            editable.then_some(Message::Editor(Edit::DeleteLine)),
            false
        ),
        Space::new().width(Length::Fill),
    ]
    .spacing(5);
    let nav = if count > LINES_PER_PAGE {
        nav.push(action_if(
            "‹ Zeilen",
            (selected_page > 0).then_some(Message::Editor(Edit::Line(
                selected_page.saturating_sub(1) * LINES_PER_PAGE,
            ))),
            false,
        ))
        .push(action_if(
            "Zeilen ›",
            ((selected_page + 1) * LINES_PER_PAGE < count).then_some(Message::Editor(Edit::Line(
                (selected_page + 1) * LINES_PER_PAGE,
            ))),
            false,
        ))
    } else {
        nav
    };
    column![
        panel(scroller, FIELD, 7)
            .width(Length::Fill)
            .height(Length::Fill),
        nav,
    ]
    .spacing(5)
    .height(Length::Fill)
    .into()
}

fn inline_line(
    parts: &[math::Part],
    line: &str,
    offset: usize,
    index: usize,
    editable: bool,
    selected: bool,
    highlight: bool,
) -> Element<'static, Message> {
    let number = button(
        text((index + 1).to_string())
            .font(CODE)
            .size(13)
            .width(Length::Fill)
            .align_x(alignment::Horizontal::Right)
            .color(if selected { GREEN } else { MUTED }),
    )
    .padding([3, 6])
    .width(42)
    .on_press(Message::Editor(Edit::Line(index)))
    .style(|_, status| button_style(Tone::Quiet, status));
    let formula = math::line(parts, line, offset, index, editable, selected, highlight);
    let row = row![number, formula]
        .align_y(Alignment::Center)
        .spacing(6)
        .padding([3, 4]);
    container(row)
        .width(Length::Fill)
        .style(move |_| {
            container::background(if selected {
                TINT.scale_alpha(0.58)
            } else {
                FIELD
            })
        })
        .into()
}

fn source_with_gutter<'a>(editor: &'a Editor, source: &'a str) -> Element<'a, Message> {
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
        .on_action(|action| Message::Editor(Edit::Source(action)))
        .style(|_, _| text_editor::Style {
            background: Color::TRANSPARENT.into(),
            border: Border::default(),
            placeholder: MUTED,
            value: TEXT,
            selection: color!(0xbdd7c8),
        });

    let code_with_gutter = Element::new(CodeWithGutter {
        child: editor_widget.into(),
        source,
        doc_key,
        cursor_line,
        error_line,
        line_count,
        gutter_width,
    });

    let scroller = scrollable(code_with_gutter)
        .id(CODE_SCROLL_ID)
        .width(Length::Fill)
        .height(Length::Fill);

    container(scroller)
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .style(|_| container::Style {
            background: Some(FIELD.into()),
            border: Border::default().rounded(6).width(1).color(BORDER),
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
        let gutter_bg = color!(0xf2f0e8);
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
            gutter_bg,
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
            BORDER,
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
            if is_error || is_cursor {
                let row_h = state
                    .line_y
                    .get(line_idx + 1)
                    .map_or(CODE_LINE_HEIGHT, |&next| (next - line_top).max(CODE_LINE_HEIGHT));
                let highlight = if is_error {
                    DANGER.scale_alpha(0.14)
                } else {
                    TINT.scale_alpha(0.7)
                };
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
                    highlight,
                );
            }
            let label = (line_idx + 1).to_string();
            let p = <Renderer as iced::advanced::text::Renderer>::Paragraph::with_text(AdvText {
                content: label.as_str(),
                bounds: Size::new(self.gutter_width - 12.0, CODE_LINE_HEIGHT),
                size: Pixels(13.0),
                line_height: text::LineHeight::Absolute(Pixels(CODE_LINE_HEIGHT)),
                font: CODE,
                align_x: text::Alignment::Default,
                align_y: alignment::Vertical::Top,
                shaping: text::Shaping::Basic,
                wrapping: text::Wrapping::None,
            });
            let min = p.min_bounds();
            let x = (bounds.x + self.gutter_width - 10.0 - min.width).max(bounds.x + 2.0);
            let num_color = if is_error {
                DANGER
            } else if is_cursor {
                GREEN
            } else {
                MUTED
            };
            renderer.fill_paragraph(&p, Point::new(x, y), num_color, *viewport);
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
