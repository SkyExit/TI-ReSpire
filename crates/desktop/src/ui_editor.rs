use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};

use iced::widget::{
    Column, Space, button, column, container, keyed_column, pane_grid, row, scrollable, text,
    text_editor,
};
use iced::{Alignment, Border, Element, Length, color};
use ti_basic::{Access, Kind};
use ti_library::DraftOrigin;

use crate::app::{App, CODE_ID, EditorAction as Edit, EditorPane, Message};
use crate::editor::{Editor, LINES_PER_PAGE, Mode, Template};
use crate::files::FileAction as File;
use crate::icon::{self, Icon};
use crate::math;
use crate::ui::{
    BORDER, CODE, DANGER, FIELD, FOCUS, GREEN, MUTED, PANEL, SEMIBOLD, TEXT, TINT, Tone, action,
    action_if, button_style, content, divider, heading, input, panel,
};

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
    content(column![
        row![heading(title, editor.origin_label()), tools]
            .spacing(10)
            .align_y(Alignment::Center),
        dimensions,
    ])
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
        text_editor(&editor.source)
            .id(CODE_ID)
            .placeholder("TI-Basic")
            .font(CODE)
            .size(15)
            .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
            .padding(11)
            .height(Length::Fill)
            .on_action(|action| Message::Editor(Edit::Source(action)))
            .style(|_, status| text_editor::Style {
                background: FIELD.into(),
                border: Border::default().rounded(6).width(1).color(match status {
                    text_editor::Status::Focused { .. } => FOCUS,
                    _ => BORDER,
                }),
                placeholder: MUTED,
                value: TEXT,
                selection: color!(0xbdd7c8),
            })
            .into()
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
            .size(12)
            .color(if selected { GREEN } else { MUTED }),
    )
    .padding([3, 5])
    .width(38)
    .on_press(Message::Editor(Edit::Line(index)))
    .style(|_, status| button_style(Tone::Quiet, status));
    let formula = math::line(parts, line, offset, index, editable, selected, highlight);
    let row = row![number, formula]
        .align_y(Alignment::Center)
        .spacing(5)
        .padding([2, 4]);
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
