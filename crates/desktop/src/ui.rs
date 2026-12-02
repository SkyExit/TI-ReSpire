use chrono::{DateTime, Local};
use iced::widget::{
    Column, Row, Space, button, checkbox, column, container, opaque, row, scrollable, stack, text,
    text_input,
};
use iced::{Alignment, Border, Color, Element, Font, Length, Theme, color, font, theme};
use std::time::SystemTime;

use crate::app::{App, LIST_ID, Message, Page};
use crate::files::{FileAction as File, Modal};
use crate::icon::{self, Icon};
use crate::updates;

pub const BG: Color = color!(0xf5f3ed);
pub const RAIL: Color = color!(0x20312b);
pub const PANEL: Color = color!(0xfffefa);
pub const FIELD: Color = color!(0xfaf9f4);
pub const BORDER: Color = color!(0xdadbd1);
pub const TEXT: Color = color!(0x202c27);
pub const MUTED: Color = color!(0x59645b);
pub const GREEN: Color = color!(0x245d4e);
pub const FOCUS: Color = color!(0x287c64);
pub const TINT: Color = color!(0xe4eee7);
pub const DANGER: Color = color!(0x9a3239);
const RAIL_TEXT: Color = color!(0xf2f2e7);
const RAIL_MUTED: Color = color!(0xbacdc1);
const ROW_HEIGHT: f32 = 49.0;
const SIZE_WIDTH: u32 = 74;
const DATE_WIDTH: u32 = 144;
const LOCAL_ACTIONS_WIDTH: u32 = 143;

pub const SANS: Font = Font::with_name("Barlow");
pub const SEMIBOLD: Font = Font {
    weight: font::Weight::Semibold,
    ..SANS
};
pub const CODE: Font = Font::with_name("IBM Plex Mono");

pub fn theme(_: &App) -> Theme {
    Theme::custom(
        "TI-ReSpire",
        theme::Palette {
            background: BG,
            text: TEXT,
            primary: GREEN,
            success: GREEN,
            warning: color!(0x905e22),
            danger: DANGER,
        },
    )
}

pub fn view(app: &App) -> Element<'_, Message> {
    let area = match app.page {
        Page::Local => local(app),
        Page::Device => device(app),
        Page::Editor => crate::ui_editor::document(app),
        Page::Calculator => crate::ui_calculator::view(app),
        Page::Drafts => drafts(app),
    };
    let main = row![
        rail(app),
        column![area, status(app)]
            .width(Length::Fill)
            .height(Length::Fill)
    ];
    let base = container(main).style(|_| container::background(BG));
    match app.modal.as_ref() {
        Some(modal) => stack![base, opaque(dialog(modal))].into(),
        None => base.into(),
    }
}

fn rail(app: &App) -> Element<'_, Message> {
    let tabs = [
        (Page::Local, "Lokale Bibliothek", Icon::Folder),
        (Page::Device, "Gerätebibliothek", Icon::Device),
        (Page::Drafts, "Entwürfe", Icon::Document),
        (Page::Calculator, "Rechneransicht", Icon::Calculator),
    ];
    let logo = row![
        icon::draw(Icon::Mark, 34.0, RAIL),
        text("TI-ReSpire").font(SEMIBOLD).size(23).color(RAIL_TEXT),
    ]
    .align_y(Alignment::Center)
    .spacing(10)
    .padding([0, 4]);
    let mut list = column![logo, Space::new().height(25)].width(Length::Fill);
    for (page, label, icon) in tabs {
        if page == Page::Calculator {
            list = list.push(container(divider(RAIL_MUTED.scale_alpha(0.25))).padding([10, 7]));
        }
        list = list.push(rail_button(
            label,
            icon,
            Message::Page(page),
            app.page == page,
        ));
    }
    if let Some(editor) = &app.editor {
        let label = if editor.dirty {
            format!("{}.tns  *", editor.name)
        } else {
            format!("{}.tns", editor.name)
        };
        list = list.push(Space::new().height(12)).push(rail_button(
            label,
            Icon::Document,
            Message::Page(Page::Editor),
            app.page == Page::Editor,
        ));
    }
    let (usb, indicator) = if app.usb_busy {
        ("USB aktiv", color!(0xf3c36f))
    } else if app.devices.is_empty() {
        ("Kein USB-Gerät", color!(0x879a90))
    } else {
        ("CX II verbunden", color!(0x9ed4b2))
    };
    list = list
        .push(Space::new().height(Length::Fill))
        .push(rail_button(
            "Datei öffnen …",
            Icon::Folder,
            Message::Files(File::ChooseOpen),
            false,
        ))
        .push(
            button(text("+  Neues Dokument").font(SEMIBOLD).size(14))
                .width(Length::Fill)
                .padding([10, 12])
                .on_press(Message::New)
                .style(|_, status| {
                    let fill = if status == button::Status::Active {
                        color!(0xdce9dd)
                    } else {
                        color!(0xf1f6ed)
                    };
                    button::Style {
                        background: Some(fill.into()),
                        text_color: RAIL,
                        border: Border::default().rounded(6),
                        ..Default::default()
                    }
                }),
        )
        .push(
            container(
                row![
                    container(Space::new().width(7).height(7)).style(move |_| {
                        container::background(indicator).border(Border::default().rounded(4))
                    }),
                    text(usb).size(13).color(RAIL_MUTED),
                ]
                .align_y(Alignment::Center)
                .spacing(8),
            )
            .padding([10, 6]),
        );
    let version = text(format!("v{}", updates::VERSION))
        .size(12)
        .color(RAIL_MUTED);
    let mut footer = column![version].spacing(3);
    if let Some(release) = &app.new_release {
        footer = footer.push(iced::widget::tooltip(
            button(text("Neue Version verfügbar").font(SEMIBOLD).size(13))
                .padding(0)
                .on_press(Message::OpenReleases)
                .style(|_, status| button::Style {
                    text_color: if status == button::Status::Hovered {
                        RAIL_TEXT
                    } else {
                        color!(0x9ed4b2)
                    },
                    ..Default::default()
                }),
            container(text(release).size(13))
                .padding(6)
                .style(|_| container::background(PANEL)),
            iced::widget::tooltip::Position::Top,
        ));
    }
    container(list.push(container(footer).padding([4, 6])).spacing(4))
        .style(|_| container::background(RAIL))
        .padding([23, 12])
        .width(188)
        .height(Length::Fill)
        .into()
}

fn rail_button(
    label: impl Into<String>,
    icon: Icon,
    message: Message,
    active: bool,
) -> Element<'static, Message> {
    let body = row![
        icon::draw(icon, 17.0, if active { RAIL_TEXT } else { RAIL_MUTED }),
        container(
            text(label.into())
                .font(if active { SEMIBOLD } else { SANS })
                .size(15)
                .wrapping(iced::widget::text::Wrapping::None)
        )
        .clip(true),
    ]
    .align_y(Alignment::Center)
    .spacing(9);
    button(body)
        .on_press(message)
        .width(Length::Fill)
        .padding([9, 10])
        .style(move |_, status| button::Style {
            background: match (active, status) {
                (true, _) => Some(color!(0x3a5348).into()),
                (_, button::Status::Hovered | button::Status::Pressed) => {
                    Some(color!(0x30443b).into())
                }
                _ => None,
            },
            text_color: if active { RAIL_TEXT } else { RAIL_MUTED },
            border: Border::default().rounded(6),
            ..Default::default()
        })
        .into()
}

fn status(app: &App) -> Element<'_, Message> {
    let content = if let Some(notice) = &app.notice {
        row![
            text(&notice.text)
                .size(13)
                .color(if notice.error { DANGER } else { GREEN })
                .width(Length::Fill),
            quiet_action("Schließen", Message::Dismiss),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
    } else if app.file_busy {
        row![text("Datei wird verarbeitet …").size(13).color(MUTED)]
    } else {
        return Space::new().height(0).into();
    };
    container(column![divider(BORDER), content.padding([6, 25])])
        .style(|_| container::background(PANEL))
        .width(Length::Fill)
        .into()
}

pub fn heading(title: impl Into<String>, subtitle: impl Into<String>) -> Element<'static, Message> {
    let subtitle = subtitle.into();
    let mut labels = column![text(title.into()).font(SEMIBOLD).size(36).line_height(1.05)];
    if !subtitle.is_empty() {
        labels = labels.push(text(subtitle).size(15).color(MUTED));
    }
    labels.spacing(7).width(Length::Fill).into()
}

fn local(app: &App) -> Element<'_, Message> {
    let Some((library, folder)) = app.library.as_ref().zip(app.folder.as_ref()) else {
        return content(column![
            heading("Lokale Bibliothek", ""),
            empty(
                Icon::Folder,
                "Öffne deine TNS-Sammlung",
                "Wähle den Ordner, in dem deine Taschenrechner-Dokumente liegen.",
                Some(action(
                    "Ordner wählen …",
                    Message::Files(File::ChooseLibrary),
                    true
                )),
            ),
        ]);
    };
    let root = library.root();
    let root_name = root
        .file_name()
        .unwrap_or(root.as_os_str())
        .to_string_lossy();
    let relative = folder.strip_prefix(root).unwrap_or(folder);
    let tools = row![
        action("+ Ordner", Message::Files(File::NewFolder), false),
        action("Importieren …", Message::Files(File::Import), true),
    ]
    .spacing(8);
    let location = if relative.as_os_str().is_empty() {
        row![text(root_name).font(SEMIBOLD).size(15)]
    } else {
        row![
            quiet_action(root_name, Message::Files(File::Folder(root.to_owned()))),
            text("›").size(17).color(MUTED),
            text(relative.display().to_string()).font(SEMIBOLD).size(15),
        ]
    };
    let nav = row![
        icon::draw(Icon::Folder, 18.0, GREEN),
        container(location.align_y(Alignment::Center).spacing(8))
            .width(Length::Fill)
            .clip(true),
        quiet_action("Ordner wechseln …", Message::Files(File::ChooseLibrary)),
        search(app),
    ]
    .extend(
        folder
            .parent()
            .filter(|_| folder != root)
            .map(|parent| action("↑", Message::Files(File::Folder(parent.to_owned())), false)),
    )
    .spacing(10)
    .align_y(Alignment::Center);
    let list = table(
        app,
        app.local_files.len(),
        "Geändert",
        LOCAL_ACTIONS_WIDTH,
        |index| {
            let entry = app.local_files.get(index);
            let open = if entry.folder {
                File::Folder(entry.path.clone())
            } else {
                File::OpenLocal(entry.path.clone())
            };
            let row = row![
                row_name(&entry.name, entry.folder, open),
                text(if entry.folder {
                    "Ordner".into()
                } else {
                    size(entry.size)
                })
                .size(14)
                .color(MUTED)
                .width(SIZE_WIDTH),
                text(entry.modified.map_or_else(|| "—".into(), date))
                    .size(14)
                    .color(MUTED)
                    .width(DATE_WIDTH),
                row![quiet_action(
                    "Ordnen",
                    Message::Files(File::Move(entry.clone()))
                )]
                .extend((!entry.folder).then(|| quiet_action(
                    "Export",
                    Message::Files(File::Export(entry.path.clone())),
                )))
                .width(LOCAL_ACTIONS_WIDTH)
                .spacing(2)
            ];
            row_surface(row)
        },
    );
    content(column![
        row![heading("Lokale Bibliothek", ""), tools]
            .align_y(Alignment::Center)
            .spacing(12),
        nav,
        list,
    ])
}

fn device(app: &App) -> Element<'_, Message> {
    let info = app
        .device_info
        .as_ref()
        .map(|info| {
            format!(
                "{}, TI-OS {}, {} frei",
                info.model,
                info.os,
                size(info.storage_free)
            )
        })
        .unwrap_or_default();
    let refresh = if app.devices.is_empty() {
        File::RefreshDevices
    } else {
        File::Refresh
    };
    let mut header_row = row![
        heading("Gerätebibliothek", info),
        action("Aktualisieren", Message::Files(refresh), false),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if app.device().is_none() {
        return content(column![
            header_row,
            empty(
                Icon::Device,
                "Schließe deinen CX II an",
                "Sobald der Taschenrechner per USB verbunden ist, kannst du seine Dateien und MyLib öffnen.",
                None,
            ),
        ]);
    }
    if !app.usb_busy {
        header_row = header_row.push(action("+ Ordner", Message::Files(File::NewFolder), false));
    }
    let mut choices = Row::new().spacing(6);
    if app.devices.len() > 1 {
        for (index, device) in app.devices.iter().enumerate() {
            choices = choices.push(action(
                format!("{} · {}", device.label(), index + 1),
                Message::SelectDeviceIndex(index),
                app.selected_device == Some(device.id()),
            ));
        }
    }
    let mut nav = row![
        icon::draw(Icon::Device, 18.0, GREEN),
        container(text(app.device_folder.to_string()).font(SEMIBOLD).size(15))
            .width(Length::Fill)
            .clip(true),
        action(
            "MyLib",
            Message::Files(File::DeviceFolder(ti_usb::DevicePath::library())),
            false
        ),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    if app.device_folder != ti_usb::DevicePath::root() {
        nav = nav.push(action(
            "↑ Übergeordnet",
            Message::Files(File::DeviceFolder(app.device_folder.parent())),
            false,
        ));
    }
    nav = nav.push(search(app));
    let list = table(
        app,
        app.device_files.len(),
        "Zuletzt übertragen",
        0,
        |index| {
            let entry = app.device_files.get(index);
            let open = if entry.folder {
                File::DeviceFolder(entry.path.clone())
            } else {
                File::OpenRemote(entry.path.clone())
            };
            row_surface(row![
                row_name(entry.path.name(), entry.folder, open),
                text(if entry.folder {
                    "Ordner".into()
                } else {
                    size(u64::from(entry.size))
                })
                .size(14)
                .color(MUTED)
                .width(SIZE_WIDTH),
                text(
                    app.transferred
                        .get(&entry.path)
                        .copied()
                        .map_or_else(|| "—".into(), date)
                )
                .size(14)
                .color(MUTED)
                .width(DATE_WIDTH),
            ])
        },
    );
    content(column![header_row].push(choices).push(nav).push(list))
}

fn search(app: &App) -> Element<'_, Message> {
    row![
        icon::draw(Icon::Search, 16.0, MUTED),
        input("Dateien filtern …", &app.search)
            .on_input(Message::Search)
            .width(166),
    ]
    .align_y(Alignment::Center)
    .spacing(6)
    .into()
}

fn table<'a>(
    app: &App,
    total: usize,
    date_header: &'static str,
    action_width: u32,
    mut view_row: impl FnMut(usize) -> Element<'a, Message>,
) -> Element<'a, Message> {
    let start = app.list_offset.saturating_sub(3).min(total);
    let end = (app.list_offset + app.list_count + 5).min(total);
    let end = end.max(start);
    let mut list = Column::new().width(Length::Fill).clip(true);
    list = list.push(Space::new().height(start as f32 * ROW_HEIGHT));
    for index in start..end {
        list = list.push(view_row(index));
    }
    list = list.push(Space::new().height((total - end) as f32 * ROW_HEIGHT));
    let rows: Element<'_, Message> = if total == 0 {
        let label = if app.page == Page::Local && app.local_scanning {
            "Ordner wird gelesen …"
        } else if app.page == Page::Device && app.usb_busy {
            "Geräteordner wird gelesen …"
        } else if app.search.is_empty() {
            "Dieser Ordner ist leer"
        } else {
            "Keine passenden Dateien"
        };
        container(text(label).size(15).color(MUTED))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    } else {
        scrollable(list)
            .id(LIST_ID)
            .width(Length::Fill)
            .height(Length::Fill)
            .on_scroll(|viewport| {
                Message::Scroll(
                    (viewport.absolute_offset().y / ROW_HEIGHT).floor() as usize,
                    (viewport.bounds().height / ROW_HEIGHT).ceil() as usize,
                )
            })
            .into()
    };
    let column_title = |label| text(label).font(SEMIBOLD).size(13).color(MUTED);
    let header = row![
        column_title("Name").width(Length::Fill),
        column_title("Größe").width(SIZE_WIDTH),
        column_title(date_header).width(DATE_WIDTH),
    ]
    .extend((action_width > 0).then(|| Space::new().width(action_width).into()))
    .spacing(10)
    .padding([11, 16]);
    let count = if total == 1 {
        "1 Eintrag".to_owned()
    } else {
        format!("{total} Einträge")
    };
    let footer = container(text(count).size(13).color(MUTED))
        .padding([9, 16])
        .width(Length::Fill);
    panel(
        column![header, divider(BORDER), rows, divider(BORDER), footer],
        PANEL,
        8,
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .clip(true)
    .into()
}

fn row_surface(row: Row<'_, Message>) -> Element<'_, Message> {
    let body = container(row.align_y(Alignment::Center).spacing(10))
        .padding([0, 16])
        .center_y(Length::Fill)
        .width(Length::Fill);
    container(column![body, divider(BORDER.scale_alpha(0.65))])
        .width(Length::Fill)
        .height(ROW_HEIGHT)
        .into()
}

fn row_name(name: &str, folder: bool, action: File) -> Element<'static, Message> {
    let icon = if folder { Icon::Folder } else { Icon::Document };
    button(
        row![
            icon::draw(icon, 19.0, GREEN),
            text(name.to_owned())
                .font(SEMIBOLD)
                .size(15)
                .wrapping(iced::widget::text::Wrapping::None),
        ]
        .align_y(Alignment::Center)
        .spacing(8),
    )
    .width(Length::Fill)
    .clip(true)
    .padding([7, 5])
    .on_press(Message::Files(action))
    .style(|_, status| button_style(Tone::Quiet, status))
    .into()
}

fn drafts(app: &App) -> Element<'_, Message> {
    let body = if app.recovered.is_empty() {
        empty(
            Icon::Document,
            "Keine Entwürfe",
            "Hier findest du Änderungen, die du noch nicht als TNS gespeichert hast.",
            None,
        )
    } else {
        let rows = Column::with_children(app.recovered.iter().map(|draft| {
            row_surface(row![
                row_name(
                    &format!("{}.tns", draft.name),
                    false,
                    File::Draft(draft.id.clone())
                ),
                quiet_action(
                    "Wiederherstellen",
                    Message::Files(File::Draft(draft.id.clone()))
                ),
            ])
        }));
        panel(scrollable(rows).height(Length::Fill), PANEL, 8)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    };
    content(column![heading("Entwürfe", ""), body])
}

fn empty(
    icon: Icon,
    title: &'static str,
    description: &'static str,
    action: Option<Element<'static, Message>>,
) -> Element<'static, Message> {
    let body = column![
        container(icon::draw(icon, 32.0, GREEN))
            .padding(14)
            .style(|_| container::background(TINT).border(Border::default().rounded(11))),
        text(title).font(SEMIBOLD).size(26),
        text(description)
            .color(MUTED)
            .size(16)
            .align_x(Alignment::Center)
            .width(370),
    ]
    .extend(action.map(|action| container(action).padding([6, 0]).into()))
    .spacing(12)
    .align_x(Alignment::Center);
    panel(
        container(body)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
        PANEL,
        8,
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn dialog(modal: &Modal) -> Element<'_, Message> {
    let (heading, label, name, submit) = match modal {
        Modal::Folder { name } | Modal::DeviceFolder { name } => {
            ("Ordner anlegen", "Ordnername", name, "Anlegen")
        }
        Modal::Move { source, name, .. } if source.folder => (
            "Ordner verschieben oder umbenennen",
            "Ordnername",
            name,
            "Übernehmen",
        ),
        Modal::Move { name, .. } => (
            "Datei verschieben oder umbenennen",
            "Dateiname",
            name,
            "Übernehmen",
        ),
        Modal::Transfer { name, .. } => (
            "Auf Taschenrechner übertragen",
            "Dateiname",
            name,
            "Übertragen",
        ),
    };
    let mut fields = column![
        text(heading).font(SEMIBOLD).size(25),
        text(label).font(SEMIBOLD).size(13).color(MUTED),
        input(label, name)
            .on_input(|value| Message::Files(File::EditName(value)))
            .on_submit(Message::Files(File::Confirm)),
    ]
    .spacing(10);
    match modal {
        Modal::Move { destination, .. } => {
            fields = fields
                .push(
                    text(destination.display().to_string())
                        .size(13)
                        .color(MUTED),
                )
                .push(action(
                    "Zielordner wählen",
                    Message::Files(File::ChooseDestination),
                    false,
                ));
        }
        Modal::Transfer {
            folder, replace, ..
        } => {
            fields = fields
                .push(text("Geräteordner").size(13).color(MUTED))
                .push(
                    input("/MyLib", folder)
                        .on_input(|value| Message::Files(File::EditDeviceFolder(value))),
                )
                .push(
                    checkbox(*replace)
                        .label("Vorhandene Datei ausdrücklich ersetzen")
                        .size(15)
                        .on_toggle(|value| Message::Files(File::Replace(value))),
                );
        }
        _ => {}
    }
    fields = fields.push(
        row![
            Space::new().width(Length::Fill),
            action("Abbrechen", Message::Files(File::CloseModal), false),
            action(submit, Message::Files(File::Confirm), true),
        ]
        .spacing(8)
        .padding([8, 0]),
    );
    let dialog = panel(fields.padding(21), PANEL, 12).width(420);
    container(dialog)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .style(|_| container::background(RAIL.scale_alpha(0.46)))
        .into()
}

pub fn content(column: Column<'_, Message>) -> Element<'_, Message> {
    container(column.spacing(18).width(Length::Fill).height(Length::Fill))
        .padding([24, 25])
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

pub fn panel<'a>(
    content: impl Into<Element<'a, Message>>,
    color: Color,
    radius: u16,
) -> container::Container<'a, Message> {
    container(content).style(move |_| container::Style {
        background: Some(color.into()),
        border: Border {
            width: 1.0,
            color: BORDER,
            radius: f32::from(radius).into(),
        },
        ..Default::default()
    })
}

pub fn divider(color: Color) -> Element<'static, Message> {
    container(Space::new().width(Length::Fill).height(1))
        .style(move |_| container::background(color))
        .into()
}

pub fn input<'a>(placeholder: &str, value: &str) -> text_input::TextInput<'a, Message> {
    text_input(placeholder, value)
        .font(SANS)
        .padding([8, 10])
        .size(15)
        .style(|_, status| text_input::Style {
            background: PANEL.into(),
            border: Border::default().width(1).rounded(5).color(match status {
                text_input::Status::Focused { .. } => FOCUS,
                text_input::Status::Hovered => color!(0xa2ada0),
                _ => BORDER,
            }),
            icon: MUTED,
            placeholder: MUTED,
            value: TEXT,
            selection: color!(0xbdd7c8),
        })
}

pub fn action(
    label: impl Into<String>,
    message: Message,
    primary: bool,
) -> Element<'static, Message> {
    action_if(label, Some(message), primary)
}

pub fn action_if(
    label: impl Into<String>,
    message: Option<Message>,
    primary: bool,
) -> Element<'static, Message> {
    let tone = if primary {
        Tone::Primary
    } else {
        Tone::Secondary
    };
    button(text(label.into()).font(SEMIBOLD).size(14))
        .padding([8, 12])
        .on_press_maybe(message)
        .style(move |_, status| button_style(tone, status))
        .into()
}

pub fn quiet_action(label: impl Into<String>, message: Message) -> Element<'static, Message> {
    button(text(label.into()).font(SEMIBOLD).size(14))
        .padding([6, 9])
        .on_press(message)
        .style(|_, status| button_style(Tone::Quiet, status))
        .into()
}

#[derive(Clone, Copy)]
pub enum Tone {
    Primary,
    Secondary,
    Selected,
    Quiet,
}

pub fn button_style(tone: Tone, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let disabled = matches!(status, button::Status::Disabled);
    let (background, text_color, edge) = match tone {
        Tone::Primary => (if hovered { color!(0x184b3d) } else { GREEN }, PANEL, GREEN),
        Tone::Secondary => (if hovered { FIELD } else { PANEL }, TEXT, BORDER),
        Tone::Selected => (TINT, GREEN, color!(0xbdd0c2)),
        Tone::Quiet => (
            if hovered { TINT } else { Color::TRANSPARENT },
            if hovered { GREEN } else { TEXT },
            Color::TRANSPARENT,
        ),
    };
    button::Style {
        background: Some(if disabled { FIELD } else { background }.into()),
        text_color: if disabled {
            MUTED.scale_alpha(0.69)
        } else {
            text_color
        },
        border: Border {
            color: if disabled { BORDER } else { edge },
            width: f32::from(!matches!(tone, Tone::Quiet)),
            radius: 5.0.into(),
        },
        ..Default::default()
    }
}

fn size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn date(time: SystemTime) -> String {
    DateTime::<Local>::from(time)
        .format("%d.%m.%Y %H:%M")
        .to_string()
}
