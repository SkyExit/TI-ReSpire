use iced::keyboard::{Key, key::Named};
use iced::widget::{
    Column, Row, Space, button, column, container, row, scrollable, text, text_editor, text_input,
};
use iced::{Alignment, Border, Color, Element, Length, color};
use text_editor::{Binding, KeyPress, Motion};

use crate::app::{App, Message, Page};
use crate::calculator::{Action as Calc, CalcRow, Calculator, INPUT_ID, PROMPT_INPUT_ID, Palette};
use crate::icon::{self, Icon};
use crate::math;
use crate::ui::{
    CODE, Palette as UiPalette, SEMIBOLD, Tone, action, action_if, button_style, content, divider,
    heading, panel, quiet_action,
};

const CASE: Color = color!(0x242726);
const TRIM: Color = color!(0x454947);
const IVORY: Color = color!(0xf7f5eb);
const RED: Color = color!(0xc73349);
const LEGEND: Color = color!(0xffa0a9);
const DIGIT: Color = color!(0x4c5153);
const LCD: Color = color!(0xe1e9d8);
const LCD_INK: Color = color!(0x263e2f);
const LCD_MUTE: Color = color!(0x526653);

pub fn view(app: &App, p: UiPalette) -> Element<'_, Message> {
    let active = app.editor().map_or_else(
        || "Lokale Vorschau".to_owned(),
        |editor| format!("{}.tns  /  Problem {}", editor.name, editor.problem + 1),
    );
    let title = row![heading("Rechneransicht", active, p)]
        .extend(
            app.editor()
                .map(|_| action("Zum Editor", Message::Page(Page::Editor), false, p)),
        )
        .align_y(Alignment::Center);
    let shell = scrollable(handheld(app)).width(431).height(Length::Fill);
    content(column![
        title,
        row![shell, log(app, p)].spacing(20).height(Length::Fill)
    ])
}

fn handheld(app: &App) -> Element<'_, Message> {
    let calc = &app.calculator;
    let mark = row![
        text("TI-ReSpire").font(SEMIBOLD).size(18).color(IVORY),
        Space::new().width(Length::Fill),
        text("CX II-T CAS").font(SEMIBOLD).size(13).color(LEGEND),
    ]
    .align_y(Alignment::Center);
    let fascia = column![
        mark,
        display(calc),
        navigation(app),
        modifiers(calc),
        math_keys(calc),
        divider(TRIM),
        letters(calc),
    ]
    .spacing(9)
    .padding([13, 17]);
    container(fascia)
        .width(Length::Fill)
        .style(|_| container::Style {
            background: Some(CASE.into()),
            border: Border::default().color(TRIM).width(2).rounded(19),
            ..Default::default()
        })
        .into()
}

fn display(calc: &Calculator) -> Element<'_, Message> {
    let (expression, preview_parts) = calc.preview_parts();
    let (preview, result): (Element<'_, Message>, Option<&CalcRow>) = if !expression.is_empty() {
        let preview = math::scroll_formula(math::calculator_display(
            preview_parts,
            expression,
            17,
            LCD_INK,
            true,
            Some(calc.selection()),
        ));
        let result = calc.results.first().and_then(|entry| {
            (entry.input == expression && calc.error.is_none() && calc.cancel.is_none())
                .then(|| entry.rows.last())
                .flatten()
        });
        (preview, result)
    } else if let Some(req) = &calc.pending_request {
        let parts = math::layout(&req.expression);
        let preview = math::scroll_formula(math::calculator_display(
            &parts,
            &req.expression,
            17,
            LCD_INK,
            false,
            None,
        ));
        (preview, req.partial_rows.last())
    } else if let Some(entry) = calc
        .results
        .first()
        .filter(|_| calc.error.is_none() && calc.cancel.is_none())
    {
        let preview = math::scroll_formula(math::calculator_display(
            &entry.input_parts,
            &entry.input,
            17,
            LCD_INK,
            false,
            None,
        ));
        (preview, entry.rows.last())
    } else {
        (text("0").font(CODE).size(21).color(LCD_MUTE).into(), None)
    };
    let mut preview = column![preview].spacing(3);
    if let Some(row) = result {
        let row_view = match row {
            CalcRow::Math(value) => math::scroll_formula(math::calculator_display(
                &value.parts,
                &value.text,
                18,
                LCD_INK,
                false,
                None,
            )),
            CalcRow::Text(line) => text(line)
                .font(CODE)
                .size(15)
                .color(LCD_INK)
                .wrapping(iced::widget::text::Wrapping::None)
                .into(),
            CalcRow::Request { prompt, answer } => text(format!("{prompt}: {answer}"))
                .font(CODE)
                .size(13)
                .color(LCD_INK)
                .wrapping(iced::widget::text::Wrapping::None)
                .into(),
        };
        preview = preview.push(row_view);
    }
    let mode = if calc.cancel.is_some() {
        "Rechnet …"
    } else if calc.ctrl && calc.shift {
        "ctrl  shift"
    } else if calc.ctrl {
        "ctrl"
    } else if calc.shift {
        "shift"
    } else if calc.error.is_some() {
        "Eingabe prüfen"
    } else {
        ""
    };
    let field = text_editor(&calc.input)
        .id(INPUT_ID)
        .font(CODE)
        .size(14)
        .height(32)
        .padding([6, 8])
        .placeholder("Ausdruck eingeben")
        .wrapping(iced::widget::text::Wrapping::None)
        .key_binding(move |event| calc_binding(event, expression.contains(math::HOLE)))
        .on_action(|action| Message::Calculator(Calc::Input(action)))
        .style(|_, status| text_editor::Style {
            background: color!(0xeef2e7).into(),
            border: Border::default().rounded(4).width(1).color(match status {
                text_editor::Status::Focused { .. } => color!(0x245d4e),
                _ => color!(0xbac8b5),
            }),
            placeholder: LCD_MUTE,
            value: LCD_INK,
            selection: color!(0xbccfba),
        });
    let settings = calc.session.settings;
    let badge = |label: &'static str, msg: Calc| {
        button(text(label).font(SEMIBOLD).size(10).color(LCD_INK))
            .on_press(Message::Calculator(msg))
            .padding([2, 5])
            .style(|_, status| button::Style {
                background: Some(
                    if status == button::Status::Active {
                        color!(0xcdd8c4)
                    } else {
                        color!(0xbac8b5)
                    }
                    .into(),
                ),
                text_color: LCD_INK,
                border: Border::default()
                    .color(color!(0x8ea08e))
                    .width(1)
                    .rounded(4),
                ..Default::default()
            })
    };
    let status_bar = row![
        text(mode).font(SEMIBOLD).size(11).color(LCD_MUTE),
        Space::new().width(Length::Fill),
        badge(settings.angle_mode.label(), Calc::CycleAngleMode),
        badge(settings.calc_mode.label(), Calc::CycleCalcMode),
        badge(settings.complex_format.label(), Calc::CycleComplexFormat),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    let glass = column![
        status_bar,
        container(preview)
            .align_y(Alignment::Center)
            .padding([4, 0]),
        field,
    ]
    .spacing(4)
    .padding([6, 9]);
    container(glass)
        .width(Length::Fill)
        .clip(true)
        .style(|_| {
            container::background(LCD).color(LCD_INK).border(
                Border::default()
                    .color(color!(0x87978a))
                    .width(1)
                    .rounded(8),
            )
        })
        .into()
}

fn calc_binding(event: KeyPress, has_holes: bool) -> Option<Binding<Message>> {
    if matches!(event.status, text_editor::Status::Focused { .. }) {
        if event.modifiers.control() {
            let action = match event.modified_key.as_ref() {
                Key::Character("=") => Some(Calc::Palette(Palette::Relations)),
                Key::Character("^") => Some(Calc::NthRoot),
                Key::Character("/" | "÷") => Some(Calc::Fraction),
                Key::Character("π" | "p") => Some(Calc::Palette(Palette::Constants)),
                _ => None,
            };
            if let Some(action) = action {
                return Some(Binding::Custom(Message::Calculator(action)));
            }
        }
        if event.modifiers.command()
            && !event.modifiers.shift()
            && matches!(event.key, Key::Named(Named::Enter))
        {
            return Some(Binding::Custom(Message::Calculator(Calc::RunApprox)));
        }
        if has_holes && !event.modifiers.command() && matches!(event.key, Key::Named(Named::Tab)) {
            return Some(Binding::Custom(Message::Calculator(Calc::NextHole(
                event.modifiers.shift(),
            ))));
        }
        if !event.modifiers.command() && !event.modifiers.shift() {
            let action = match event.key {
                Key::Named(Named::Enter) => Some(Calc::Run),
                Key::Named(Named::Escape) => Some(Calc::Escape),
                Key::Named(Named::ArrowUp) => Some(Calc::History(true)),
                Key::Named(Named::ArrowDown) => Some(Calc::History(false)),
                _ => None,
            };
            if let Some(action) = action {
                return Some(Binding::Custom(Message::Calculator(action)));
            }
        }
    }
    Binding::from_key_press(event)
}

fn navigation(app: &App) -> Element<'static, Message> {
    let calc = &app.calculator;
    let has_editor = app.editor().is_some();
    let doc = if has_editor {
        Message::Page(Page::Editor)
    } else {
        Message::New
    };
    let left = column![
        cap("esc", Message::Calculator(Calc::Escape), Cap::White, 29),
        cap(
            "ƒx",
            Message::Calculator(if calc.ctrl && has_editor {
                Calc::Save
            } else {
                Calc::Palette(Palette::Commands)
            }),
            Cap::White,
            29,
        ),
        cap(
            "tab",
            if calc.preview_parts().0.contains(math::HOLE) {
                Message::Calculator(Calc::NextHole(calc.shift))
            } else {
                Message::FocusNext(false)
            },
            Cap::White,
            29
        ),
    ]
    .spacing(8)
    .width(69);
    let right = column![
        cap("⌂ on", Message::Page(Page::Local), Cap::White, 29),
        cap("doc ▾", doc, Cap::White, 29),
        cap(
            "menu",
            Message::Calculator(Calc::Palette(Palette::Commands)),
            Cap::White,
            29
        ),
    ]
    .spacing(8)
    .width(69);
    let pad = column![
        cap("▴", Message::Calculator(Calc::History(true)), Cap::Pad, 26),
        row![
            cap(
                "◂",
                Message::Calculator(Calc::Move(Motion::Left)),
                Cap::Pad,
                40
            ),
            container(cap("●", Message::Calculator(Calc::Run), Cap::Select, 40)).width(42),
            cap(
                "▸",
                Message::Calculator(Calc::Move(Motion::Right)),
                Cap::Pad,
                40
            ),
        ]
        .align_y(Alignment::Center),
        cap("▾", Message::Calculator(Calc::History(false)), Cap::Pad, 26),
    ]
    .width(Length::Fill)
    .padding([6, 8]);
    row![
        left,
        container(pad)
            .width(Length::Fill)
            .style(|_| container::background(IVORY).border(Border::default().rounded(20))),
        right,
    ]
    .spacing(39)
    .align_y(Alignment::Center)
    .into()
}

fn modifiers(calc: &Calculator) -> Element<'static, Message> {
    row![
        legend_cap(
            calc,
            "ctrl",
            Calc::Ctrl,
            None,
            if calc.ctrl { Cap::Armed } else { Cap::Red },
            30
        ),
        legend_cap(
            calc,
            "⇧ shift",
            Calc::Shift,
            None,
            if calc.shift { Cap::Select } else { Cap::White },
            30
        ),
        Space::new().width(Length::Fill),
        legend_cap(
            calc,
            "var",
            Calc::Palette(Palette::Definitions),
            Some((":=", Calc::Key(":="))),
            Cap::White,
            30
        ),
        legend_cap(
            calc,
            "del  ⌫",
            Calc::Delete,
            Some(("clear", Calc::Delete)),
            Cap::White,
            30
        ),
    ]
    .spacing(7)
    .into()
}

fn math_keys(calc: &Calculator) -> Element<'static, Message> {
    use Calc::Key as K;
    use Cap::{Digit, White};
    let white = |label, key, alt| legend_cap(calc, label, key, alt, White, 32);
    let digit = |label, key, alt| legend_cap(calc, label, key, alt, Digit, 32);
    let group = |a, b| row![a, b].spacing(3).width(Length::Fill);
    column![
        row![
            group(
                white(
                    "=",
                    K("="),
                    Some(("≤ ≥ ≠", Calc::Palette(Palette::Relations)))
                ),
                white("trig", Calc::Palette(Palette::Trig), None)
            ),
            digit("7", K("7"), None),
            digit("8", K("8"), None),
            digit("9", K("9"), None),
            group(
                white("▦", Calc::Palette(Palette::Structures), None),
                white("ƒx", Calc::Palette(Palette::Commands), None),
            ),
        ]
        .spacing(7),
        row![
            group(
                white("^", K("^"), Some(("ⁿ√", Calc::NthRoot))),
                white("x²", K("^2"), Some(("√", K("sqrt("))))
            ),
            digit("4", K("4"), None),
            digit("5", K("5"), None),
            digit("6", K("6"), None),
            group(
                white("×", K("*"), None),
                white("÷", K("/"), Some(("Bruch", Calc::Fraction)))
            ),
        ]
        .spacing(7),
        row![
            group(
                white("eˣ", K("exp("), Some(("ln", K("ln(")))),
                white("10ˣ", K("10^("), Some(("log", K("log("))))
            ),
            digit("1", K("1"), None),
            digit("2", K("2"), None),
            digit("3", K("3"), None),
            group(white("+", K("+"), None), white("−", K("-"), None)),
        ]
        .spacing(7),
        row![
            group(
                white("(", K("("), Some(("[", K("[")))),
                white(")", K(")"), Some(("]", K("]"))))
            ),
            digit("0", K("0"), None),
            digit("·", K("."), None),
            digit("(−)", K("-"), Some(("ans", Calc::Answer))),
            white("enter", Calc::Run, Some(("≈", Calc::RunApprox))),
        ]
        .spacing(7),
    ]
    .spacing(4)
    .into()
}

fn letters(calc: &Calculator) -> Element<'static, Message> {
    let mut keys = Column::new().spacing(5);
    for (first, letters, last) in [
        (
            ("EE", Calc::Key("E")),
            "ABCDEFG",
            ("?!", Calc::Palette(Palette::Symbols)),
        ),
        (
            ("π", Calc::Key("π")),
            "HIJKLMN",
            ("⚑", Calc::Palette(Palette::Symbols)),
        ),
        ((",", Calc::Key(",")), "OPQRSTU", ("↵", Calc::Run)),
    ] {
        let constants_row = first.0 == "π";
        let key = if constants_row {
            legend_cap(
                calc,
                first.0,
                first.1,
                Some(("∞ ⅈ °", Calc::Palette(Palette::Constants))),
                Cap::Small,
                27,
            )
        } else {
            cap(first.0, Message::Calculator(first.1), Cap::Small, 27)
        };
        let mut line = row![key];
        for key in letters.chars().map(letter).chain(std::iter::once(cap(
            last.0,
            Message::Calculator(last.1),
            Cap::Small,
            27,
        ))) {
            line = line.push(if constants_row {
                column![Space::new().height(16), key]
                    .width(Length::Fill)
                    .into()
            } else {
                key
            });
        }
        let line = line.spacing(5);
        keys = keys.push(line);
    }
    keys.push(
        row![
            Space::new().width(Length::Fill),
            letter('V'),
            letter('W'),
            letter('X'),
            letter('Y'),
            letter('Z'),
            container(cap_body(
                icon::draw(Icon::Space, 18.0, CASE),
                Message::Calculator(Calc::Key(" ")),
                Cap::Small,
                27
            ))
            .width(Length::FillPortion(2)),
            Space::new().width(Length::Fill),
        ]
        .spacing(5),
    )
    .into()
}

fn letter(letter: char) -> Element<'static, Message> {
    let style = if matches!(letter, 'X' | 'Y' | 'Z') {
        Cap::SmallDigit
    } else {
        Cap::Small
    };
    cap(
        letter.to_string(),
        Message::Calculator(Calc::Letter(letter.to_ascii_lowercase())),
        style,
        27,
    )
}

#[derive(Clone, Copy)]
enum Cap {
    White,
    Small,
    Digit,
    SmallDigit,
    Pad,
    Select,
    Red,
    Armed,
}

fn cap(
    label: impl Into<String>,
    action: Message,
    cap: Cap,
    height: u32,
) -> Element<'static, Message> {
    let label = label.into();
    let size = match cap {
        Cap::Digit if label.chars().count() == 1 => 24,
        Cap::Small | Cap::SmallDigit => 14,
        _ => 16,
    };
    cap_body(text(label).font(SEMIBOLD).size(size), action, cap, height)
}

fn cap_body(
    body: impl Into<Element<'static, Message>>,
    action: Message,
    cap: Cap,
    height: u32,
) -> Element<'static, Message> {
    button(
        container(body)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fill)
    .height(height)
    .padding([0, 1])
    .on_press(action)
    .style(move |_, status| cap_style(cap, status))
    .into()
}

fn legend_cap(
    calc: &Calculator,
    label: &'static str,
    default: Calc,
    second: Option<(&'static str, Calc)>,
    appearance: Cap,
    height: u32,
) -> Element<'static, Message> {
    let legend = second.as_ref().map_or("", |(label, _)| label);
    let action = if calc.ctrl {
        second.map_or(default, |(_, action)| action)
    } else {
        default
    };
    column![
        container(text(legend).font(SEMIBOLD).size(11).color(if calc.ctrl {
            Color::WHITE
        } else {
            LEGEND
        }))
        .center_x(Length::Fill)
        .height(16),
        cap(label, Message::Calculator(action), appearance, height),
    ]
    .width(Length::Fill)
    .into()
}

fn cap_style(cap: Cap, status: button::Status) -> button::Style {
    let (base, ink, edge) = match cap {
        Cap::Digit | Cap::SmallDigit => (DIGIT, IVORY, color!(0x828988)),
        Cap::Red => (RED, Color::WHITE, color!(0xf27382)),
        Cap::Armed => (color!(0xaf2136), Color::WHITE, color!(0xffb0b7)),
        Cap::Pad => (IVORY, CASE, Color::TRANSPARENT),
        Cap::Select => (color!(0xdce9da), CASE, color!(0x6a8474)),
        Cap::White | Cap::Small => (IVORY, CASE, color!(0xd0cec2)),
    };
    let fill = if status == button::Status::Active {
        base
    } else {
        Color {
            r: (base.r * 0.86 + 0.07).clamp(0.0, 1.0),
            g: base.g * 0.86 + 0.09,
            b: base.b * 0.86 + 0.08,
            a: 1.0,
        }
    };
    button::Style {
        background: Some(fill.into()),
        text_color: ink,
        border: Border::default()
            .color(edge)
            .width(if matches!(cap, Cap::Pad) { 0.0 } else { 1.0 })
            .rounded(if matches!(cap, Cap::Select) { 10 } else { 5 }),
        ..Default::default()
    }
}

fn render_calc_row<'a>(calc_row: &'a CalcRow, p: UiPalette) -> Element<'a, Message> {
    match calc_row {
        CalcRow::Request { prompt, answer } => text(format!("{prompt}: {answer}"))
            .font(CODE)
            .size(13)
            .color(p.muted)
            .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
            .width(Length::Fill)
            .into(),
        CalcRow::Text(line) => text(line)
            .font(CODE)
            .size(14)
            .color(p.text)
            .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
            .width(Length::Fill)
            .into(),
        CalcRow::Math(value) => {
            if matches!(value.parts.as_slice(), [math::Part::Text { .. }]) {
                text(&value.text)
                    .font(CODE)
                    .size(15)
                    .color(p.text)
                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                    .width(Length::Fill)
                    .into()
            } else {
                math::scroll_formula(math::display_parts(&value.parts, &value.text, 16))
            }
        }
    }
}

fn log(app: &App, p: UiPalette) -> Element<'_, Message> {
    let calc = &app.calculator;
    let mut history = column![].width(Length::Fill);
    if let Some(req) = &calc.pending_request {
        let kind_hint = if req.is_string {
            format!("Zeichenkette → {}", req.variable)
        } else {
            format!("Ausdruck → {}", req.variable)
        };
        let mut prompt_box = column![
            text(&req.expression).font(CODE).size(12).color(p.green),
        ]
        .spacing(6)
        .padding([10, 14]);
        for prior in &req.partial_rows {
            prompt_box = prompt_box.push(render_calc_row(prior, p));
        }
        prompt_box = prompt_box
            .push(
                row![
                    text(&req.prompt)
                        .font(SEMIBOLD)
                        .size(14)
                        .color(p.text)
                        .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                        .width(Length::Fill),
                    text(kind_hint).font(CODE).size(12).color(p.muted),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .push(
                row![
                    text_input("Wert eingeben", &req.answer_input)
                        .id(PROMPT_INPUT_ID)
                        .font(CODE)
                        .size(14)
                        .padding([6, 10])
                        .on_input(|s| Message::Calculator(Calc::PromptChanged(s)))
                        .on_submit(Message::Calculator(Calc::PromptSubmit)),
                    action("OK", Message::Calculator(Calc::PromptSubmit), true, p),
                    quiet_action("Abbrechen", Message::Calculator(Calc::PromptCancel), p),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        history = history
            .push(
                container(prompt_box)
                    .width(Length::Fill)
                    .style(move |_| container::background(p.tint)),
            )
            .push(divider(p.border));
    }
    if let Some(palette) = calc.palette {
        history = history.push(command_palette(app, palette, p));
    }
    if let Some(error) = &calc.error {
        history = history.push(
            container(text(error.to_string()).size(14).color(p.danger))
                .width(Length::Fill)
                .padding([10, 14]),
        );
    }
    if calc.results.is_empty() && calc.palette.is_none() && calc.pending_request.is_none() {
        history = history.push(
            column![
                text("Noch keine Berechnung")
                    .font(SEMIBOLD)
                    .size(20)
                    .color(p.text),
                text(
                    "Gib einen Ausdruck ein (z. B. solve(x^2=4,x)), definiere Funktionen oder ruf Programme aus Bibliothek und Entwürfen auf."
                )
                .size(15)
                .color(p.muted),
                row![
                    quiet_action(
                        "Beispiel  1/2 + 1/4",
                        Message::Calculator(Calc::Reuse("1/2 + 1/4".into())),
                        p,
                    ),
                    quiet_action(
                        "CAS  solve(x^2-5*x+6=0,x)",
                        Message::Calculator(Calc::Reuse("solve(x^2-5*x+6=0,x)".into())),
                        p,
                    ),
                    quiet_action(
                        "Integral  ∫(x^2,x,0,3)",
                        Message::Calculator(Calc::Reuse("integral(x^2,x,0,3)".into())),
                        p,
                    ),
                ]
                .spacing(8),
            ]
            .spacing(8)
            .padding(17),
        );
    }
    for (index, entry) in calc.results.iter().enumerate() {
        let mut result = column![
            button(text(&entry.input).font(CODE).size(12))
                .on_press(Message::Calculator(Calc::Reuse(entry.input.clone())))
                .padding([2, 0])
                .style(move |_, status| button_style(Tone::Quiet, status, p)),
        ]
        .spacing(4);
        for row_item in &entry.rows {
            result = result.push(render_calc_row(row_item, p));
        }
        history = history
            .push(
                container(result.padding([10, 14]))
                    .width(Length::Fill)
                    .clip(true)
                    .style(move |_| {
                        container::background(if index == 0 { p.tint } else { p.panel })
                    }),
            )
            .push(divider(p.border));
    }
    let has_session_state = !calc.session.globals.is_empty()
        || !calc.session.user_routines.is_empty()
        || calc.answer.is_some();
    let title = row![
        text("Verlauf")
            .font(SEMIBOLD)
            .size(19)
            .color(p.text)
            .width(Length::Fill),
    ]
    .extend(
        has_session_state.then(|| quiet_action("Zurücksetzen", Message::Calculator(Calc::ResetSession), p)),
    )
    .extend(
        (!calc.results.is_empty())
            .then(|| quiet_action("Leeren", Message::Calculator(Calc::ClearHistory), p)),
    )
    .extend(
        calc.cancel
            .as_ref()
            .map(|_| quiet_action("Abbrechen", Message::Calculator(Calc::Stop), p)),
    )
    .spacing(6)
    .align_y(Alignment::Center)
    .padding([10, 17]);
    panel(
        column![
            title,
            divider(p.border),
            scrollable(history).height(Length::Fill)
        ],
        p.panel,
        p.border,
        8,
    )
    .height(Length::Fill)
    .width(Length::Fill)
    .clip(true)
    .into()
}

fn command_palette(app: &App, palette: Palette, p: UiPalette) -> Element<'_, Message> {
    let trig_title = match app.calculator.session.settings.angle_mode {
        ti_basic::AngleMode::Radian => "Trigonometrie (RAD)",
        ti_basic::AngleMode::Degree => "Trigonometrie (DEG)",
        ti_basic::AngleMode::Gradian => "Trigonometrie (GRAD)",
    };
    let (title, items): (_, &[(&str, &str)]) = match palette {
        Palette::Commands => (
            "CAS-Befehle",
            &[
                ("solve", "solve("),
                ("cSolve", "cSolve("),
                ("factor", "factor("),
                ("cFactor", "cFactor("),
                ("expand", "expand("),
                ("zeros", "zeros("),
                ("linSolve", "linSolve("),
                ("nSolve", "nSolve("),
                ("propFrac", "propFrac("),
                ("comDenom", "comDenom("),
                ("d/dx", "derivative("),
                ("∫", "integral("),
                ("limit", "limit("),
                ("taylor", "taylor("),
                ("∑", "∑("),
                ("∏", "∏("),
                ("det", "det("),
                ("rref", "rref("),
                ("simult", "simult("),
                ("eigVl", "eigVl("),
                ("dotP", "dotP("),
                ("crossP", "crossP("),
                ("exact", "exact("),
                ("approx", "approx("),
            ],
        ),
        Palette::Definitions => ("Variablen, Entwürfe & Bibliothek", &[]),
        Palette::Trig => (
            trig_title,
            &[
                ("sin", "sin("),
                ("cos", "cos("),
                ("tan", "tan("),
                ("arcsin", "arcsin("),
                ("arccos", "arccos("),
                ("arctan", "arctan("),
                ("sinh", "sinh("),
                ("cosh", "cosh("),
                ("tanh", "tanh("),
            ],
        ),
        Palette::Symbols => (
            "CAS-Zeichen & Operatoren",
            &[
                ("π", "π"),
                ("ℯ", "ℯ"),
                ("𝐢", "𝐢"),
                ("∞", "∞"),
                ("|", " | "),
                (":=", ":="),
                ("→", "→"),
                ("≤", "≤"),
                ("≥", "≥"),
                ("≠", "≠"),
                ("<", "<"),
                (">", ">"),
                ("!", "!"),
                ("°", "°"),
                ("▶Approx", "▶Approx"),
            ],
        ),
        Palette::Relations => (
            "Vergleiche und Bedingungen",
            &[
                ("=", "="),
                ("≠", "≠"),
                ("<", "<"),
                ("≤", "≤"),
                (">", ">"),
                ("≥", "≥"),
                ("|", " | "),
            ],
        ),
        Palette::Constants => (
            "Konstanten und Winkel",
            &[
                ("π", "π"),
                ("ℯ", "ℯ"),
                ("ⅈ", "ⅈ"),
                ("∞", "∞"),
                ("−∞", "−∞"),
                ("°", "°"),
                ("undef", "undef"),
            ],
        ),
        Palette::Structures => (
            "Listen und Matrizen",
            &[
                ("{", "{"),
                ("}", "}"),
                ("[", "["),
                ("]", "]"),
                (",", ","),
                (";", ";"),
                ("transpose", "transpose("),
                ("identity", "identity("),
                ("newMat", "newMat("),
            ],
        ),
    };
    let title = row![
        text(title)
            .font(SEMIBOLD)
            .size(17)
            .color(p.text)
            .width(Length::Fill),
        quiet_action("Schließen", Message::Calculator(Calc::Palette(palette)), p),
    ]
    .spacing(5)
    .align_y(Alignment::Center);
    let mut commands = column![title].spacing(9).padding([9, 14]);
    if palette == Palette::Definitions {
        let mut any = false;
        let vars = app.calculator.session.variables();
        let inline_routines = app.calculator.session.routine_signatures();
        if !vars.is_empty() || !inline_routines.is_empty() {
            any = true;
            commands = commands.push(text("Sitzung").font(SEMIBOLD).size(13).color(p.muted));
            for (vname, vval) in vars {
                commands = commands.push(quiet_action(
                    format!("{vname} = {vval}"),
                    Message::Calculator(Calc::Insert(vname)),
                    p,
                ));
            }
            for (rname, rsig) in inline_routines {
                commands = commands.push(quiet_action(
                    rsig,
                    Message::Calculator(Calc::Insert(format!("{rname}("))),
                    p,
                ));
            }
        }
        let callable = app.cached_callable_programs();
        if !callable.is_empty() {
            any = true;
            commands = commands.push(
                text("Dokumente & Bibliothek")
                    .font(SEMIBOLD)
                    .size(13)
                    .color(p.muted),
            );
            for item in callable {
                let insert_prefix = item
                    .call
                    .split_once('(')
                    .map_or_else(|| format!("{}(", item.name), |(head, _)| format!("{head}("));
                let label = format!("{}  —  {}", item.call, item.document);
                commands = commands.push(quiet_action(
                    label,
                    Message::Calculator(Calc::Insert(insert_prefix)),
                    p,
                ));
            }
        }
        if !any {
            commands = commands.push(
                text("Öffne eine TNS-Datei oder definiere Funktionen mit Define f(x)=... oder f(x):=...")
                    .size(14)
                    .color(p.muted),
            );
        }
    } else {
        for line in items.chunks(4) {
            commands = commands.push(
                Row::with_children(line.iter().map(|(label, value)| {
                    action(
                        *label,
                        Message::Calculator(Calc::Insert((*value).to_owned())),
                        false,
                        p,
                    )
                }))
                .spacing(5),
            );
        }
    }
    column![
        container(commands)
            .width(Length::Fill)
            .style(move |_| container::background(p.tint)),
        divider(p.border),
    ]
    .into()
}

pub fn variables_view(app: &App, p: UiPalette) -> Element<'_, Message> {
    let session = &app.calculator.session;
    let vars = session.variables();
    let routines = session.routines();
    let has_single = session.has_single_letter_variables();
    let has_any = !vars.is_empty() || !routines.is_empty() || session.ans.is_some();

    let subtitle = format!(
        "{} {} · {} {}",
        vars.len(),
        if vars.len() == 1 { "Variable" } else { "Variablen" },
        routines.len(),
        if routines.len() == 1 {
            "Funktion"
        } else {
            "Funktionen"
        }
    );

    let header = row![
        heading("Variablen und Funktionen", subtitle, p),
        action(
            "Zum Rechner",
            Message::Page(Page::Calculator),
            false,
            p,
        ),
        action_if(
            "a–z löschen",
            has_single.then_some(Message::Calculator(Calc::DeleteSingleLetterVars)),
            false,
            p,
        ),
        action_if(
            "Alles löschen",
            has_any.then_some(Message::Calculator(Calc::ClearRegister)),
            false,
            p,
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut vars_col = column![
        container(
            row![
                text("Globale Variablen")
                    .font(SEMIBOLD)
                    .size(16)
                    .color(p.text)
                    .width(Length::Fill),
                text(format!("{}", vars.len()))
                    .size(13)
                    .color(p.muted),
            ]
            .align_y(Alignment::Center),
        )
        .padding([11, 16]),
        divider(p.border),
    ]
    .width(Length::Fill);

    if vars.is_empty() {
        vars_col = vars_col.push(
            container(
                text("Keine globalen Variablen gespeichert (z. B. a := 5 oder g := 9.81).")
                    .size(14)
                    .color(p.muted),
            )
            .padding([16, 16]),
        );
    } else {
        for (idx, (name, value)) in vars.into_iter().enumerate() {
            if idx > 0 {
                vars_col = vars_col.push(divider(p.border.scale_alpha(0.65)));
            }
            let entry_row = row![
                text(name.clone())
                    .font(CODE)
                    .size(14)
                    .color(p.green)
                    .width(140),
                text(value)
                    .font(CODE)
                    .size(14)
                    .color(p.text)
                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                    .width(Length::Fill),
                quiet_action(
                    "Löschen",
                    Message::Calculator(Calc::DeleteVariable(name)),
                    p,
                ),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .padding([10, 16]);
            vars_col = vars_col.push(entry_row);
        }
    }

    let mut routines_col = column![
        container(
            row![
                text("Definierte Funktionen")
                    .font(SEMIBOLD)
                    .size(16)
                    .color(p.text)
                    .width(Length::Fill),
                text(format!("{}", routines.len()))
                    .size(13)
                    .color(p.muted),
            ]
            .align_y(Alignment::Center),
        )
        .padding([11, 16]),
        divider(p.border),
    ]
    .width(Length::Fill);

    if routines.is_empty() {
        routines_col = routines_col.push(
            container(
                text("Keine benutzerdefinierten Funktionen gespeichert (z. B. f(x) := x^2 + 1).")
                    .size(14)
                    .color(p.muted),
            )
            .padding([16, 16]),
        );
    } else {
        for (idx, routine) in routines.into_iter().enumerate() {
            if idx > 0 {
                routines_col = routines_col.push(divider(p.border.scale_alpha(0.65)));
            }
            let r_name = routine.name.clone();
            let preview = ti_basic::format_routine_preview(routine);
            let entry_row = row![
                text(routine.signature())
                    .font(CODE)
                    .size(14)
                    .color(p.green)
                    .width(180),
                text(preview)
                    .font(CODE)
                    .size(14)
                    .color(p.text)
                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                    .width(Length::Fill),
                quiet_action(
                    "Löschen",
                    Message::Calculator(Calc::DeleteRoutine(r_name)),
                    p,
                ),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .padding([10, 16]);
            routines_col = routines_col.push(entry_row);
        }
    }

    let body = scrollable(
        column![
            panel(vars_col, p.panel, p.border, 8).width(Length::Fill),
            panel(routines_col, p.panel, p.border, 8).width(Length::Fill),
        ]
        .spacing(14)
        .width(Length::Fill),
    )
    .height(Length::Fill)
    .width(Length::Fill);

    content(column![header, body])
}
