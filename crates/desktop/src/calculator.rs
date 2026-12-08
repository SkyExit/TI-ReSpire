use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use iced::Task;
use iced::widget::text_editor::{self, Edit, Motion};
use ti_basic::{CalcMode, Diagnostic, Limits, OutputEvent, RunOutcome, Session, Value, run_in_session};
use ti_library::{
    CalculatorHistoryEntry, CalculatorHistoryRow, CalculatorSessionState, MAX_CALCULATOR_HISTORY,
};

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
pub enum CalcRow {
    Request { prompt: String, answer: String },
    Text(String),
    Math(CalcValue),
}

#[derive(Debug, Clone)]
pub struct CalcEntry {
    pub input: String,
    pub input_parts: Vec<math::Part>,
    pub rows: Vec<CalcRow>,
}

impl CalcEntry {
    pub fn new(input: String, rows: Vec<CalcRow>) -> Self {
        let input_parts = math::layout(&input);
        Self {
            input,
            input_parts,
            rows,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PendingRequest {
    pub expression: String,
    pub prompt: String,
    pub variable: String,
    pub is_string: bool,
    pub collected_inputs: Vec<String>,
    pub partial_rows: Vec<CalcRow>,
    pub answer_input: String,
    pub approx_override: bool,
}

#[derive(Debug, Clone)]
pub struct CalcOutput {
    pub generation: u64,
    pub input: String,
    pub rows: Vec<CalcRow>,
    pub answer: Option<String>,
    pub error: Option<Diagnostic>,
    pub session: Option<Session>,
    pub need_input: Option<PendingRequest>,
}

pub fn rows_from_execution(
    output: &ti_basic::Execution,
    include_done: bool,
) -> (Vec<CalcRow>, Option<String>) {
    let mut rows = Vec::new();
    for event in &output.events {
        match event {
            OutputEvent::Request { prompt, input, .. } => {
                rows.push(CalcRow::Request {
                    prompt: prompt.clone(),
                    answer: input.clone(),
                });
            }
            OutputEvent::Disp(values) => {
                for val in values {
                    match val {
                        Value::Text(s) => {
                            for line in s.split('\n') {
                                rows.push(CalcRow::Text(line.to_owned()));
                            }
                        }
                        other => rows.push(CalcRow::Math(CalcValue::new(other.to_string()))),
                    }
                }
            }
        }
    }
    let answer = output.result.as_ref().map(ToString::to_string);
    if let Some(ref value) = answer {
        if matches!(output.result, Some(Value::Text(_))) {
            for line in value.split('\n') {
                rows.push(CalcRow::Text(line.to_owned()));
            }
        } else {
            rows.push(CalcRow::Math(CalcValue::new(value.clone())));
        }
    }
    if include_done && rows.is_empty() {
        rows.push(CalcRow::Text("Fertig".into()));
    }
    (rows, answer)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Palette {
    Commands,
    Definitions,
    Trig,
    Symbols,
    Relations,
    Constants,
    Structures,
}

#[derive(Debug, Clone)]
pub enum Action {
    Input(text_editor::Action),
    Key(&'static str),
    Insert(String),
    Fraction,
    NthRoot,
    FocusOperand(Range<usize>),
    SelectFraction(Range<usize>),
    NextHole(bool),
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
    DeleteVariable(String),
    DeleteRoutine(String),
    DeleteSingleLetterVars,
    ClearRegister,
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
    pub edited_since_run: bool,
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
        if let Some((column, hole)) = expression
            .char_indices()
            .find(|&(_, ch)| matches!(ch, '□' | '?'))
        {
            self.select(column..column + hole.len_utf8());
        }
    }

    pub fn push_entry(&mut self, input: String, rows: Vec<CalcRow>, answer: Option<String>) {
        if let Some(answer) = answer {
            self.answer = Some(answer);
        }
        if !rows.is_empty() {
            self.results.insert(0, CalcEntry::new(input, rows));
            self.results.truncate(MAX_CALCULATOR_HISTORY);
        }
    }

    pub fn load_session(&mut self, state: &CalculatorSessionState) {
        self.session = state.to_session();
        self.answer = self.session.ans.as_ref().map(ToString::to_string);
    }

    pub fn to_session_state(&self) -> CalculatorSessionState {
        CalculatorSessionState::from_session(&self.session)
    }

    pub fn load_history(&mut self, entries: Vec<CalculatorHistoryEntry>) {
        self.results = entries
            .into_iter()
            .take(MAX_CALCULATOR_HISTORY)
            .map(|entry| {
                let rows = entry
                    .rows
                    .into_iter()
                    .map(|row| match row {
                        CalculatorHistoryRow::Request { prompt, answer } => {
                            CalcRow::Request { prompt, answer }
                        }
                        CalculatorHistoryRow::Text { text } => CalcRow::Text(text),
                        CalculatorHistoryRow::Math { text } => CalcRow::Math(CalcValue::new(text)),
                    })
                    .collect();
                CalcEntry::new(entry.input, rows)
            })
            .collect();
    }

    pub fn to_history(&self) -> Vec<CalculatorHistoryEntry> {
        self.results
            .iter()
            .take(MAX_CALCULATOR_HISTORY)
            .map(|entry| CalculatorHistoryEntry {
                input: entry.input.clone(),
                rows: entry
                    .rows
                    .iter()
                    .map(|row| match row {
                        CalcRow::Request { prompt, answer } => CalculatorHistoryRow::Request {
                            prompt: prompt.clone(),
                            answer: answer.clone(),
                        },
                        CalcRow::Text(text) => CalculatorHistoryRow::Text { text: text.clone() },
                        CalcRow::Math(val) => CalculatorHistoryRow::Math {
                            text: val.text.clone(),
                        },
                    })
                    .collect(),
            })
            .collect()
    }

    fn replace(&mut self, value: &str) {
        self.input = text_editor::Content::with_text(value);
        self.input.perform(text_editor::Action::Move(Motion::End));
        self.error = None;
        self.edited_since_run = true;
        self.refresh_preview();
    }

    fn edit(&mut self, action: text_editor::Action) {
        let is_edit = action.is_edit();
        if is_edit {
            self.error = None;
            self.history = None;
            self.edited_since_run = true;
            self.ctrl = false;
            self.shift = false;
            if let text_editor::Action::Edit(Edit::Backspace | Edit::Delete) = action
                && self.delete_math(matches!(action, text_editor::Action::Edit(Edit::Backspace)))
            {
                return;
            }
        }
        self.input.perform(action);
        if is_edit {
            self.refresh_preview();
        }
    }

    fn insert(&mut self, value: String) {
        self.edit(text_editor::Action::Edit(Edit::Paste(Arc::new(value))));
    }

    pub fn selection(&self) -> Range<usize> {
        let cursor = self.input.cursor();
        let end = cursor.position.column;
        let start = cursor.selection.map_or(end, |position| position.column);
        start.min(end)..start.max(end)
    }

    fn select(&mut self, range: Range<usize>) {
        let position = |column| text_editor::Position { line: 0, column };
        self.input.move_to(text_editor::Cursor {
            position: position(range.end),
            selection: (!range.is_empty()).then(|| position(range.start)),
        });
    }

    fn focus_operand(&mut self, range: Range<usize>) {
        let source = self.expression();
        if let Some(value) = source.get(range.clone()) {
            self.select(if math::is_hole(value) {
                range
            } else {
                range.end..range.end
            });
        }
    }

    fn delete_math(&mut self, backward: bool) -> bool {
        let source = self.expression();
        let selection = self.selection();
        let explicit = !selection.is_empty();
        let at = selection.start;
        let deleted = if explicit {
            selection
        } else if backward {
            let Some(ch) = source
                .get(..at)
                .and_then(|before| before.chars().next_back())
            else {
                return false;
            };
            at - ch.len_utf8()..at
        } else {
            let Some(ch) = source.get(at..).and_then(|after| after.chars().next()) else {
                return false;
            };
            at..at + ch.len_utf8()
        };
        if let Some(fraction) =
            math::protected_fraction(&self.preview_parts, deleted.clone(), explicit)
        {
            self.select(fraction);
            return true;
        }
        let whole_fraction = explicit && math::is_fraction(&self.preview_parts, &deleted);
        let whole_operand =
            math::operand_at(&self.preview_parts, &deleted).as_ref() == Some(&deleted);
        if whole_fraction || whole_operand {
            if deleted.len() == source.len() {
                self.replace("");
            } else {
                self.select(deleted.clone());
                self.insert(math::HOLE.to_owned());
                self.select(deleted.start..deleted.start + math::HOLE.len());
            }
            return true;
        }
        false
    }

    fn insert_template(&mut self, root: bool) {
        let source = self.expression();
        let mut range = self.selection();
        if range.is_empty() {
            let stop = range.start;
            let start =
                math::operand_at(&self.preview_parts, &range).map_or(0, |operand| operand.start);
            if let Some(prefix) = source.get(start..stop)
                && let Some(expr) = ti_basic::expression_layout(prefix).pop()
                && expr.span.end == prefix.trim_end().len()
                && !expr.span.is_empty()
            {
                range = start + expr.span.start..stop;
            }
        }
        let Some(value) = source.get(range.clone()) else {
            return;
        };
        let term = if math::is_hole(value) {
            math::HOLE
        } else {
            value
        };
        let template = if root {
            format!("root({term},{})", math::HOLE)
        } else {
            format!("({term})/({})", math::HOLE)
        };
        let hole = if math::is_hole(term) {
            template.find(math::HOLE)
        } else {
            template.rfind(math::HOLE)
        }
        .expect("templates contain a placeholder");
        self.select(range.clone());
        self.insert(template);
        self.select(range.start + hole..range.start + hole + math::HOLE.len());
    }

    fn next_hole(&mut self, backward: bool) {
        let selected = self.selection();
        let source = self.expression();
        let holes = || {
            source
                .match_indices(math::HOLE)
                .map(|(start, hole)| start..start + hole.len())
        };
        let next = if backward {
            holes()
                .take_while(|hole| hole.end <= selected.start)
                .last()
                .or_else(|| holes().last())
        } else {
            holes()
                .find(|hole| hole.start >= selected.end)
                .or_else(|| holes().next())
        };
        if let Some(hole) = next {
            self.select(hole);
        }
    }

    fn command_history_indices(&self) -> Vec<usize> {
        let mut indices = Vec::new();
        let mut last_cmd: Option<&str> = None;
        for (idx, entry) in self.results.iter().enumerate() {
            let cmd = entry.input.trim();
            if cmd.is_empty() || last_cmd == Some(cmd) {
                continue;
            }
            last_cmd = Some(cmd);
            indices.push(idx);
        }
        indices
    }

    fn browse_history(&mut self, older: bool) {
        let cmds = self.command_history_indices();
        if cmds.is_empty() {
            return;
        }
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
        if let Some(&result_idx) = cmds.get(next)
            && let Some(entry) = self.results.get(result_idx)
        {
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
            Action::Fraction | Action::NthRoot => {
                calc.insert_template(matches!(action, Action::NthRoot));
            }
            Action::FocusOperand(range) => calc.focus_operand(range),
            Action::NextHole(backward) => calc.next_hole(backward),
            Action::SelectFraction(range) => {
                if math::is_fraction(&calc.preview_parts, &range) {
                    calc.select(range);
                }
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
            Action::History(older) => {
                if let Some(range) = math::fraction_operand(
                    &calc.preview_parts,
                    calc.input.cursor().position.column,
                    older,
                ) {
                    calc.focus_operand(range);
                } else {
                    calc.browse_history(older);
                }
            }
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
                let at = calc.selection().end;
                calc.select(at..at);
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
                self.save_calculator_session();
                return Task::none();
            }
            Action::CycleCalcMode => {
                calc.session.settings.calc_mode = calc.session.settings.calc_mode.cycle();
                self.save_calculator_session();
                return Task::none();
            }
            Action::CycleComplexFormat => {
                calc.session.settings.complex_format = calc.session.settings.complex_format.cycle();
                self.save_calculator_session();
                return Task::none();
            }
            Action::ResetSession => {
                calc.session.reset();
                calc.answer = None;
                calc.error = None;
                calc.pending_request = None;
                self.save_calculator_session();
                return Task::none();
            }
            Action::DeleteVariable(name) => {
                calc.session.delete_variable(&name);
                self.save_calculator_session();
                return Task::none();
            }
            Action::DeleteRoutine(name) => {
                calc.session.delete_routine(&name);
                self.save_calculator_session();
                return Task::none();
            }
            Action::DeleteSingleLetterVars => {
                calc.session.delete_single_letter_variables();
                self.save_calculator_session();
                return Task::none();
            }
            Action::ClearRegister => {
                calc.session.clear_register();
                calc.answer = None;
                self.save_calculator_session();
                return Task::none();
            }
            Action::ClearHistory => {
                calc.results.clear();
                calc.history = None;
                self.save_calculator_history();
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
                return Task::batch([
                    self.run_calculator_with(input, approx, Vec::new()),
                    iced::widget::operation::focus(INPUT_ID),
                ]);
            }
            Action::RunApprox => {
                let input = calc.expression();
                return Task::batch([
                    self.run_calculator_with(input, true, Vec::new()),
                    iced::widget::operation::focus(INPUT_ID),
                ]);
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
        if collected_inputs.is_empty() {
            calc.replace("");
        }
        calc.cancel = Some(Arc::clone(&cancel));
        calc.generation += 1;
        calc.error = None;
        calc.edited_since_run = false;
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
                        let (rows, answer) = rows_from_execution(&output, true);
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
                    Ok(RunOutcome::NeedsInput { prompt, partial }) => {
                        let (partial_rows, _) = rows_from_execution(&partial, false);
                        Message::Output(CalcOutput {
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
                                partial_rows,
                                answer_input: String::new(),
                                approx_override,
                            }),
                        })
                    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_both_levels_and_selects_nested_fraction_before_removing_it() {
        let mut calc = Calculator::default();
        calc.insert_template(false);
        assert_eq!(calc.expression(), "(□)/(□)");
        calc.insert("1".into());
        calc.next_hole(false);
        calc.insert_template(false);
        calc.insert("2".into());
        calc.next_hole(false);
        calc.insert("3".into());
        assert_eq!(calc.expression(), "(1)/((2)/(3))");

        let source = calc.expression();
        let inner = source.find("(2)").unwrap()..source.len() - 1;
        calc.select(inner.end..inner.end);
        let backspace = || text_editor::Action::Edit(Edit::Backspace);
        calc.edit(backspace());
        assert_eq!(calc.expression(), source);
        assert_eq!(calc.selection(), inner);
        calc.edit(backspace());
        assert_eq!(calc.expression(), "(1)/(□)");
        calc.insert("4".into());
        assert_eq!(
            ti_basic::evaluate(&calc.expression()).unwrap().to_string(),
            "1/4"
        );
    }

    #[test]
    fn tracks_utf8_slots_and_protects_the_fraction_bar() {
        let mut calc = Calculator::default();
        calc.replace("(π)/(2)");
        let at = calc.expression().find('/').unwrap();
        calc.select(at..at);
        calc.edit(text_editor::Action::Edit(Edit::Delete));
        assert_eq!(calc.expression().get(calc.selection()), Some("(π)/(2)"));
        calc.edit(text_editor::Action::Edit(Edit::Delete));
        assert_eq!(calc.expression(), "");
    }

    #[test]
    fn nth_root_template_has_two_editable_slots() {
        let mut calc = Calculator::default();
        calc.insert_template(true);
        calc.insert("-8".into());
        calc.next_hole(false);
        calc.insert("3".into());
        assert_eq!(calc.expression(), "root(-8,3)");
        assert_eq!(
            ti_basic::evaluate(&calc.expression()).unwrap().to_string(),
            "-2"
        );
    }

    #[test]
    fn rows_from_execution_lists_requests_and_strings_per_line_in_one_register() {
        let exec = ti_basic::Execution {
            result: None,
            display: vec![vec![Value::Text("Ergebnis [m/s]".into()), Value::Text("x=42".into())]],
            events: vec![
                OutputEvent::Request {
                    prompt: "Delta-v [m/s]".into(),
                    variable: "eing".into(),
                    input: "x".into(),
                    value: Value::Text("x".into()),
                },
                OutputEvent::Request {
                    prompt: "Spezifischer Impuls [s]".into(),
                    variable: "eing".into(),
                    input: "300".into(),
                    value: Value::Text("300".into()),
                },
                OutputEvent::Disp(vec![
                    Value::Text("Ergebnis [m/s]".into()),
                    Value::Text("x=42".into()),
                ]),
            ],
        };
        let (rows, answer) = rows_from_execution(&exec, true);
        assert!(answer.is_none());
        assert_eq!(rows.len(), 4);
        assert!(matches!(
            &rows[0],
            CalcRow::Request { prompt, answer } if prompt == "Delta-v [m/s]" && answer == "x"
        ));
        assert!(matches!(
            &rows[1],
            CalcRow::Request { prompt, answer } if prompt == "Spezifischer Impuls [s]" && answer == "300"
        ));
        assert!(matches!(&rows[2], CalcRow::Text(s) if s == "Ergebnis [m/s]"));
        assert!(matches!(&rows[3], CalcRow::Text(s) if s == "x=42"));
    }

    #[test]
    fn calculator_keeps_last_50_registers_and_roundtrips_history() {
        let mut calc = Calculator::default();
        for i in 0..55 {
            calc.push_entry(
                format!("f({i})"),
                vec![
                    CalcRow::Request {
                        prompt: format!("P{i}"),
                        answer: format!("{i}"),
                    },
                    CalcRow::Text(format!("Zeile {}", "a".repeat(200))),
                    CalcRow::Math(CalcValue::new(format!("{i}/2"))),
                ],
                Some(format!("{i}/2")),
            );
        }
        assert_eq!(calc.results.len(), MAX_CALCULATOR_HISTORY);
        assert_eq!(calc.results[0].input, "f(54)");
        assert_eq!(calc.results[49].input, "f(5)");

        let saved = calc.to_history();
        let mut restored = Calculator::default();
        restored.load_history(saved);
        assert_eq!(restored.results.len(), MAX_CALCULATOR_HISTORY);
        assert_eq!(restored.results[0].input, "f(54)");
        assert_eq!(restored.results[0].rows.len(), 3);
    }

    #[test]
    fn submit_clears_input_and_history_browses_only_commands() {
        let lib = tempfile::tempdir().unwrap();
        let mut app = App::test_app(lib.path());

        app.calculator.replace("1 + 2");
        let _ = app.calculate(Action::Run);
        assert_eq!(app.calculator.expression(), "");
        assert!(!app.calculator.edited_since_run);

        app.calculator.cancel = None;
        app.calculator.push_entry(
            "1 + 2".into(),
            vec![CalcRow::Math(CalcValue::new("3".into()))],
            Some("3".into()),
        );
        app.calculator.push_entry(
            "idr_schub()".into(),
            vec![
                CalcRow::Request {
                    prompt: "Druck [bar]".into(),
                    answer: "70".into(),
                },
                CalcRow::Request {
                    prompt: "Massenstrom [kg/s]".into(),
                    answer: "x".into(),
                },
                CalcRow::Math(CalcValue::new("x=123".into())),
            ],
            None,
        );
        app.calculator.push_entry(
            "idr_schub()".into(),
            vec![CalcRow::Math(CalcValue::new("x=123".into()))],
            None,
        );

        app.calculator.replace("draft");
        app.calculator.browse_history(true);
        assert_eq!(app.calculator.expression(), "idr_schub()");
        app.calculator.browse_history(true);
        // Consecutive duplicate skipped; never returns Request answers ("70" / "x")
        assert_eq!(app.calculator.expression(), "1 + 2");
        app.calculator.browse_history(false);
        assert_eq!(app.calculator.expression(), "idr_schub()");
        app.calculator.browse_history(false);
        assert_eq!(app.calculator.expression(), "draft");
    }

    #[test]
    fn register_delete_actions_preserve_history() {
        let lib = tempfile::tempdir().unwrap();
        let mut app = App::test_app(lib.path());
        app.calculator.push_entry(
            "x := 5".into(),
            vec![CalcRow::Math(CalcValue::new("5".into()))],
            Some("5".into()),
        );
        let cancel = AtomicBool::new(false);
        let _ = run_in_session(
            "x := 5 : g0 := 9.81 : f(t) := 2*t",
            &ti_basic::LibrarySet::empty(),
            &mut app.calculator.session,
            &[],
            &cancel,
            Limits::default(),
        )
        .unwrap();

        let _ = app.calculate(Action::DeleteSingleLetterVars);
        assert!(!app.calculator.session.has_single_letter_variables());
        assert_eq!(app.calculator.session.variables().len(), 1);
        assert_eq!(app.calculator.results.len(), 1);

        let _ = app.calculate(Action::DeleteRoutine("f".into()));
        assert!(app.calculator.session.routines().is_empty());

        let _ = app.calculate(Action::ClearRegister);
        assert!(app.calculator.session.variables().is_empty());
        assert!(app.calculator.answer.is_none());
        assert_eq!(app.calculator.results.len(), 1);
    }
}
