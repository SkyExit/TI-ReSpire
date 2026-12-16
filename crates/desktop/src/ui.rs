use std::{borrow::Borrow, fmt::Display, time::Instant};

use iced::advanced::text::{Paragraph as _, Renderer as _, Text as AdvText};
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, layout, mouse, overlay, renderer};
use iced::widget::{
    Column, Row, Space, button, checkbox, column, container, mouse_area, opaque, pick_list, row,
    scrollable, stack, text, text_input, tooltip,
};
use iced::{
    Alignment, Border, Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Renderer,
    Shadow, Size, Theme, Vector, alignment, color, font, theme,
};
use ti_library::{NumberDisplay, NumberNotation};

use crate::app::{App, LIST_ID, Message, Page};
use crate::editor::display_path;
use crate::files::{FileAction as File, Modal};
use crate::i18n::{Language, Strings};
use crate::icon::{self, Icon};
use crate::live::{self, LiveStatus, ScanRun};
use crate::{math, perf, updates};

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color,
    pub rail: Color,
    pub rail_hover: Color,
    pub rail_active: Color,
    pub rail_text: Color,
    pub rail_muted: Color,
    pub rail_primary_bg: Color,
    pub rail_primary_hover: Color,
    pub rail_primary_text: Color,
    pub panel: Color,
    pub field: Color,
    pub gutter: Color,
    pub border: Color,
    pub border_hover: Color,
    pub tree_guide: Color,
    pub text: Color,
    pub muted: Color,
    pub green: Color,
    pub green_hover: Color,
    pub on_primary: Color,
    pub focus: Color,
    pub tint: Color,
    pub tint_border: Color,
    pub selection: Color,
    pub warning: Color,
    pub danger: Color,
    pub danger_line_bg: Color,
    pub danger_gutter_bg: Color,
    pub danger_accent: Color,
    pub cursor_line_bg: Color,
    pub backdrop: Color,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: color!(0x141a18),
            rail: color!(0x0e1412),
            rail_hover: color!(0x1a2621),
            rail_active: color!(0x24362f),
            rail_text: color!(0xeaf1ec),
            rail_muted: color!(0x8fa398),
            rail_primary_bg: color!(0x2a4f41),
            rail_primary_hover: color!(0x356251),
            rail_primary_text: color!(0xeaf4ee),
            panel: color!(0x1b2320),
            field: color!(0x161d1a),
            gutter: color!(0x121816),
            border: color!(0x2e3b35),
            border_hover: color!(0x465b52),
            tree_guide: color!(0x42564e),
            text: color!(0xe6ece8),
            muted: color!(0x93a39a),
            green: color!(0x4cb893),
            green_hover: color!(0x3da581),
            on_primary: color!(0x0f1915),
            focus: color!(0x58c7a0),
            tint: color!(0x20352d),
            tint_border: color!(0x34594a),
            selection: color!(0x2d5446),
            warning: color!(0xe5a84b),
            danger: color!(0xf2747d),
            danger_line_bg: Color::from_rgba8(240, 72, 86, 0.24),
            danger_gutter_bg: Color::from_rgba8(240, 72, 86, 0.40),
            danger_accent: color!(0xff5c6a),
            cursor_line_bg: Color::from_rgba8(76, 184, 147, 0.08),
            backdrop: Color::from_rgba8(6, 10, 8, 0.65),
        }
    } else {
        Palette {
            bg: color!(0xf5f3ed),
            rail: color!(0x20312b),
            rail_hover: color!(0x30443b),
            rail_active: color!(0x3a5348),
            rail_text: color!(0xf2f2e7),
            rail_muted: color!(0xbacdc1),
            rail_primary_bg: color!(0xf1f6ed),
            rail_primary_hover: color!(0xdce9dd),
            rail_primary_text: color!(0x20312b),
            panel: color!(0xfffefa),
            field: color!(0xfaf9f4),
            gutter: color!(0xf2f0e8),
            border: color!(0xdadbd1),
            border_hover: color!(0xa2ada0),
            tree_guide: color!(0xb4bdb2),
            text: color!(0x202c27),
            muted: color!(0x59645b),
            green: color!(0x245d4e),
            green_hover: color!(0x184b3d),
            on_primary: color!(0xfffefa),
            focus: color!(0x287c64),
            tint: color!(0xe4eee7),
            tint_border: color!(0xbdd0c2),
            selection: color!(0xbdd7c8),
            warning: color!(0x905e22),
            danger: color!(0x9a3239),
            danger_line_bg: Color::from_rgba8(215, 58, 73, 0.18),
            danger_gutter_bg: Color::from_rgba8(215, 58, 73, 0.30),
            danger_accent: color!(0xc82838),
            cursor_line_bg: Color::from_rgba8(36, 93, 78, 0.06),
            backdrop: Color::from_rgba8(32, 49, 43, 0.46),
        }
    }
}

const ROW_HEIGHT: f32 = 49.0;
const SIZE_WIDTH: u32 = 74;
const DATE_WIDTH: u32 = 144;
const LOCAL_ACTIONS_WIDTH: u32 = 143;
const VIRTUALIZE_THRESHOLD: usize = 160;
const SCROLL_CHUNK_ROWS: usize = 16;
const SCROLL_OVERSCAN_ROWS: usize = 24;

pub const SANS: Font = Font::with_name("Barlow");
pub const SEMIBOLD: Font = Font {
    weight: font::Weight::Semibold,
    ..SANS
};
pub const CODE: Font = Font::with_name("IBM Plex Mono");

pub fn theme(app: &App) -> Theme {
    let p = palette(app.dark_mode);
    Theme::custom(
        if app.dark_mode {
            "TI-ReSpire Dark"
        } else {
            "TI-ReSpire Light"
        },
        theme::Palette {
            background: p.bg,
            text: p.text,
            primary: p.green,
            success: p.green,
            warning: p.warning,
            danger: p.danger,
        },
    )
}

pub fn view(app: &App) -> Element<'_, Message> {
    let started = perf::enabled().then(Instant::now);
    let p = palette(app.dark_mode);
    let area = match app.page {
        Page::Local => local(app, p),
        Page::Device => device(app, p),
        Page::Editor => crate::ui_editor::document(app, p),
        Page::Calculator => crate::ui_calculator::view(app, p),
        Page::LiveCalculator => live_calculator(app, p),
        Page::Variables => crate::ui_calculator::variables_view(app, p),
    };
    let main = row![
        rail(app, p),
        column![area, status(app, p)]
            .width(Length::Fill)
            .height(Length::Fill)
    ];
    let base = container(main).style(move |_| container::background(p.bg));
    let output: Element<'_, Message> = match app.modal.as_ref() {
        Some(modal) => stack![base, opaque(dialog(app, modal, p))].into(),
        None => base.into(),
    };
    if let Some(started) = started {
        app.perf.record_view(started.elapsed());
    }
    output
}

fn settings_picker<'a, T: ToString + Clone + PartialEq + 'a>(
    options: impl Borrow<[T]> + 'a,
    selected: T,
    on_select: impl Fn(T) -> Message + 'a,
    p: Palette,
) -> Element<'a, Message> {
    pick_list(options, Some(selected), on_select)
        .text_size(14)
        .padding([5, 9])
        .width(165)
        .style(move |_, status| {
            let hovered = matches!(
                status,
                iced::widget::pick_list::Status::Hovered
                    | iced::widget::pick_list::Status::Opened { .. }
            );
            iced::widget::pick_list::Style {
                text_color: p.text,
                placeholder_color: p.muted,
                handle_color: p.muted,
                background: if hovered { p.tint } else { p.field }.into(),
                border: Border::default()
                    .color(if hovered { p.border_hover } else { p.border })
                    .width(1)
                    .rounded(5),
            }
        })
        .menu_style(move |_| iced::overlay::menu::Style {
            background: p.panel.into(),
            border: Border::default().color(p.border).width(1).rounded(5),
            text_color: p.text,
            selected_text_color: p.green,
            selected_background: p.tint.into(),
            shadow: Shadow::default(),
        })
        .into()
}

fn theme_toggle(dark: bool, lang: Language, p: Palette) -> Element<'static, Message> {
    let s = lang.strings();
    let label = text(if dark { s.dark } else { s.light })
        .font(SEMIBOLD)
        .size(12)
        .color(p.muted);
    let slider = Element::new(ThemeSlider { dark, palette: p });
    let control = mouse_area(
        row![label, slider]
            .spacing(8)
            .align_y(Alignment::Center)
            .padding([2, 4]),
    )
    .interaction(iced::mouse::Interaction::Pointer)
    .on_press(Message::ToggleTheme);
    tooltip(
        control,
        container(text(s.theme_tooltip).size(12).color(p.text))
            .padding([5, 8])
            .style(move |_| {
                container::background(p.panel)
                    .border(Border::default().color(p.border).width(1).rounded(5))
            }),
        tooltip::Position::Bottom,
    )
    .into()
}

struct ThemeSlider {
    dark: bool,
    palette: Palette,
}

impl Widget<Message, Theme, Renderer> for ThemeSlider {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(48.0), Length::Fixed(24.0))
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, 48.0, 24.0)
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
        let p = self.palette;
        let track_bg = if self.dark { p.tint } else { p.field };
        let track_border = if self.dark { p.tint_border } else { p.border };
        renderer.fill_quad(
            renderer::Quad {
                bounds,
                border: Border::default()
                    .color(track_border)
                    .width(1.0)
                    .rounded(12.0),
                ..Default::default()
            },
            track_bg,
        );

        let mut dot = |x: f32, y: f32, size: f32, color: Color| {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        x,
                        y,
                        width: size,
                        height: size,
                    },
                    border: Border::default().rounded(size * 0.5),
                    ..Default::default()
                },
                color,
            );
        };

        // Sun glyph on the left
        let sun_color = if self.dark { p.muted } else { color!(0xc88a1e) };
        let sun_cx = bounds.x + 12.0;
        let sun_cy = bounds.y + 12.0;
        dot(sun_cx - 3.0, sun_cy - 3.0, 6.0, sun_color);

        // Crescent moon glyph on the right
        let moon_color = if self.dark { color!(0xe8d99c) } else { p.muted };
        let moon_cx = bounds.x + bounds.width - 12.0;
        let moon_cy = bounds.y + 12.0;
        dot(moon_cx - 4.0, moon_cy - 4.0, 8.0, moon_color);
        dot(moon_cx - 1.5, moon_cy - 4.5, 6.5, track_bg);

        // Sliding knob
        let knob_size = 18.0;
        let knob_x = if self.dark {
            bounds.x + bounds.width - knob_size - 3.0
        } else {
            bounds.x + 3.0
        };
        let knob_y = bounds.y + (bounds.height - knob_size) * 0.5;
        renderer.fill_quad(
            renderer::Quad {
                bounds: Rectangle {
                    x: knob_x,
                    y: knob_y,
                    width: knob_size,
                    height: knob_size,
                },
                border: Border::default()
                    .color(if self.dark { p.green } else { p.border_hover })
                    .width(1.0)
                    .rounded(knob_size * 0.5),
                ..Default::default()
            },
            if self.dark { p.green } else { p.panel },
        );
    }
}

fn calculator_navigation(
    s: &Strings,
    device_connected: bool,
) -> impl Iterator<Item = (Page, Icon, &'static str)> {
    [
        Some((Page::Calculator, Icon::Calculator, s.calculator_view)),
        device_connected.then_some((Page::LiveCalculator, Icon::Device, s.live_calculator)),
        Some((Page::Variables, Icon::Variables, s.variables_and_functions)),
    ]
    .into_iter()
    .flatten()
}

fn rail(app: &App, p: Palette) -> Element<'_, Message> {
    let s = app.language.strings();
    let logo = row![
        icon::draw(Icon::Mark, 34.0, p.rail),
        text("TI-ReSpire").font(SEMIBOLD).size(23).color(p.rail_text),
    ]
    .align_y(Alignment::Center)
    .spacing(10)
    .padding([0, 4]);
    let rail_divider = || container(divider(p.rail_muted.scale_alpha(0.28))).padding([8, 7]);
    let mut list = column![logo, Space::new().height(25)]
        .width(Length::Fill)
        .push(rail_button(
            s.local_library,
            Icon::Folder,
            Message::Page(Page::Local),
            app.page == Page::Local,
            p,
        ))
        .push(rail_button(
            s.device_library,
            Icon::Device,
            Message::Page(Page::Device),
            app.page == Page::Device,
            p,
        ))
        .push(rail_divider())
        .extend(calculator_navigation(s, app.device().is_some()).map(|(page, icon, label)| {
            rail_button(label, icon, Message::Page(page), app.page == page, p)
        }))
        .push(rail_divider());

    if app.editors.is_empty() {
        list = list.push(Space::new().height(Length::Fill));
    } else {
        let mut docs = Column::new().spacing(3).width(Length::Fill);
        for (index, editor) in app.editors.iter().enumerate() {
            let active = app.page == Page::Editor && app.active_editor == Some(index);
            let close_color = if active { p.rail_text } else { p.rail_muted };
            let open_btn = button(
                row![
                    icon::draw(Icon::Document, 15.0, close_color),
                    clipped_text(
                        format!("{}.tns", editor.name),
                        if active { SEMIBOLD } else { SANS },
                        13.0,
                        None,
                        p,
                    ),
                ]
                .extend(editor.dirty.then(|| {
                    text("*")
                        .font(SEMIBOLD)
                        .size(14)
                        .color(color!(0xf3c36f))
                        .into()
                }))
                .align_y(Alignment::Center)
                .spacing(6),
            )
            .on_press(Message::Files(File::SelectEditor(index)))
            .width(Length::Fill)
            .padding([8, 7])
            .style(move |_, status| rail_item_style(active, status, p));

            let close_btn = button(icon::draw(Icon::Close, 12.0, close_color))
                .on_press(Message::Files(File::CloseEditor(index)))
                .padding([7, 5])
                .style(move |_, status| rail_item_style(false, status, p));

            docs = docs.push(
                row![open_btn, close_btn]
                    .spacing(2)
                    .align_y(Alignment::Center),
            );
        }
        list = list.push(
            scrollable(docs)
                .width(Length::Fill)
                .height(Length::Fill),
        );
    }

    let (usb, indicator) = if app.usb_busy {
        (s.usb_busy, color!(0xf3c36f))
    } else if app.devices.is_empty() {
        (s.no_usb_device, color!(0x879a90))
    } else {
        (s.cx_connected, color!(0x9ed4b2))
    };
    list = list
        .push(rail_button(
            s.open_file_ellipsis,
            Icon::Folder,
            Message::Files(File::ChooseOpen),
            false,
            p,
        ))
        .push(
            button(text(s.new_document_plus).font(SEMIBOLD).size(14))
                .width(Length::Fill)
                .padding([10, 12])
                .on_press(Message::New)
                .style(move |_, status| {
                    let fill = if status == button::Status::Active {
                        p.rail_primary_bg
                    } else {
                        p.rail_primary_hover
                    };
                    button::Style {
                        background: Some(fill.into()),
                        text_color: p.rail_primary_text,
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
                    text(usb).size(13).color(p.rail_muted),
                ]
                .align_y(Alignment::Center)
                .spacing(8),
            )
            .padding([10, 6]),
        );
    let version = text(format!("v{}", updates::VERSION))
        .size(12)
        .color(p.rail_muted);
    let mcp_dot = if app.bridge_active {
        color!(0x9ed4b2)
    } else {
        color!(0x879a90)
    };
    let mcp = button(
        row![
            container(Space::new().width(6).height(6)).style(move |_| {
                container::background(mcp_dot).border(Border::default().rounded(3))
            }),
            text(s.mcp_connector).size(12).color(p.rail_muted),
        ]
        .align_y(Alignment::Center)
        .spacing(6),
    )
    .padding([2, 0])
    .on_press(Message::OpenMcpModal)
    .style(move |_, status| button::Style {
        text_color: if status == button::Status::Hovered {
            p.rail_text
        } else {
            p.rail_muted
        },
        ..Default::default()
    });
    let update = app.new_release.as_ref().map(|release| {
        tooltip(
            button(text(s.update).font(SEMIBOLD).size(12))
                .padding([2, 6])
                .on_press(Message::OpenUpdateModal)
                .style(move |_, status| button::Style {
                    background: Some(
                        if status == button::Status::Hovered {
                            color!(0x244d97)
                        } else {
                            color!(0x1e3d74)
                        }
                        .into(),
                    ),
                    text_color: color!(0xf0f6ff),
                    border: Border::default().rounded(5),
                    ..Default::default()
                }),
            container(
                text(app.language.update_available(&release.tag))
                    .size(13)
                    .color(p.text),
            )
                .padding(6)
                .style(move |_| {
                    container::background(p.panel)
                        .border(Border::default().color(p.border).width(1).rounded(5))
                }),
            tooltip::Position::Top,
        )
    });
    let gear = tooltip(
        button(icon::draw(Icon::Settings, 20.0, p.rail_text))
            .padding(5)
            .on_press(Message::OpenSettings)
            .style(move |_, status| rail_item_style(false, status, p)),
        container(text(s.settings).size(13).color(p.text))
            .padding([4, 8])
            .style(move |_| {
                container::background(p.panel)
                    .border(Border::default().color(p.border).width(1).rounded(5))
            }),
        tooltip::Position::Top,
    );
    let footer = row![
        column![
            row![version]
                .extend(update.map(Element::from))
                .spacing(8)
                .align_y(Alignment::Center),
            mcp
        ]
        .spacing(3)
        .width(Length::Fill),
        gear,
    ]
    .align_y(Alignment::Center)
    .spacing(6);
    container(list.push(container(footer).padding([4, 6])).spacing(4))
        .style(move |_| container::background(p.rail))
        .padding([23, 12])
        .width(236)
        .height(Length::Fill)
        .into()
}

fn rail_item_style(active: bool, status: button::Status, p: Palette) -> button::Style {
    button::Style {
        background: match (active, status) {
            (true, _) => Some(p.rail_active.into()),
            (_, button::Status::Hovered | button::Status::Pressed) => Some(p.rail_hover.into()),
            _ => None,
        },
        text_color: if active { p.rail_text } else { p.rail_muted },
        border: Border::default().rounded(6),
        ..Default::default()
    }
}

fn rail_button(
    label: impl Into<String>,
    icon: Icon,
    message: Message,
    active: bool,
    p: Palette,
) -> Element<'static, Message> {
    let body = row![
        icon::draw(
            icon,
            17.0,
            if active { p.rail_text } else { p.rail_muted },
        ),
        container(
            text(label.into())
                .font(if active { SEMIBOLD } else { SANS })
                .size(14)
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
        .style(move |_, status| rail_item_style(active, status, p))
        .into()
}

fn status(app: &App, p: Palette) -> Element<'_, Message> {
    let s = app.language.strings();
    let content = if let Some(notice) = &app.notice {
        row![
            text(&notice.text)
                .size(13)
                .color(if notice.error { p.danger } else { p.green })
                .width(Length::Fill),
            quiet_action(s.close, Message::Dismiss, p),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
    } else if app.file_busy {
        row![text(s.processing_file).size(13).color(p.muted)]
    } else {
        return Space::new().height(0).into();
    };
    container(column![divider(p.border), content.padding([6, 25])])
        .style(move |_| container::background(p.panel))
        .width(Length::Fill)
        .into()
}

pub fn heading(
    title: impl Into<String>,
    subtitle: impl Into<String>,
    p: Palette,
) -> Element<'static, Message> {
    let subtitle = subtitle.into();
    let mut labels = column![
        text(title.into())
            .font(SEMIBOLD)
            .size(36)
            .line_height(1.2)
            .color(p.text)
    ];
    if !subtitle.is_empty() {
        labels = labels.push(text(subtitle).size(15).color(p.muted));
    }
    labels.spacing(7).width(Length::Fill).into()
}

fn local(app: &App, p: Palette) -> Element<'_, Message> {
    let s = app.language.strings();
    let Some((library, folder)) = app.library.as_ref().zip(app.folder.as_ref()) else {
        return content(column![
            heading(s.local_library, "", p),
            empty(
                Icon::Folder,
                s.open_collection_title,
                s.open_collection_desc,
                Some(action(
                    s.choose_folder_ellipsis,
                    Message::Files(File::ChooseLibrary),
                    true,
                    p,
                )),
                p,
            ),
        ]);
    };
    let root = library.root();
    let full_folder_path = display_path(folder);
    let full_root_path = display_path(root);
    let relative = folder.strip_prefix(root).unwrap_or(folder);
    let tools = row![
        action(s.new_folder_btn, Message::Files(File::NewFolder), false, p),
        action(s.import_ellipsis, Message::Files(File::Import), true, p),
    ]
    .spacing(8);
    let location: Element<'_, Message> = if relative.as_os_str().is_empty() {
        clipped_text(full_root_path, SEMIBOLD, 15.0, Some(p.text), p).into()
    } else {
        row![
            quiet_action(full_root_path, Message::Files(File::Folder(root.to_owned())), p),
            text("›").size(16).color(p.muted),
            clipped_text(display_path(relative), SEMIBOLD, 15.0, Some(p.text), p)
                .into_with_tooltip(full_folder_path),
        ]
        .align_y(Alignment::Center)
        .spacing(6)
        .width(Length::Fill)
        .into()
    };
    let location_bar = container(location).width(Length::Fill);
    let nav = row![
        icon::draw(Icon::Folder, 18.0, p.green),
        location_bar,
        quiet_action(s.change_folder_ellipsis, Message::Files(File::ChooseLibrary), p),
        search(app, p),
    ]
    .extend(
        folder
            .parent()
            .filter(|_| folder != root)
            .map(|parent| {
                icon_action(
                    Icon::ArrowUp,
                    Message::Files(File::Folder(parent.to_owned())),
                    p,
                )
            }),
    )
    .spacing(10)
    .align_y(Alignment::Center);
    let list = table(
        app,
        p,
        app.local_files.len(),
        s.modified_col,
        LOCAL_ACTIONS_WIDTH,
        |index| {
            let row_data = app.local_files.get(index);
            let entry = &row_data.entry;
            let open = if entry.folder {
                File::Folder(entry.path.clone())
            } else {
                File::OpenLocal(entry.path.clone())
            };
            let size_label = if entry.folder {
                s.folder
            } else {
                row_data.size_label.as_str()
            };
            let row = row![
                row_name(&entry.name, entry.folder, open, p),
                text(size_label)
                    .size(14)
                    .color(p.muted)
                    .width(SIZE_WIDTH),
                text(row_data.date_label.as_str())
                    .size(14)
                    .color(p.muted)
                    .width(DATE_WIDTH),
                row![quiet_action(
                    s.organize_action,
                    Message::Files(File::Move(entry.clone())),
                    p,
                )]
                .extend((!entry.folder).then(|| {
                    quiet_action(
                        s.export_action,
                        Message::Files(File::Export(entry.path.clone())),
                        p,
                    )
                }))
                .width(LOCAL_ACTIONS_WIDTH)
                .spacing(2)
            ];
            row_surface(row, p)
        },
    );
    content(column![
        row![heading(s.local_library, "", p), tools]
            .align_y(Alignment::Center)
            .spacing(12),
        nav,
        list,
    ])
}

fn live_calculator(app: &App, p: Palette) -> Element<'_, Message> {
    let s = app.language.strings();
    let Some(device) = app.device() else {
        return content(column![
            heading(s.live_calculator, "", p),
            empty(Icon::Device, s.connect_cx_title, s.connect_cx_desc, None, p),
        ]);
    };
    let label = match &app.device_info {
        Some(info) => format!("{} · TI-OS {}", info.model, info.os),
        None => device.label().to_owned(),
    };
    let (status_label, status_color) = match &app.live.status {
        LiveStatus::Idle => (s.live_status_idle, p.muted),
        LiveStatus::Connecting => (s.live_connecting, p.focus),
        LiveStatus::Synced => (s.live_status_synced, p.green),
        LiveStatus::Streaming(ti_usb::LiveTransport::Presentation) => {
            (s.live_transport_presenter, p.green)
        }
        LiveStatus::Streaming(ti_usb::LiveTransport::ScreenRle) => {
            (s.live_transport_rle, p.green)
        }
        LiveStatus::MissingDocument => (s.live_status_missing, p.warning),
        LiveStatus::PausedForUsb => (s.live_paused_usb, p.warning),
        LiveStatus::Error(_) => (s.live_status_error, p.danger),
    };
    let display_toggle_btn = action(
        if app.live.show_display {
            s.live_hide_display
        } else {
            s.live_show_display
        },
        Message::Live(live::Action::ToggleDisplay),
        false,
        p,
    );
    let toggle_btn = if app.live.active {
        action(s.live_stop, Message::Live(live::Action::Stop), false, p)
    } else {
        action(s.live_start, Message::Live(live::Action::Start), true, p)
    };
    let status_badge = container(text(status_label).font(SEMIBOLD).size(12).color(status_color))
        .padding([4, 10])
        .style(move |_| {
            container::background(p.panel)
                .border(Border::default().color(status_color).width(1).rounded(99))
        });
    let header = row![
        heading(s.live_calculator, label, p),
        status_badge,
        display_toggle_btn,
        toggle_btn,
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let synced = &app.live.synced;
    let picker_options = synced.picker_options();
    let doc_picker = settings_picker(
        picker_options,
        synced.watched_path.clone(),
        |path| Message::Live(live::Action::SelectDocument(path)),
        p,
    );
    let create_btn = action_if(
        if synced.creating_file {
            s.live_creating_doc
        } else {
            s.live_create_doc
        },
        (!synced.creating_file).then_some(Message::Live(live::Action::CreateLiveDocument)),
        false,
        p,
    );
    let mut toolbar = row![
        text(s.live_document_label).size(13).color(p.muted),
        doc_picker,
        action(s.live_sync_now, Message::Live(live::Action::SyncNow), false, p),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if !synced.has_default_live_file() || synced.missing_on_device {
        toolbar = toolbar.push(create_btn);
    }
    toolbar = toolbar.push(Space::new().width(Length::Fill));

    if let Some(snap) = &synced.snapshot {
        let mode_pill = |txt: &'static str| {
            container(text(txt).font(SEMIBOLD).size(11).color(p.text))
                .padding([2, 7])
                .style(move |_| {
                    container::background(p.field)
                        .border(Border::default().color(p.border).width(1).rounded(4))
                })
        };
        if let Some(ang) = snap.effective_settings.angle_mode {
            toolbar = toolbar.push(mode_pill(ang.label()));
        }
        if let Some(calc) = snap.effective_settings.calc_mode {
            toolbar = toolbar.push(mode_pill(calc.label()));
        }
        if let Some(cplx) = snap.effective_settings.complex_format {
            toolbar = toolbar.push(mode_pill(cplx.label()));
        }
    }
    if let Some(lat) = synced.last_latency_ms {
        toolbar = toolbar.push(
            text(format!("#{} · {} ms", synced.sync_count, lat))
                .font(CODE)
                .size(11)
                .color(p.muted),
        );
    }

    let main_area: Element<'_, Message> = if !app.live.active
        && synced.snapshot.is_none()
        && !synced.missing_on_device
        && !app.live.show_display
        && !matches!(app.live.status, LiveStatus::Error(_))
    {
        let actions = row![
            action(s.live_start, Message::Live(live::Action::Start), true, p),
            action_if(
                if synced.creating_file {
                    s.live_creating_doc
                } else {
                    s.live_create_doc
                },
                (!synced.creating_file).then_some(Message::Live(live::Action::CreateLiveDocument)),
                false,
                p,
            ),
        ]
        .spacing(10);
        empty(
            Icon::Calculator,
            s.live_ready_title,
            s.live_ready_desc,
            Some(actions.into()),
            p,
        )
    } else if synced.missing_on_device && !app.live.show_display {
        let create = action_if(
            if synced.creating_file {
                s.live_creating_doc
            } else {
                s.live_create_doc
            },
            (!synced.creating_file).then_some(Message::Live(live::Action::CreateLiveDocument)),
            true,
            p,
        );
        empty(
            Icon::Document,
            s.live_missing_title,
            s.live_missing_desc,
            Some(create),
            p,
        )
    } else if let LiveStatus::Error(err) = &app.live.status
        && synced.snapshot.is_none()
        && !app.live.show_display
    {
        let retry = action(s.live_start, Message::Live(live::Action::Start), true, p);
        container(
            column![
                icon::draw(Icon::Device, 32.0, p.danger),
                text(s.live_status_error)
                    .font(SEMIBOLD)
                    .size(22)
                    .color(p.text),
                text(err.as_str()).size(14).color(p.muted),
                retry,
            ]
            .spacing(12)
            .align_x(Alignment::Center),
        )
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| {
            container::background(p.panel)
                .border(Border::default().color(p.border).width(1).rounded(8))
        })
        .into()
    } else {
        let mut sync_col = column![].spacing(12).width(Length::Fill).height(Length::Fill);

        if let Some(snap) = &synced.snapshot
            && !snap.pending_expression.is_empty()
        {
            let input_header = row![
                text(s.live_current_input)
                    .font(SEMIBOLD)
                    .size(13)
                    .color(p.muted),
                Space::new().width(Length::Fill),
                action(
                    s.live_copy_to_calc,
                    Message::Live(live::Action::CopyToCalculator(
                        snap.pending_expression.clone()
                    )),
                    false,
                    p,
                ),
            ]
            .align_y(Alignment::Center);
            let math_view = math::scroll_formula(math::calculator_display(
                &synced.pending_parts,
                &snap.pending_expression,
                21,
                p.text,
                false,
                None,
            ));
            let pending_card = container(
                column![
                    input_header,
                    container(math_view).padding([4, 0]),
                    text(&snap.pending_expression)
                        .font(CODE)
                        .size(13)
                        .color(p.muted),
                ]
                .spacing(6),
            )
            .padding([12, 16])
            .width(Length::Fill)
            .style(move |_| {
                container::background(p.panel)
                    .border(Border::default().color(p.border).width(1).rounded(8))
            });
            sync_col = sync_col.push(pending_card);
        }

        let mut history_rows = column![].width(Length::Fill);
        if synced.rows_desc.is_empty() {
            history_rows = history_rows.push(
                container(text(s.live_empty_doc_hint).size(14).color(p.muted)).padding([16, 16]),
            );
        } else {
            for (index, row_item) in synced.rows_desc.iter().enumerate() {
                let mut entry_col = column![].spacing(6);
                let entry_top = row![
                    math::scroll_formula(math::calculator_display(
                        &row_item.input_parts,
                        &row_item.input,
                        17,
                        p.text,
                        false,
                        None,
                    )),
                    Space::new().width(Length::Fill),
                    quiet_action(
                        s.live_copy_latex,
                        Message::Live(live::Action::CopyLatex(index)),
                        p,
                    ),
                    quiet_action(
                        s.live_copy_to_calc,
                        Message::Live(live::Action::CopyToCalculator(row_item.input.clone())),
                        p,
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center);
                entry_col = entry_col.push(entry_top);

                for line in &row_item.interactive_output {
                    entry_col = entry_col.push(
                        text(line)
                            .font(CODE)
                            .size(13)
                            .color(p.muted)
                            .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                            .width(Length::Fill),
                    );
                }
                if let Some(disp) = &row_item.display_result {
                    let result_view: Element<'_, Message> = if matches!(
                        row_item.display_result_parts.as_slice(),
                        [math::Part::Text { .. }] | []
                    ) {
                        text(disp)
                            .font(CODE)
                            .size(16)
                            .color(p.green)
                            .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                            .width(Length::Fill)
                            .into()
                    } else {
                        math::scroll_formula(math::calculator_display(
                            &row_item.display_result_parts,
                            disp,
                            17,
                            p.green,
                            false,
                            None,
                        ))
                    };
                    entry_col = entry_col.push(result_view);
                }
                if let Some(full) = &row_item.full_result
                    && row_item.display_result.as_deref() != Some(full.as_str())
                {
                    entry_col = entry_col.push(
                        text(format!("{} {}", s.live_full_precision, full))
                            .font(CODE)
                            .size(12)
                            .color(p.muted)
                            .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                            .width(Length::Fill),
                    );
                }
                history_rows = history_rows
                    .push(
                        container(entry_col.padding([10, 16]))
                            .width(Length::Fill)
                            .clip(true)
                            .style(move |_| {
                                container::background(if index == 0 { p.tint } else { p.panel })
                            }),
                    )
                    .push(divider(p.border));
            }
        }

        let history_header = row![
            text(s.live_history_title)
                .font(SEMIBOLD)
                .size(14)
                .color(p.text),
            text(format!("  ({})", synced.watched_path))
                .font(CODE)
                .size(12)
                .color(p.muted),
            Space::new().width(Length::Fill),
            text(format!("{}", synced.rows_desc.len()))
                .font(CODE)
                .size(12)
                .color(p.muted),
        ]
        .padding([10, 16])
        .align_y(Alignment::Center);

        let history_card = panel(
            column![
                history_header,
                divider(p.border),
                scrollable(history_rows).height(Length::Fill),
            ],
            p.panel,
            p.border,
            8,
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true);
        sync_col = sync_col.push(history_card);

        if app.live.show_display {
            let display_card: Element<'_, Message> = if let Some(frame) = &app.live.frame {
                let transport_label = match app.live.transport {
                    Some(ti_usb::LiveTransport::Presentation) => s.live_transport_presenter,
                    Some(ti_usb::LiveTransport::ScreenRle) => s.live_transport_rle,
                    None => s.live_status_streaming,
                };
                let meta = row![
                    text(format!(
                        "{transport_label} · {}x{} · #{} · {} ms",
                        frame.width, frame.height, frame.frame_count, frame.latency_ms
                    ))
                    .size(11)
                    .color(p.muted),
                    Space::new().width(Length::Fill),
                    text(s.live_readonly_hint).size(11).color(p.muted),
                ]
                .align_y(Alignment::Center);
                let screen = container(Element::new(HandheldScreenWidget {
                    width: frame.width,
                    height: frame.height,
                    bg_color: frame.bg_color,
                    runs: std::sync::Arc::clone(&frame.runs),
                    border_color: p.border,
                }))
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .width(Length::Fill)
                .height(Length::Fill);
                container(column![screen, meta].spacing(8).height(Length::Fill))
                    .padding(12)
                    .width(360)
                    .height(Length::Fill)
                    .style(move |_| {
                        container::background(p.panel)
                            .border(Border::default().color(p.border).width(1).rounded(8))
                    })
                    .into()
            } else {
                container(
                    text(s.live_display_waiting)
                        .size(13)
                        .color(p.muted)
                        .align_x(Alignment::Center),
                )
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .padding(16)
                .width(360)
                .height(Length::Fill)
                .style(move |_| {
                    container::background(p.panel)
                        .border(Border::default().color(p.border).width(1).rounded(8))
                })
                .into()
            };
            row![sync_col, display_card]
                .spacing(14)
                .height(Length::Fill)
                .into()
        } else {
            sync_col.into()
        }
    };

    content(column![header, device_choices(app, p), toolbar, main_area])
}

struct HandheldScreenWidget {
    width: u16,
    height: u16,
    bg_color: Color,
    runs: std::sync::Arc<Vec<ScanRun>>,
    border_color: Color,
}

impl Widget<Message, Theme, Renderer> for HandheldScreenWidget {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let max = limits.max();
        let aspect = f32::from(self.width.max(1)) / f32::from(self.height.max(1));
        let max_w = max.width.min(640.0).max(160.0);
        let max_h = max.height.min(480.0).max(120.0);
        let (w, h) = if max_w / max_h > aspect {
            (max_h * aspect, max_h)
        } else {
            (max_w, max_w / aspect)
        };
        layout::atomic(limits, w, h)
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
        let outer = Rectangle {
            x: bounds.x - 4.0,
            y: bounds.y - 4.0,
            width: bounds.width + 8.0,
            height: bounds.height + 8.0,
        };
        renderer.fill_quad(
            renderer::Quad {
                bounds: outer,
                border: Border::default()
                    .color(self.border_color)
                    .width(1.0)
                    .rounded(6.0),
                ..Default::default()
            },
            self.bg_color,
        );
        renderer.fill_quad(
            renderer::Quad {
                bounds,
                ..Default::default()
            },
            self.bg_color,
        );
        let sx = bounds.width / f32::from(self.width.max(1));
        let sy = bounds.height / f32::from(self.height.max(1));
        for run in self.runs.iter() {
            let x0 = (bounds.x + f32::from(run.x) * sx).floor();
            let y0 = (bounds.y + f32::from(run.y) * sy).floor();
            let x1 = (bounds.x + f32::from(run.x + run.w) * sx).ceil();
            let y1 = (bounds.y + f32::from(run.y + 1) * sy).ceil();
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        x: x0,
                        y: y0,
                        width: (x1 - x0).max(1.0),
                        height: (y1 - y0).max(1.0),
                    },
                    ..Default::default()
                },
                run.color,
            );
        }
    }
}

fn device_choices(app: &App, p: Palette) -> Row<'_, Message> {
    let mut choices = Row::new().spacing(6);
    if app.devices.len() > 1 {
        for (index, device) in app.devices.iter().enumerate() {
            choices = choices.push(action(
                format!("{} · {}", device.label(), index + 1),
                Message::SelectDeviceIndex(index),
                app.selected_device == Some(device.id()),
                p,
            ));
        }
    }
    choices
}

fn device(app: &App, p: Palette) -> Element<'_, Message> {
    let s = app.language.strings();
    let info = app
        .device_info
        .as_ref()
        .map(|info| {
            app.language.device_info(
                &info.model,
                &info.os,
                &crate::listing::format_size(info.storage_free),
            )
        })
        .unwrap_or_default();
    let refresh = if app.devices.is_empty() {
        File::RefreshDevices
    } else {
        File::Refresh
    };
    let mut header_row = row![
        heading(s.device_library, info, p),
        action(s.refresh, Message::Files(refresh), false, p),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if app.device().is_none() {
        return content(column![
            header_row,
            empty(
                Icon::Device,
                s.connect_cx_title,
                s.connect_cx_desc,
                None,
                p,
            ),
        ]);
    }
    if !app.usb_busy {
        header_row = header_row.push(action(s.new_folder_btn, Message::Files(File::NewFolder), false, p));
    }
    let choices = device_choices(app, p);
    let mut nav = row![
        icon::draw(Icon::Device, 18.0, p.green),
        container(
            text(app.device_folder.to_string())
                .font(SEMIBOLD)
                .size(15)
                .color(p.text)
        )
        .width(Length::Fill)
        .clip(true),
        action(
            "MyLib",
            Message::Files(File::DeviceFolder(ti_usb::DevicePath::library())),
            false,
            p,
        ),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    if app.device_folder != ti_usb::DevicePath::root() {
        nav = nav.push(
            button(
                row![
                    icon::draw(Icon::ArrowUp, 14.0, p.text),
                    text(s.parent_folder).font(SEMIBOLD).size(14),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([8, 12])
            .on_press(Message::Files(File::DeviceFolder(app.device_folder.parent())))
            .style(move |_, status| button_style(Tone::Secondary, status, p)),
        );
    }
    nav = nav.push(search(app, p));
    let list = table(
        app,
        p,
        app.device_files.len(),
        s.last_transferred_col,
        0,
        |index| {
            let row_data = app.device_files.get(index);
            let entry = &row_data.entry;
            let open = if entry.folder {
                File::DeviceFolder(entry.path.clone())
            } else {
                File::OpenRemote(entry.path.clone())
            };
            let size_label = if entry.folder {
                s.folder
            } else {
                row_data.size_label.as_str()
            };
            row_surface(
                row![
                    row_name(entry.path.name(), entry.folder, open, p),
                    text(size_label)
                        .size(14)
                        .color(p.muted)
                        .width(SIZE_WIDTH),
                    text(
                        app.transferred
                            .get(&entry.path)
                            .map_or("—", String::as_str)
                    )
                    .size(14)
                    .color(p.muted)
                    .width(DATE_WIDTH),
                ],
                p,
            )
        },
    );
    content(column![header_row].push(choices).push(nav).push(list))
}

fn search(app: &App, p: Palette) -> Element<'_, Message> {
    let s = app.language.strings();
    row![
        icon::draw(Icon::Search, 16.0, p.muted),
        input(s.filter_files_placeholder, &app.search, p)
            .on_input(Message::Search)
            .width(166),
    ]
    .align_y(Alignment::Center)
    .spacing(6)
    .into()
}

fn table<'a>(
    app: &'a App,
    p: Palette,
    total: usize,
    date_header: &'static str,
    action_width: u32,
    mut view_row: impl FnMut(usize) -> Element<'a, Message>,
) -> Element<'a, Message> {
    let s = app.language.strings();
    let rows: Element<'a, Message> = if total == 0 {
        let label = if app.page == Page::Local && app.local_scanning {
            s.reading_folder
        } else if app.page == Page::Device && app.usb_busy {
            s.reading_device_folder
        } else if app.search.is_empty() {
            s.folder_empty
        } else {
            s.no_matching_files
        };
        container(text(label).size(15).color(p.muted))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    } else if total <= VIRTUALIZE_THRESHOLD {
        let mut list = Column::new().width(Length::Fill).clip(true);
        for index in 0..total {
            list = list.push(view_row(index));
        }
        scrollable(list)
            .id(LIST_ID)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    } else {
        let start = app.list_offset.saturating_sub(SCROLL_OVERSCAN_ROWS).min(total);
        let end = (app.list_offset + app.list_count + SCROLL_OVERSCAN_ROWS + SCROLL_CHUNK_ROWS)
            .min(total)
            .max(start);
        let mut list = Column::new().width(Length::Fill).clip(true);
        list = list.push(Space::new().height(start as f32 * ROW_HEIGHT));
        for index in start..end {
            list = list.push(view_row(index));
        }
        list = list.push(Space::new().height((total - end) as f32 * ROW_HEIGHT));
        let scroller = scrollable(list)
            .id(LIST_ID)
            .width(Length::Fill)
            .height(Length::Fill)
            .on_scroll(|viewport| {
                Message::Scroll(
                    (viewport.absolute_offset().y / ROW_HEIGHT).floor() as usize,
                    (viewport.bounds().height / ROW_HEIGHT).ceil() as usize,
                )
            });
        Element::new(ScrollThrottle {
            child: scroller.into(),
            generation: app.scroll_generation,
            total,
        })
    };
    let column_title = |label| text(label).font(SEMIBOLD).size(13).color(p.muted);
    let header = row![
        column_title(s.name_col).width(Length::Fill),
        column_title(s.size_col).width(SIZE_WIDTH),
        column_title(date_header).width(DATE_WIDTH),
    ]
    .extend((action_width > 0).then(|| Space::new().width(action_width).into()))
    .spacing(10)
    .padding([11, 16]);
    let count = app.language.entries_count(total);
    let footer = container(text(count).size(13).color(p.muted))
        .padding([9, 16])
        .width(Length::Fill);
    panel(
        column![header, divider(p.border), rows, divider(p.border), footer],
        p.panel,
        p.border,
        8,
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .clip(true)
    .into()
}

struct ScrollThrottle<'a> {
    child: Element<'a, Message>,
    generation: u64,
    total: usize,
}

#[derive(Default)]
struct ThrottleState {
    generation: u64,
    total: usize,
    last: Option<(usize, usize)>,
}

impl Widget<Message, Theme, Renderer> for ScrollThrottle<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<ThrottleState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(ThrottleState {
            generation: self.generation,
            total: self.total,
            last: None,
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.child)]
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<ThrottleState>();
        if state.generation != self.generation || state.total != self.total {
            state.generation = self.generation;
            state.total = self.total;
            state.last = None;
        }
        tree.diff_children(std::slice::from_ref(&self.child));
    }

    fn size(&self) -> Size<Length> {
        self.child.as_widget().size()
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
        self.child
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.child
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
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
        let mut raw = Vec::new();
        let (layout_invalid, widgets_invalid, redraw, captured, ime) = {
            let mut inner = Shell::new(&mut raw);
            self.child.as_widget_mut().update(
                &mut tree.children[0],
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                &mut inner,
                viewport,
            );
            (
                inner.is_layout_invalid(),
                inner.are_widgets_invalid(),
                inner.redraw_request(),
                inner.is_event_captured(),
                inner.input_method().clone(),
            )
        };
        let state = tree.state.downcast_mut::<ThrottleState>();
        for msg in raw {
            match msg {
                Message::Scroll(offset, count) => {
                    let quantized = (offset / SCROLL_CHUNK_ROWS) * SCROLL_CHUNK_ROWS;
                    let rounded_count = count.div_ceil(SCROLL_CHUNK_ROWS).max(2) * SCROLL_CHUNK_ROWS;
                    if state.last != Some((quantized, rounded_count)) {
                        state.last = Some((quantized, rounded_count));
                        shell.publish(Message::Scroll(quantized, rounded_count));
                    }
                }
                other => shell.publish(other),
            }
        }
        if layout_invalid {
            shell.invalidate_layout();
        }
        if widgets_invalid {
            shell.invalidate_widgets();
        }
        shell.request_redraw_at(redraw);
        if captured {
            shell.capture_event();
        }
        shell.request_input_method(&ime);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.child.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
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
        self.child.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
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
        self.child.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

fn row_surface<'a>(row: Row<'a, Message>, p: Palette) -> Element<'a, Message> {
    let body = container(row.align_y(Alignment::Center).spacing(10))
        .padding([0, 16])
        .center_y(Length::Fill)
        .width(Length::Fill);
    container(column![body, divider(p.border.scale_alpha(0.65))])
        .width(Length::Fill)
        .height(ROW_HEIGHT)
        .into()
}

fn row_name(name: &str, folder: bool, action: File, p: Palette) -> Element<'static, Message> {
    let icon = if folder { Icon::Folder } else { Icon::Document };
    button(
        row![
            icon::draw(icon, 19.0, p.green),
            clipped_text(name.to_owned(), SEMIBOLD, 15.0, None, p),
        ]
        .align_y(Alignment::Center)
        .spacing(8),
    )
    .width(Length::Fill)
    .padding([7, 5])
    .on_press(Message::Files(action))
    .style(move |_, status| button_style(Tone::Quiet, status, p))
    .into()
}

fn empty(
    icon: Icon,
    title: &'static str,
    description: &'static str,
    action: Option<Element<'static, Message>>,
    p: Palette,
) -> Element<'static, Message> {
    let body = column![
        container(icon::draw(icon, 32.0, p.green))
            .padding(14)
            .style(move |_| container::background(p.tint).border(Border::default().rounded(11))),
        text(title).font(SEMIBOLD).size(26).color(p.text),
        text(description)
            .color(p.muted)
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
        p.panel,
        p.border,
        8,
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

#[derive(Clone, PartialEq)]
struct SettingValue<T> {
    value: T,
    label: String,
}

impl<T> SettingValue<T> {
    fn new(value: T, label: impl Into<String>) -> Self {
        Self {
            value,
            label: label.into(),
        }
    }
}

impl<T> Display for SettingValue<T> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.label)
    }
}

fn setting_row<'a>(
    label: &'static str,
    control: Element<'a, Message>,
    p: Palette,
) -> Element<'a, Message> {
    row![
        text(label).size(15).color(p.text).width(Length::Fill),
        control
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .into()
}

fn settings(app: &App, p: Palette) -> Element<'_, Message> {
    let s = app.language.strings();
    let format = app.number_display;
    let notations: Vec<_> = [
        NumberNotation::Auto,
        NumberNotation::Decimal,
        NumberNotation::Scientific,
        NumberNotation::Engineering,
    ]
    .into_iter()
    .zip(s.notations)
    .map(|(value, label)| SettingValue::new(value, label))
    .collect();
    let places: Vec<_> = std::iter::once(SettingValue::new(None, s.notations[0]))
        .chain((0..=NumberDisplay::MAX_DECIMALS).map(|n| SettingValue::new(Some(n), n.to_string())))
        .collect();
    let separators = [
        SettingValue::new(false, s.separators[0]),
        SettingValue::new(true, s.separators[1]),
    ];
    let notation = notations
        .iter()
        .find(|item| item.value == format.notation)
        .unwrap()
        .clone();
    let decimals = places[format.decimals.map_or(0, |n| usize::from(n) + 1)].clone();
    let separator = separators[usize::from(format.decimal_comma)].clone();

    let (release_label, release_color) = if app.checking_release {
        (s.checking_for_updates.to_owned(), p.muted)
    } else if let Some(error) = app.release_check_error {
        let label = match error {
            updates::CheckError::UnsupportedPlatform => s.update_platform_unsupported,
            updates::CheckError::Unavailable => s.update_check_failed,
        };
        (label.to_owned(), p.warning)
    } else if let Some(release) = &app.new_release {
        (app.language.update_available(&release.tag), p.green)
    } else {
        (s.no_update_available.to_owned(), p.muted)
    };
    let update_buttons = row![action_if(
        s.check_for_updates,
        (!app.checking_release).then_some(Message::CheckForUpdates),
        false,
        p,
    )]
    .extend(
        app.new_release
            .as_ref()
            .map(|_| action(s.update, Message::OpenUpdateModal, true, p)),
    )
    .spacing(8);
    let mut body = column![
        setting_row(
            s.language,
            settings_picker(Language::ALL, app.language, Message::SetLanguage, p),
            p
        ),
        setting_row(s.theme, theme_toggle(app.dark_mode, app.language, p), p),
        divider(p.border),
        text(s.number_display).font(SEMIBOLD).size(16).color(p.text),
        setting_row(
            s.decimal_places,
            settings_picker(
                places,
                decimals,
                move |choice| Message::SetNumberDisplay(NumberDisplay {
                    decimals: choice.value,
                    ..format
                }),
                p
            ),
            p
        ),
        setting_row(
            s.notation,
            settings_picker(
                notations,
                notation,
                move |choice| Message::SetNumberDisplay(NumberDisplay {
                    notation: choice.value,
                    ..format
                }),
                p
            ),
            p
        ),
        setting_row(
            s.decimal_separator,
            settings_picker(
                separators.to_vec(),
                separator,
                move |choice| Message::SetNumberDisplay(NumberDisplay {
                    decimal_comma: choice.value,
                    ..format
                }),
                p
            ),
            p
        ),
        divider(p.border),
        update_buttons,
        text(release_label).size(13).color(release_color),
        divider(p.border),
        action_if(
            if app.clearing_cache {
                s.clearing_cache
            } else {
                s.clear_cache
            },
            (!app.clearing_cache).then_some(Message::ClearCache),
            false,
            p,
        ),
        text(s.cache_description).size(13).color(p.muted),
    ]
    .spacing(10);
    if let Some(result) = &app.cache_result {
        let (label, color) = match result {
            Ok(()) => (s.cache_cleared.to_owned(), p.green),
            Err(error) => (format!("{} {error}", s.cache_clear_error), p.danger),
        };
        body = body.push(text(label).size(13).color(color));
    }
    popout(app, s.settings, body.into(), 500, p)
}

fn popout<'a>(
    app: &'a App,
    title: &'static str,
    body: Element<'a, Message>,
    width: u32,
    p: Palette,
) -> Element<'a, Message> {
    let visibility = app.popout_visibility();
    let close = Message::Files(File::CloseModal);
    let backdrop = mouse_area(
        container(Space::new().width(Length::Fill).height(Length::Fill))
            .style(move |_| container::background(p.backdrop.scale_alpha(visibility))),
    )
    .on_press(close.clone());
    let titlebar = row![
        text(title)
            .font(SEMIBOLD)
            .size(24)
            .color(p.text)
            .width(Length::Fill),
        tooltip(
            icon_action(Icon::Close, close, p),
            text(app.language.strings().close).size(13),
            tooltip::Position::Bottom
        ),
    ]
    .align_y(Alignment::Center)
    .spacing(8);
    let contents = column![titlebar, divider(p.border), scrollable(body)]
        .spacing(12)
        .padding(20);
    let card = container(contents)
        .width(width)
        .max_height(545)
        .style(move |_| container::Style {
            background: Some(p.panel.into()),
            text_color: Some(p.text),
            border: Border::default().color(p.border).width(1).rounded(13),
            shadow: Shadow {
                color: Color::BLACK.scale_alpha(0.35 * visibility),
                offset: Vector::new(0.0, 10.0),
                blur_radius: 28.0,
            },
            ..Default::default()
        });
    let card = container(opaque(card))
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .padding(iced::Padding {
            top: (1.0 - visibility) * 32.0,
            ..Default::default()
        });
    if app.popout_closing() {
        stack![
            backdrop,
            card,
            opaque(Space::new().width(Length::Fill).height(Length::Fill))
        ]
        .into()
    } else {
        stack![backdrop, card].into()
    }
}

fn dialog<'a>(app: &'a App, modal: &'a Modal, p: Palette) -> Element<'a, Message> {
    let s = app.language.strings();
    if matches!(modal, Modal::Settings) {
        return settings(app, p);
    }
    if let Modal::Update {
        release,
        busy,
        error,
    } = modal
    {
        let mut body = column![
            text(app.language.update_available(&release.tag))
                .font(SEMIBOLD)
                .size(23)
                .color(p.text),
            text(app.language.update_package(
                &release.asset_name,
                &crate::listing::format_size(release.size),
            ))
            .size(13)
            .color(p.muted),
        ]
        .spacing(10);
        if !release.notes.is_empty() {
            body = body.push(
                container(text(&release.notes).size(13).color(p.text))
                    .padding(10)
                    .width(Length::Fill)
                    .style(move |_| container::Style {
                        background: Some(p.field.into()),
                        border: Border::default().width(1).rounded(6).color(p.border),
                        ..Default::default()
                    }),
            );
        }
        if *busy {
            body = body.push(text(s.update_downloading).size(13).color(p.green));
        }
        if let Some(err) = error {
            body = body.push(text(err).size(13).color(p.danger));
        }
        body = body.push(
            row![
                action(s.open_on_github, Message::OpenReleases, false, p),
                Space::new().width(Length::Fill),
                action_if(
                    s.later,
                    (!*busy).then_some(Message::Files(File::CloseModal)),
                    false,
                    p,
                ),
                action_if(
                    if *busy {
                        s.downloading
                    } else {
                        s.download_and_install
                    },
                    (!*busy).then_some(Message::InstallUpdate),
                    true,
                    p,
                ),
            ]
            .spacing(8)
            .padding([8, 0]),
        );
        let dialog = panel(body.padding(21), p.panel, p.border, 12).width(470);
        return container(dialog)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(move |_| container::background(p.backdrop))
            .into();
    }
    if let Modal::McpInfo { copied } = modal {
        let config = crate::mcp_bridge::mcp_config_json(app.data.as_ref());
        let (status_label, status_color) = if app.bridge_active {
            (s.mcp_active_status, p.green)
        } else {
            (s.mcp_inactive_status, p.warning)
        };
        let body = column![
            text(status_label).size(13).color(status_color),
            text(s.mcp_instructions_desc).size(13).color(p.muted),
            container(
                text(config)
                    .font(CODE)
                    .size(12)
                    .color(p.text)
                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
            )
            .padding(10)
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(p.field.into()),
                border: Border::default().width(1).rounded(6).color(p.border),
                ..Default::default()
            }),
            row![
                Space::new().width(Length::Fill),
                action(
                    if *copied { s.copied } else { s.copy_json },
                    Message::CopyMcpConfig,
                    true,
                    p,
                ),
            ]
            .spacing(8)
            .padding([8, 0]),
        ]
        .spacing(10);
        return popout(app, s.local_mcp_connector, body.into(), 540, p);
    }
    let (heading, label, name, submit) = match modal {
        Modal::Folder { name } | Modal::DeviceFolder { name } => {
            (s.create_folder_title, s.folder_name_label, name, s.create_btn)
        }
        Modal::Move { source, name, .. } if source.folder => (
            s.move_folder_title,
            s.folder_name_label,
            name,
            s.apply_btn,
        ),
        Modal::Move { name, .. } => (s.move_file_title, s.file_name_label, name, s.apply_btn),
        Modal::Transfer { name, .. } => (s.transfer_title, s.file_name_label, name, s.transfer_btn),
        Modal::Settings | Modal::Update { .. } | Modal::McpInfo { .. } => unreachable!(),
    };
    let mut fields = column![
        text(heading).font(SEMIBOLD).size(25).color(p.text),
        text(label).font(SEMIBOLD).size(13).color(p.muted),
        input(label, name, p)
            .on_input(|value| Message::Files(File::EditName(value)))
            .on_submit(Message::Files(File::Confirm)),
    ]
    .spacing(10);
    match modal {
        Modal::Move { destination, .. } => {
            fields = fields
                .push(
                    text(display_path(destination))
                        .size(13)
                        .color(p.muted),
                )
                .push(action(
                    s.choose_destination,
                    Message::Files(File::ChooseDestination),
                    false,
                    p,
                ));
        }
        Modal::Transfer {
            folder, replace, ..
        } => {
            fields = fields
                .push(text(s.device_folder_label).size(13).color(p.muted))
                .push(
                    input("/MyLib", folder, p)
                        .on_input(|value| Message::Files(File::EditDeviceFolder(value))),
                )
                .push(
                    checkbox(*replace)
                        .label(s.replace_existing_label)
                        .size(15)
                        .on_toggle(|value| Message::Files(File::Replace(value))),
                );
        }
        _ => {}
    }
    fields = fields.push(
        row![
            Space::new().width(Length::Fill),
            action(s.cancel, Message::Files(File::CloseModal), false, p),
            action(submit, Message::Files(File::Confirm), true, p),
        ]
        .spacing(8)
        .padding([8, 0]),
    );
    let dialog = panel(fields.padding(21), p.panel, p.border, 12).width(420);
    container(dialog)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .style(move |_| container::background(p.backdrop))
        .into()
}

pub fn content(column: Column<'_, Message>) -> Element<'_, Message> {
    container(column.spacing(18).width(Length::Fill).height(Length::Fill))
        .padding(iced::Padding {
            top: 8.0,
            right: 25.0,
            bottom: 20.0,
            left: 25.0,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

pub fn panel<'a>(
    content: impl Into<Element<'a, Message>>,
    color: Color,
    border: Color,
    radius: u16,
) -> container::Container<'a, Message> {
    container(content).style(move |_| container::Style {
        background: Some(color.into()),
        border: Border {
            width: 1.0,
            color: border,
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

pub fn input<'a>(
    placeholder: &str,
    value: &str,
    p: Palette,
) -> text_input::TextInput<'a, Message> {
    text_input(placeholder, value)
        .font(SANS)
        .padding([8, 10])
        .size(15)
        .style(move |_, status| text_input::Style {
            background: p.panel.into(),
            border: Border::default().width(1).rounded(5).color(match status {
                text_input::Status::Focused { .. } => p.focus,
                text_input::Status::Hovered => p.border_hover,
                _ => p.border,
            }),
            icon: p.muted,
            placeholder: p.muted,
            value: p.text,
            selection: p.selection,
        })
}

fn icon_action(icon: Icon, message: Message, p: Palette) -> Element<'static, Message> {
    button(icon::draw(icon, 15.0, p.text))
        .padding([8, 10])
        .on_press(message)
        .style(move |_, status| button_style(Tone::Secondary, status, p))
        .into()
}

pub fn action(
    label: impl Into<String>,
    message: Message,
    primary: bool,
    p: Palette,
) -> Element<'static, Message> {
    action_if(label, Some(message), primary, p)
}

pub fn action_if(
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
            .size(14)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .padding([8, 12])
    .on_press_maybe(message)
    .style(move |_, status| button_style(tone, status, p))
    .into()
}

pub fn quiet_action(
    label: impl Into<String>,
    message: Message,
    p: Palette,
) -> Element<'static, Message> {
    button(
        text(label.into())
            .font(SEMIBOLD)
            .size(14)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .padding([6, 9])
    .on_press(message)
    .style(move |_, status| button_style(Tone::Quiet, status, p))
    .into()
}

#[derive(Clone, Copy)]
pub enum Tone {
    Primary,
    Secondary,
    Selected,
    Quiet,
}

pub fn button_style(tone: Tone, status: button::Status, p: Palette) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let disabled = matches!(status, button::Status::Disabled);
    let (background, text_color, edge) = match tone {
        Tone::Primary => (
            if hovered { p.green_hover } else { p.green },
            p.on_primary,
            p.green,
        ),
        Tone::Secondary => (if hovered { p.field } else { p.panel }, p.text, p.border),
        Tone::Selected => (p.tint, p.green, p.tint_border),
        Tone::Quiet => (
            if hovered { p.tint } else { Color::TRANSPARENT },
            if hovered { p.green } else { p.text },
            Color::TRANSPARENT,
        ),
    };
    button::Style {
        background: Some(if disabled { p.field } else { background }.into()),
        text_color: if disabled {
            p.muted.scale_alpha(0.69)
        } else {
            text_color
        },
        border: Border {
            color: if disabled { p.border } else { edge },
            width: f32::from(!matches!(tone, Tone::Quiet)),
            radius: 5.0.into(),
        },
        ..Default::default()
    }
}

pub struct ClippedText {
    content: String,
    tooltip: Option<String>,
    font: Font,
    size: f32,
    color: Option<Color>,
    palette: Palette,
}

impl ClippedText {
    pub fn into_with_tooltip(mut self, tooltip: String) -> Element<'static, Message> {
        self.tooltip = Some(tooltip);
        Element::new(self)
    }
}

impl From<ClippedText> for Element<'static, Message> {
    fn from(value: ClippedText) -> Self {
        Element::new(value)
    }
}

pub fn clipped_text(
    content: impl Into<String>,
    font: Font,
    size: f32,
    color: Option<Color>,
    palette: Palette,
) -> ClippedText {
    ClippedText {
        content: content.into(),
        tooltip: None,
        font,
        size,
        color,
        palette,
    }
}

#[derive(Default)]
struct ClippedState {
    truncated: bool,
    paragraph: <Renderer as iced::advanced::text::Renderer>::Paragraph,
    cache_key: Option<(String, Font, u32, u32)>,
    hovered: bool,
}

fn single_line(
    text: &str,
    font: Font,
    size: f32,
) -> <Renderer as iced::advanced::text::Renderer>::Paragraph {
    <Renderer as iced::advanced::text::Renderer>::Paragraph::with_text(AdvText {
        content: text,
        bounds: Size::INFINITE,
        size: Pixels(size),
        line_height: iced::widget::text::LineHeight::default(),
        font,
        align_x: iced::widget::text::Alignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: iced::widget::text::Shaping::Advanced,
        wrapping: iced::widget::text::Wrapping::None,
    })
}

fn ellipsize(text: &str, font: Font, size: f32, max_width: f32) -> String {
    let indices: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let mut lo = 0usize;
    let mut hi = indices.len();
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let end = indices.get(mid).copied().unwrap_or(text.len());
        let candidate = format!("{}…", &text[..end]);
        if single_line(&candidate, font, size).min_width() <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let end = indices.get(lo).copied().unwrap_or(text.len());
    format!("{}…", &text[..end])
}

impl Widget<Message, Theme, Renderer> for ClippedText {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<ClippedState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(ClippedState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let raw_max = limits.max().width;
        let finite_max = raw_max.is_finite().then(|| raw_max.max(0.0));
        let width_key = raw_max.to_bits();
        let size_key = self.size.to_bits();
        let state = tree.state.downcast_mut::<ClippedState>();
        let needs_recompute = state.cache_key.as_ref().is_none_or(|(s, font, w, sz)| {
            s != &self.content || *font != self.font || *w != width_key || *sz != size_key
        });
        if needs_recompute {
            state.paragraph = single_line(&self.content, self.font, self.size);
            state.truncated = state.paragraph.min_width() > raw_max;
            if state.truncated {
                let display = ellipsize(&self.content, self.font, self.size, raw_max);
                state.paragraph = single_line(&display, self.font, self.size);
            }
            state.cache_key = Some((self.content.clone(), self.font, width_key, size_key));
        }
        let height = state.paragraph.min_height().max(self.size * 1.25);
        layout::Node::new(Size::new(
            finite_max.unwrap_or(state.paragraph.min_width()),
            height,
        ))
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if matches!(
            event,
            Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft)
        ) {
            let state = tree.state.downcast_mut::<ClippedState>();
            let now_hovered = cursor.is_over(layout.bounds()) && cursor.is_over(*viewport);
            if state.hovered != now_hovered {
                state.hovered = now_hovered;
                if state.truncated {
                    shell.request_redraw();
                }
            }
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let state = tree.state.downcast_ref::<ClippedState>();
        let y = bounds.y + ((bounds.height - state.paragraph.min_height()) * 0.5).max(0.0);
        renderer.fill_paragraph(
            &state.paragraph,
            Point::new(bounds.x, y),
            self.color.unwrap_or(style.text_color),
            clip,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        _renderer: &Renderer,
        _viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let state = tree.state.downcast_ref::<ClippedState>();
        if !state.truncated || !state.hovered {
            return None;
        }
        let tip = self.tooltip.as_deref().unwrap_or(&self.content);
        Some(overlay::Element::new(Box::new(ClippedTooltipOverlay {
            anchor: layout.bounds() + translation,
            text: tip,
            palette: self.palette,
        })))
    }
}

struct ClippedTooltipOverlay<'a> {
    anchor: Rectangle,
    text: &'a str,
    palette: Palette,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use iced::advanced::renderer::Headless;

    pub(crate) fn renderer() -> Renderer {
        static FONTS: std::sync::Once = std::sync::Once::new();
        FONTS.call_once(|| {
            let mut fonts = iced::advanced::graphics::text::font_system()
                .write()
                .unwrap();
            for font in [
                include_bytes!("../assets/fonts/Barlow-Regular.ttf").as_slice(),
                include_bytes!("../assets/fonts/Barlow-SemiBold.ttf").as_slice(),
                include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf").as_slice(),
            ] {
                fonts.load_font(font.into());
            }
        });
        futures_lite::future::block_on(Renderer::new(SANS, Pixels(16.0), Some("tiny-skia")))
            .unwrap()
    }

    #[test]
    fn live_calculator_navigation_is_below_the_calculator_only_while_connected() {
        for (language, expected_label) in [
            (Language::German, "Live-Rechner"),
            (Language::English, "Live Calculator"),
        ] {
            let entries: Vec<_> = calculator_navigation(language.strings(), true)
                .map(|(page, _, label)| (page, label))
                .collect();
            assert_eq!(entries[0].0, Page::Calculator);
            assert_eq!(entries[1], (Page::LiveCalculator, expected_label));
            assert_eq!(entries[2].0, Page::Variables);
            assert_eq!(
                calculator_navigation(language.strings(), false)
                    .map(|(page, _, _)| page)
                    .collect::<Vec<_>>(),
                [Page::Calculator, Page::Variables]
            );
        }
    }

    #[test]
    fn both_popouts_capture_background_clicks_and_leave_interior_clicks_open() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = App::test_app(directory.path());
        let renderer = renderer();
        let size = Size::new(920.0, 610.0);
        let viewport = Rectangle::with_size(size);
        for modal in [Modal::Settings, Modal::McpInfo { copied: false }] {
            for dark in [false, true] {
                app.dark_mode = dark;
                let mut widget = dialog(&app, &modal, palette(dark));
                let mut tree = Tree::new(&widget);
                let node = widget.as_widget_mut().layout(
                    &mut tree,
                    &renderer,
                    &layout::Limits::new(Size::ZERO, size),
                );
                let parent = Layout::new(&node);
                let card = parent.children().nth(1).unwrap().children().next().unwrap();
                let card_bounds = card.bounds();
                assert!(card_bounds.height <= 545.0);
                assert!(card_bounds.y > 0.0 && card_bounds.y + card_bounds.height < size.height);
                assert!((card_bounds.center().x - size.width / 2.0).abs() < 1.0);
                assert!((card_bounds.center().y - size.height / 2.0).abs() < 1.0);
                let contents = card.children().next().unwrap();
                let titlebar = contents.children().next().unwrap();
                let close_button = titlebar.children().last().unwrap().bounds();
                for (location, close) in [
                    (Point::new(card_bounds.x + 3.0, card_bounds.y + 24.0), false),
                    (Point::new(28.0, 24.0), true),
                    (close_button.center(), true),
                ] {
                    let mut messages = Vec::new();
                    for event in [
                        mouse::Event::ButtonPressed(mouse::Button::Left),
                        mouse::Event::ButtonReleased(mouse::Button::Left),
                    ] {
                        let mut shell = Shell::new(&mut messages);
                        widget.as_widget_mut().update(
                            &mut tree,
                            &Event::Mouse(event),
                            parent,
                            mouse::Cursor::Available(location),
                            &renderer,
                            &mut iced::advanced::clipboard::Null,
                            &mut shell,
                            &viewport,
                        );
                    }
                    assert_eq!(messages.len(), usize::from(close), "{location:?}");
                    if close {
                        assert!(matches!(messages[0], Message::Files(File::CloseModal)));
                    }
                }
            }
        }
    }

    #[test]
    fn handheld_screen_widget_renders_offscreen_in_both_themes_and_languages() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = App::test_app(directory.path());
        let mut renderer = renderer();
        let size = Size::new(920.0, 610.0);
        let viewport = Rectangle::with_size(size);

        let mut rgb565 = vec![0xff_u8; 320 * 240 * 2];
        rgb565[0..4].copy_from_slice(&[0x00, 0x00, 0x00, 0xf8]);
        let frame = live::LiveFrame::from_screen(
            ti_usb::ScreenFrame {
                width: 320,
                height: 240,
                rgb565,
            },
            4,
            18,
        );
        let (sid, _) = app.live.start();
        app.live.frame = Some(frame);
        app.live.apply_event(live::LiveEvent::DocumentSynced {
            session_id: sid,
            path: live::default_live_path(),
            snapshot: ti_tns::CalculatorSnapshot {
                document_settings: ti_tns::CalculatorSettings {
                    angle_mode: Some(ti_basic::AngleMode::Degree),
                    ..Default::default()
                },
                effective_settings: ti_tns::CalculatorSettings {
                    angle_mode: Some(ti_basic::AngleMode::Degree),
                    ..Default::default()
                },
                pending_expression: "((1)/(2))+".into(),
                pending_cursor: Some(10),
                rows: vec![ti_tns::CalculatorRow {
                    problem: 1,
                    widget: 1,
                    input: "14+3".into(),
                    executed: Some("14+3".into()),
                    display_result: Some("17".into()),
                    full_result: None,
                    interactive_output: Vec::new(),
                    context: Default::default(),
                    settings: Default::default(),
                }],
            },
            digest: [1u8; 32],
            size: 1529,
            synced_at_unix_ms: 42,
            latency_ms: 14,
        });

        for language in [Language::German, Language::English] {
            app.language = language;
            for dark in [false, true] {
                app.dark_mode = dark;
                let mut screen_widget = Element::new(HandheldScreenWidget {
                    width: 320,
                    height: 240,
                    bg_color: Color::WHITE,
                    runs: std::sync::Arc::clone(&app.live.frame.as_ref().unwrap().runs),
                    border_color: palette(dark).border,
                });
                let mut tree = Tree::new(&screen_widget);
                let node = screen_widget.as_widget_mut().layout(
                    &mut tree,
                    &renderer,
                    &layout::Limits::new(Size::ZERO, size),
                );
                let layout = Layout::new(&node);
                assert!((layout.bounds().width / layout.bounds().height - 320.0 / 240.0).abs() < 0.02);
                screen_widget.as_widget().draw(
                    &tree,
                    &mut renderer,
                    &theme(&app),
                    &renderer::Style::default(),
                    layout,
                    mouse::Cursor::Unavailable,
                    &viewport,
                );

                // Verify live_calculator layout both with display hidden and visible.
                app.live.show_display = false;
                {
                    let mut page_widget = live_calculator(&app, palette(dark));
                    let mut page_tree = Tree::new(&page_widget);
                    let _ = page_widget.as_widget_mut().layout(
                        &mut page_tree,
                        &renderer,
                        &layout::Limits::new(Size::ZERO, size),
                    );
                }

                app.live.show_display = true;
                {
                    let mut page_with_display = live_calculator(&app, palette(dark));
                    let mut display_tree = Tree::new(&page_with_display);
                    let _ = page_with_display.as_widget_mut().layout(
                        &mut display_tree,
                        &renderer,
                        &layout::Limits::new(Size::ZERO, size),
                    );
                }
            }
        }
    }
}

impl overlay::Overlay<Message, Theme, Renderer> for ClippedTooltipOverlay<'_> {
    fn layout(&mut self, _renderer: &Renderer, bounds: Size) -> layout::Node {
        let max_text_w = 400.0_f32.min((bounds.width - 28.0).max(80.0));
        let p = <Renderer as iced::advanced::text::Renderer>::Paragraph::with_text(AdvText {
            content: self.text,
            bounds: Size::new(max_text_w, f32::INFINITY),
            size: Pixels(12.0),
            line_height: iced::widget::text::LineHeight::default(),
            font: SANS,
            align_x: iced::widget::text::Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: iced::widget::text::Shaping::Advanced,
            wrapping: iced::widget::text::Wrapping::WordOrGlyph,
        });
        let text_size = p.min_bounds();
        let pad_x = 8.0_f32;
        let pad_y = 5.0_f32;
        let box_w = text_size.width + pad_x * 2.0;
        let box_h = text_size.height + pad_y * 2.0;
        let x = self.anchor.x.clamp(6.0, (bounds.width - box_w - 6.0).max(6.0));
        let below_y = self.anchor.y + self.anchor.height + 5.0;
        let y = if below_y + box_h <= bounds.height - 6.0 {
            below_y
        } else {
            (self.anchor.y - box_h - 5.0).max(6.0)
        };
        layout::Node::new(Size::new(box_w, box_h)).move_to(Point::new(x, y))
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
    ) {
        let bounds = layout.bounds();
        let p = self.palette;
        renderer.fill_quad(
            renderer::Quad {
                bounds,
                border: Border::default().color(p.border).width(1.0).rounded(5.0),
                ..Default::default()
            },
            p.panel,
        );
        renderer.fill_text(
            AdvText {
                content: self.text.to_owned(),
                bounds: Size::new((bounds.width - 16.0).max(1.0), (bounds.height - 10.0).max(1.0)),
                size: Pixels(12.0),
                line_height: iced::widget::text::LineHeight::default(),
                font: SANS,
                align_x: iced::widget::text::Alignment::Default,
                align_y: alignment::Vertical::Top,
                shaping: iced::widget::text::Shaping::Advanced,
                wrapping: iced::widget::text::Wrapping::WordOrGlyph,
            },
            Point::new(bounds.x + 8.0, bounds.y + 5.0),
            p.text,
            bounds,
        );
    }
}
