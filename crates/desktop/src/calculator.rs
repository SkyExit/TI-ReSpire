use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use iced::Task;
use iced::widget::text_editor::{self, Edit, Motion};
use ti_basic::{CalcMode, Diagnostic, Limits, RunOutcome, Session, run_in_session};

use crate::app::{App, Message};
use crate::files::FileAction;
use crate::math;

pub const INPUT_ID: &str = "calculator-input";
pub const PROMPT_INPUT_ID: &str = "calculator-prompt-input";

#[derive(Debug, Clone)]
pub struct CalcValue {
    pub text: String,
    pub parts: Vec<math::Part>,
}

impl CalcValue {
    pub fn new(text: String) -> Self {
        let parts = math::layout(&text);
        Self { text, parts }
    }
}

#[derive(Debug, Clone)]
pub struct CalcEntry {
    pub input: String,
    pub values: Vec<CalcValue>,
}

#[derive(Debug, Clone)]
pub struct PendingRequest {
    pub expression: String,
    pub prompt: String,
    pub variable: String,
    pub is_string: bool,
    pub collected_inputs: Vec<String>,
    pub answer_input: String,
    pub approx_override: bool,
}

#[derive(Debug, Clone)]
pub struct CalcOutput {
    pub generation: u64,
    pub input: String,
    pub rows: Vec<CalcValue>,
    pub answer: Option<String>,
    pub error: Option<Diagnostic>,
    pub session: Option<Session>,
    pub need_input: Option<PendingRequest>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Palette {
    Commands,
    Definitions,
    Trig,
    Symbols,
    Structures,
}

#[derive(Debug, Clone)]
pub enum Action {
    Input(text_editor::Action),
    Key(&'static str),
    Insert(String),
    Letter(char),
    Move(Motion),
    History(bool),
    Palette(Palette),
    Ctrl,
    Shift,
    Save,
    Answer,
    Delete,
    Escape,
    Run,
    RunApprox,
    Stop,
    Reuse(String),
    CycleAngleMode,
    CycleCalcMode,
    CycleComplexFormat,
    ResetSession,
    ClearHistory,
    PromptChanged(String),
    PromptSubmit,
    PromptCancel,
}

#[derive(Default)]
pub struct Calculator {
    pub input: text_editor::Content,
    pub results: Vec<CalcEntry>,
    pub answer: Option<String>,
    pub error: Option<Diagnostic>,
    pub cancel: Option<Arc<AtomicBool>>,
    pub generation: u64,
    pub ctrl: bool,
    pub shift: bool,
    pub palette: Option<Palette>,
    pub session: Session,
    pub pending_request: Option<PendingRequest>,
    preview_source: String,
    preview_parts: Vec<math::Part>,
    history: Option<(usize, String)>,
}

impl Calculator {
    pub fn expression(&self) -> String {
        self.input
            .line(0)
            .map(|line| line.text.into_owned())
            .unwrap_or_default()
    }

    pub fn preview_parts(&self) -> (&str, &[math::Part]) {
        (&self.preview_source, &self.preview_parts)
    }

    fn refresh_preview(&mut self) {
        let current = self.expression();
        if current != self.preview_source {
            self.preview_parts = if current.is_empty() {
                Vec::new()
            } else {
                math::layout(&current)
            };
            self.preview_source = current;
        }
    }

    pub fn test_expression(&mut self, expression: &str) {
        self.replace(expression);
        self.history = None;
        self.palette = None;
        if let Some(column) = expression.find('□') {
            self.input.move_to(text_editor::Cursor {
                position: text_editor::Position {
                    line: 0,
                    column: column + '□'.len_utf8(),
                },
                selection: Some(text_editor::Position { line: 0, column }),
            });
        }
    }

    pub fn push_entry(&mut self, input: String, rows: Vec<CalcValue>, answer: Option<String>) {
        if let Some(answer) = answer {
            self.answer = Some(answer);
        }
        if !rows.is_empty() {
            self.results.insert(0, CalcEntry { input, values: rows });
            self.results.truncate(24);
        }
    }

    fn replace(&mut self, value: &str) {
        self.input = text_editor::Content::with_text(value);
        self.input.perform(text_editor::Action::Move(Motion::End));
        self.error = None;
        self.refresh_preview();
    }

    fn edit(&mut self, action: text_editor::Action) {
        let is_edit = action.is_edit();
        if is_edit {
            self.error = None;
            self.history = None;
            self.ctrl = false;
            self.shift = false;
        }
        self.input.perform(action);
        if is_edit {
            self.refresh_preview();
        }
    }

    fn insert(&mut self, value: String) {
        self.edit(text_editor::Action::Edit(Edit::Paste(Arc::new(value))));
    }

    fn browse_history(&mut self, older: bool) {
        let next = match (&self.history, older) {
            (None, false) => return,
            (Some((index, _)), true) => index.saturating_add(1),
            (None, true) => 0,
            (Some((index, _)), false) if *index > 0 => index - 1,
            (Some(_), false) => {
                if let Some((_, draft)) = self.history.take() {
                    self.replace(&draft);
                }
                return;
            }
        };
        if let Some(entry) = self.results.get(next) {
            let source = entry.input.clone();
            let draft = self
                .history
                .take()
                .map_or_else(|| self.expression(), |(_, draft)| draft);
            self.history = Some((next, draft));
            self.replace(&source);
        }
    }
}

impl App {
    pub fn calculate(&mut self, action: Action) -> Task<Message> {
        let calc = &mut self.calculator;
        match action {
            Action::Input(action) => {
                let action = match action {
                    text_editor::Action::Edit(Edit::Enter) => {
                        return if calc.ctrl {
                            self.calculate(Action::RunApprox)
                        } else {
                            self.calculate(Action::Run)
                        };
                    }
                    text_editor::Action::Edit(Edit::Paste(value))
                        if value.contains(['\r', '\n']) =>
                    {
                        text_editor::Action::Edit(Edit::Paste(Arc::new(
                            value.replace(['\r', '\n'], " "),
                        )))
                    }
                    action => action,
                };
                calc.edit(action);
                return Task::none();
            }
            Action::Key(key) => calc.insert(key.to_owned()),
            Action::Insert(value) => {
                calc.insert(value);
                calc.palette = None;
            }
            Action::Reuse(source) => {
                calc.replace(&source);
                calc.history = None;
            }
            Action::Letter(letter) => {
                let letter = if calc.shift {
                    letter.to_ascii_uppercase()
                } else {
                    letter
                };
                calc.edit(text_editor::Action::Edit(Edit::Insert(letter)));
            }
            Action::Move(motion) => {
                let action = if calc.shift {
                    text_editor::Action::Select(motion)
                } else {
                    text_editor::Action::Move(motion)
                };
                calc.edit(action);
            }
            Action::History(older) => calc.browse_history(older),
            Action::Palette(palette) => {
                calc.palette = (calc.palette != Some(palette)).then_some(palette);
                calc.ctrl = false;
                return Task::none();
            }
            Action::Ctrl => calc.ctrl = !calc.ctrl,
            Action::Shift => calc.shift = !calc.shift,
            Action::Save => {
                calc.ctrl = false;
                return self.file_action(FileAction::Save(false));
            }
            Action::Answer => {
                if let Some(value) = &calc.answer {
                    calc.insert(format!("({value})"));
                }
                calc.ctrl = false;
            }
            Action::Delete if calc.ctrl => {
                calc.ctrl = false;
                calc.shift = false;
                calc.history = None;
                calc.replace("");
            }
            Action::Delete => calc.edit(text_editor::Action::Edit(Edit::Backspace)),
            Action::Escape if calc.cancel.is_none() => {
                calc.palette = None;
                calc.ctrl = false;
                calc.shift = false;
                calc.pending_request = None;
            }
            Action::Escape | Action::Stop => {
                if let Some(cancel) = &calc.cancel {
                    cancel.store(true, Ordering::Relaxed);
                }
                calc.pending_request = None;
                return Task::none();
            }
            Action::CycleAngleMode => {
                calc.session.settings.angle_mode = calc.session.settings.angle_mode.cycle();
                return Task::none();
            }
            Action::CycleCalcMode => {
                calc.session.settings.calc_mode = calc.session.settings.calc_mode.cycle();
                return Task::none();
            }
            Action::CycleComplexFormat => {
                calc.session.settings.complex_format = calc.session.settings.complex_format.cycle();
                return Task::none();
            }
            Action::ResetSession => {
                calc.session.reset();
                calc.answer = None;
                calc.error = None;
                calc.pending_request = None;
                return Task::none();
            }
            Action::ClearHistory => {
                calc.results.clear();
                calc.history = None;
                return Task::none();
            }
            Action::PromptChanged(val) => {
                if let Some(req) = &mut calc.pending_request {
                    req.answer_input = val;
                }
                return Task::none();
            }
            Action::PromptCancel => {
                calc.pending_request = None;
            }
            Action::PromptSubmit => {
                let Some(mut req) = calc.pending_request.take() else {
                    return Task::none();
                };
                let answer = std::mem::take(&mut req.answer_input);
                req.collected_inputs.push(answer);
                return self.run_calculator_with(
                    req.expression,
                    req.approx_override,
                    req.collected_inputs,
                );
            }
            Action::Run => {
                let approx = calc.ctrl;
                let input = calc.expression();
                return self.run_calculator_with(input, approx, Vec::new());
            }
            Action::RunApprox => {
                let input = calc.expression();
                return self.run_calculator_with(input, true, Vec::new());
            }
        }
        iced::widget::operation::focus(INPUT_ID)
    }

    fn run_calculator_with(
        &mut self,
        input: String,
        approx_override: bool,
        collected_inputs: Vec<String>,
    ) -> Task<Message> {
        if self.calculator.cancel.is_some() || input.trim().is_empty() {
            return Task::none();
        }
        let libraries = self.build_library_set(self.active_editor, None);
        let mut session = self.calculator.session.clone();
        let original_calc_mode = session.settings.calc_mode;
        if approx_override {
            session.settings.calc_mode = CalcMode::Approx;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let calc = &mut self.calculator;
        calc.cancel = Some(Arc::clone(&cancel));
        calc.generation += 1;
        calc.error = None;
        calc.pending_request = None;
        calc.history = None;
        calc.ctrl = false;
        calc.shift = false;
        let generation = calc.generation;
        Task::perform(
            blocking::unblock(move || {
                match run_in_session(
                    &input,
                    &libraries,
                    &mut session,
                    &collected_inputs,
                    &cancel,
                    Limits::default(),
                ) {
                    Ok(RunOutcome::Completed(output)) => {
                        if approx_override {
                            session.settings.calc_mode = original_calc_mode;
                        }
                        let mut rows: Vec<_> = output
                            .display
                            .iter()
                            .map(|values| {
                                CalcValue::new(
                                    values
                                        .iter()
                                        .map(ToString::to_string)
                                        .collect::<Vec<_>>()
                                        .join("  "),
                                )
                            })
                            .collect();
                        let answer = output.result.map(|value| value.to_string());
                        if let Some(value) = answer.clone() {
                            rows.push(CalcValue::new(value));
                        }
                        if rows.is_empty() {
                            rows.push(CalcValue::new("Fertig".into()));
                        }
                        Message::Output(CalcOutput {
                            generation,
                            input,
                            rows,
                            answer,
                            error: None,
                            session: Some(session),
                            need_input: None,
                        })
                    }
                    Ok(RunOutcome::NeedsInput { prompt, .. }) => Message::Output(CalcOutput {
                        generation,
                        input: input.clone(),
                        rows: Vec::new(),
                        answer: None,
                        error: None,
                        session: None,
                        need_input: Some(PendingRequest {
                            expression: input,
                            prompt: prompt.prompt,
                            variable: prompt.variable,
                            is_string: prompt.is_string,
                            collected_inputs,
                            answer_input: String::new(),
                            approx_override,
                        }),
                    }),
                    Err(error) => Message::Output(CalcOutput {
                        generation,
                        input,
                        rows: Vec::new(),
                        answer: None,
                        error: Some(error),
                        session: None,
                        need_input: None,
                    }),
                }
            }),
            |message| message,
        )
    }
}
