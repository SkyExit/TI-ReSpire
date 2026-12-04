use std::ops::Range;

use iced::advanced::text::highlighter::{self, Highlighter};
use iced::{Color, Font, Theme, color};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TiBasicHighlightSettings {
    pub doc_key: (u64, usize, usize),
    pub dark: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Highlight {
    Block(usize),
    Keyword,
    StringLit,
    Comment,
    Unmatched,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    If,
    For,
    While,
    Loop,
    Try,
    Func,
    Prgm,
    Dialog,
    Toolbar,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BlockEntry {
    kind: BlockKind,
    depth: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct LineState {
    stack: Vec<BlockEntry>,
    pending_if: Option<usize>,
}

pub struct TiBasicHighlighter {
    settings: TiBasicHighlightSettings,
    line_states: Vec<LineState>,
    current_line: usize,
}

impl Highlighter for TiBasicHighlighter {
    type Settings = TiBasicHighlightSettings;
    type Highlight = Highlight;
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, Highlight)>;

    fn new(settings: &Self::Settings) -> Self {
        Self {
            settings: settings.clone(),
            line_states: vec![LineState::default()],
            current_line: 0,
        }
    }

    fn update(&mut self, new_settings: &Self::Settings) {
        if &self.settings != new_settings {
            self.settings = new_settings.clone();
            self.line_states.clear();
            self.line_states.push(LineState::default());
            self.current_line = 0;
        }
    }

    fn change_line(&mut self, line: usize) {
        self.line_states.truncate(line + 1);
        self.current_line = self
            .current_line
            .min(line)
            .min(self.line_states.len().saturating_sub(1));
    }

    fn highlight_line(&mut self, line: &str) -> Self::Iterator<'_> {
        let mut state = self
            .line_states
            .get(self.current_line)
            .cloned()
            .unwrap_or_default();
        let spans = highlight_single_line(line, &mut state);
        self.current_line += 1;
        if self.line_states.len() > self.current_line {
            self.line_states[self.current_line] = state;
        } else {
            while self.line_states.len() < self.current_line {
                self.line_states.push(LineState::default());
            }
            self.line_states.push(state);
        }
        spans.into_iter()
    }

    fn current_line(&self) -> usize {
        self.current_line
    }
}

pub fn format(highlight: &Highlight, theme: &Theme) -> highlighter::Format<Font> {
    let dark = is_dark(theme);
    let col = match highlight {
        Highlight::Block(depth) => block_color(*depth, dark),
        Highlight::Keyword => {
            if dark {
                color!(0x6cd4ae)
            } else {
                color!(0x245d4e)
            }
        }
        Highlight::StringLit => {
            if dark {
                color!(0xe09f6d)
            } else {
                color!(0x9a4e1c)
            }
        }
        Highlight::Comment => {
            if dark {
                color!(0x718579)
            } else {
                color!(0x6a7a70)
            }
        }
        Highlight::Unmatched => {
            if dark {
                color!(0xff5c6a)
            } else {
                color!(0xc82838)
            }
        }
    };
    highlighter::Format {
        color: Some(col),
        font: None,
    }
}

fn is_dark(theme: &Theme) -> bool {
    let bg = theme.palette().background;
    (0.2126 * bg.r + 0.7152 * bg.g + 0.0722 * bg.b) < 0.5
}

fn block_color(depth: usize, dark: bool) -> Color {
    if dark {
        const DARK_LEVELS: [Color; 6] = [
            color!(0x6cb6ff), // sky blue
            color!(0xc792ea), // lavender
            color!(0xf2b35e), // warm gold
            color!(0x4fd1c5), // mint cyan
            color!(0xf472b6), // rose pink
            color!(0x98d86b), // lime sage
        ];
        DARK_LEVELS[depth % DARK_LEVELS.len()]
    } else {
        const LIGHT_LEVELS: [Color; 6] = [
            color!(0x1358a8), // deep cobalt
            color!(0x7b2cbf), // royal violet
            color!(0xb45309), // rich amber
            color!(0x0f766e), // deep teal
            color!(0xbe185d), // deep magenta
            color!(0x3f7d20), // forest green
        ];
        LIGHT_LEVELS[depth % LIGHT_LEVELS.len()]
    }
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_'
}

fn is_ident_cont(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '\\' | '.' | '\u{f005}')
}

fn segment_has_then(rest: &str) -> bool {
    let mut chars = rest.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '©' => break,
            '"' => {
                while let Some((_, q)) = chars.next() {
                    if q == '"' {
                        if chars.next_if(|&(_, c)| c == '"').is_some() {
                            continue;
                        }
                        break;
                    }
                }
            }
            ':' => {
                if chars.peek().is_some_and(|&(_, c)| c == '=') {
                    chars.next();
                } else {
                    break;
                }
            }
            c if is_ident_start(c) => {
                while chars.next_if(|&(_, n)| is_ident_cont(n)).is_some() {}
                let end = chars.peek().map_or(rest.len(), |&(off, _)| off);
                if rest[idx..end].eq_ignore_ascii_case("Then") {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn pop_matching(stack: &mut Vec<BlockEntry>, kind: BlockKind) -> Option<usize> {
    let pos = stack.iter().rposition(|entry| entry.kind == kind)?;
    let depth = stack[pos].depth;
    stack.truncate(pos);
    Some(depth)
}

fn highlight_single_line(line: &str, state: &mut LineState) -> Vec<(Range<usize>, Highlight)> {
    let mut spans = Vec::new();
    let mut chars = line.char_indices().peekable();
    let mut at_statement_start = true;
    let mut same_segment_then: Option<usize> = None;
    let mut current_if_pending: Option<usize> = None;

    while let Some((start, ch)) = chars.next() {
        if ch.is_whitespace() {
            continue;
        }
        if ch == '©' {
            spans.push((start..line.len(), Highlight::Comment));
            break;
        }
        if ch == '"' {
            state.pending_if = None;
            at_statement_start = false;
            while let Some((_, q)) = chars.next() {
                if q == '"' {
                    if chars.next_if(|&(_, c)| c == '"').is_some() {
                        continue;
                    }
                    break;
                }
            }
            let end = chars.peek().map_or(line.len(), |&(off, _)| off);
            spans.push((start..end, Highlight::StringLit));
            continue;
        }
        if ch == ':' {
            if chars.peek().is_some_and(|&(_, c)| c == '=') {
                chars.next();
                state.pending_if = None;
                at_statement_start = false;
            } else {
                if let Some(depth) = current_if_pending.take() {
                    state.pending_if = Some(depth);
                }
                at_statement_start = true;
                same_segment_then = None;
            }
            continue;
        }
        if is_ident_start(ch) {
            while chars.next_if(|&(_, n)| is_ident_cont(n)).is_some() {}
            let end = chars.peek().map_or(line.len(), |&(off, _)| off);
            let word = &line[start..end];

            if at_statement_start
                && let Some(depth) = state.pending_if.take()
                && word.eq_ignore_ascii_case("Then")
            {
                state.stack.push(BlockEntry {
                    kind: BlockKind::If,
                    depth,
                });
                spans.push((start..end, Highlight::Block(depth)));
                at_statement_start = false;
                continue;
            }

            let hl = classify_word(
                word,
                &line[end..],
                state,
                &mut same_segment_then,
                &mut current_if_pending,
            );
            if let Some(hl) = hl {
                spans.push((start..end, hl));
            }
            at_statement_start = false;
            continue;
        }
        state.pending_if = None;
        at_statement_start = false;
    }

    if let Some(depth) = current_if_pending {
        state.pending_if = Some(depth);
    }

    spans
}

fn classify_word(
    word: &str,
    rest: &str,
    state: &mut LineState,
    same_segment_then: &mut Option<usize>,
    current_if_pending: &mut Option<usize>,
) -> Option<Highlight> {
    let lower = word.to_ascii_lowercase();
    match lower.as_str() {
        "if" => {
            let depth = state.stack.len();
            if segment_has_then(rest) {
                state.stack.push(BlockEntry {
                    kind: BlockKind::If,
                    depth,
                });
                *same_segment_then = Some(depth);
            } else {
                *current_if_pending = Some(depth);
            }
            Some(Highlight::Block(depth))
        }
        "then" => {
            if let Some(depth) = same_segment_then.take() {
                Some(Highlight::Block(depth))
            } else if let Some(depth) = state.pending_if.take() {
                state.stack.push(BlockEntry {
                    kind: BlockKind::If,
                    depth,
                });
                Some(Highlight::Block(depth))
            } else {
                Some(Highlight::Unmatched)
            }
        }
        "elseif" => {
            if let Some(entry) = state
                .stack
                .iter()
                .rev()
                .find(|entry| entry.kind == BlockKind::If)
            {
                let depth = entry.depth;
                *same_segment_then = Some(depth);
                Some(Highlight::Block(depth))
            } else {
                Some(Highlight::Unmatched)
            }
        }
        "else" => {
            if let Some(entry) = state
                .stack
                .iter()
                .rev()
                .find(|entry| matches!(entry.kind, BlockKind::If | BlockKind::Try))
            {
                Some(Highlight::Block(entry.depth))
            } else {
                Some(Highlight::Unmatched)
            }
        }
        "endif" => pop_matching(&mut state.stack, BlockKind::If)
            .map(Highlight::Block)
            .or(Some(Highlight::Unmatched)),
        "for" | "foreach" => {
            let depth = state.stack.len();
            state.stack.push(BlockEntry {
                kind: BlockKind::For,
                depth,
            });
            Some(Highlight::Block(depth))
        }
        "endfor" => pop_matching(&mut state.stack, BlockKind::For)
            .map(Highlight::Block)
            .or(Some(Highlight::Unmatched)),
        "while" => {
            let depth = state.stack.len();
            state.stack.push(BlockEntry {
                kind: BlockKind::While,
                depth,
            });
            Some(Highlight::Block(depth))
        }
        "endwhile" => pop_matching(&mut state.stack, BlockKind::While)
            .map(Highlight::Block)
            .or(Some(Highlight::Unmatched)),
        "loop" => {
            let depth = state.stack.len();
            state.stack.push(BlockEntry {
                kind: BlockKind::Loop,
                depth,
            });
            Some(Highlight::Block(depth))
        }
        "endloop" => pop_matching(&mut state.stack, BlockKind::Loop)
            .map(Highlight::Block)
            .or(Some(Highlight::Unmatched)),
        "try" => {
            let depth = state.stack.len();
            state.stack.push(BlockEntry {
                kind: BlockKind::Try,
                depth,
            });
            Some(Highlight::Block(depth))
        }
        "endtry" => pop_matching(&mut state.stack, BlockKind::Try)
            .map(Highlight::Block)
            .or(Some(Highlight::Unmatched)),
        "func" => {
            let depth = state.stack.len();
            state.stack.push(BlockEntry {
                kind: BlockKind::Func,
                depth,
            });
            Some(Highlight::Block(depth))
        }
        "endfunc" => pop_matching(&mut state.stack, BlockKind::Func)
            .map(Highlight::Block)
            .or(Some(Highlight::Unmatched)),
        "prgm" => {
            let depth = state.stack.len();
            state.stack.push(BlockEntry {
                kind: BlockKind::Prgm,
                depth,
            });
            Some(Highlight::Block(depth))
        }
        "endprgm" => pop_matching(&mut state.stack, BlockKind::Prgm)
            .map(Highlight::Block)
            .or(Some(Highlight::Unmatched)),
        "dialog" => {
            let depth = state.stack.len();
            state.stack.push(BlockEntry {
                kind: BlockKind::Dialog,
                depth,
            });
            Some(Highlight::Block(depth))
        }
        "enddlog" => pop_matching(&mut state.stack, BlockKind::Dialog)
            .map(Highlight::Block)
            .or(Some(Highlight::Unmatched)),
        "toolbar" => {
            let depth = state.stack.len();
            state.stack.push(BlockEntry {
                kind: BlockKind::Toolbar,
                depth,
            });
            Some(Highlight::Block(depth))
        }
        "endtbar" => pop_matching(&mut state.stack, BlockKind::Toolbar)
            .map(Highlight::Block)
            .or(Some(Highlight::Unmatched)),
        "custom" => {
            let depth = state.stack.len();
            state.stack.push(BlockEntry {
                kind: BlockKind::Custom,
                depth,
            });
            Some(Highlight::Block(depth))
        }
        "endcustm" => pop_matching(&mut state.stack, BlockKind::Custom)
            .map(Highlight::Block)
            .or(Some(Highlight::Unmatched)),
        "exit" | "cycle" => {
            if let Some(entry) = state.stack.iter().rev().find(|entry| {
                matches!(
                    entry.kind,
                    BlockKind::For | BlockKind::While | BlockKind::Loop
                )
            }) {
                Some(Highlight::Block(entry.depth))
            } else {
                Some(Highlight::Keyword)
            }
        }
        "local" | "return" | "stop" | "disp" | "dispat" | "request" | "requeststr" | "input"
        | "delvar" | "lbl" | "goto" | "pause" | "clrerr" | "passerr" | "define" | "libpub"
        | "libpriv" | "and" | "or" | "xor" | "not" => Some(Highlight::Keyword),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_lines(lines: &[&str]) -> Vec<Vec<(String, Highlight)>> {
        let mut hl = TiBasicHighlighter::new(&TiBasicHighlightSettings {
            doc_key: (1, 0, 0),
            dark: false,
        });
        lines
            .iter()
            .map(|line| {
                hl.highlight_line(line)
                    .map(|(range, kind)| (line[range].to_owned(), kind))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn nested_if_elseif_else_endif_receive_graduated_matching_depths() {
        let out = collect_lines(&[
            "If a>0 Then",
            "  If b>0 Then",
            "    Disp \"ok\"",
            "  Else",
            "    Disp \"no\"",
            "  EndIf",
            "ElseIf a=0 Then",
            "  Disp 0",
            "Else",
            "  Disp -1",
            "EndIf",
        ]);
        assert_eq!(
            out[0],
            vec![
                ("If".into(), Highlight::Block(0)),
                ("Then".into(), Highlight::Block(0))
            ]
        );
        assert_eq!(
            out[1],
            vec![
                ("If".into(), Highlight::Block(1)),
                ("Then".into(), Highlight::Block(1))
            ]
        );
        assert_eq!(
            out[2],
            vec![
                ("Disp".into(), Highlight::Keyword),
                ("\"ok\"".into(), Highlight::StringLit)
            ]
        );
        assert_eq!(out[3], vec![("Else".into(), Highlight::Block(1))]);
        assert_eq!(out[5], vec![("EndIf".into(), Highlight::Block(1))]);
        assert_eq!(
            out[6],
            vec![
                ("ElseIf".into(), Highlight::Block(0)),
                ("Then".into(), Highlight::Block(0))
            ]
        );
        assert_eq!(out[8], vec![("Else".into(), Highlight::Block(0))]);
        assert_eq!(out[10], vec![("EndIf".into(), Highlight::Block(0))]);
    }

    #[test]
    fn single_line_if_does_not_shift_nesting() {
        let out = collect_lines(&[
            "If x<0",
            "Return 0",
            "If y>0 Then",
            "EndIf",
        ]);
        assert_eq!(out[0], vec![("If".into(), Highlight::Block(0))]);
        assert_eq!(out[1], vec![("Return".into(), Highlight::Keyword)]);
        assert_eq!(
            out[2],
            vec![
                ("If".into(), Highlight::Block(0)),
                ("Then".into(), Highlight::Block(0))
            ]
        );
        assert_eq!(out[3], vec![("EndIf".into(), Highlight::Block(0))]);
    }

    #[test]
    fn next_line_then_after_if_pairs_with_endif() {
        let out = collect_lines(&[
            "If x>0",
            "Then",
            "  If y>0 Then",
            "  EndIf",
            "EndIf",
        ]);
        assert_eq!(out[0], vec![("If".into(), Highlight::Block(0))]);
        assert_eq!(out[1], vec![("Then".into(), Highlight::Block(0))]);
        assert_eq!(
            out[2],
            vec![
                ("If".into(), Highlight::Block(1)),
                ("Then".into(), Highlight::Block(1))
            ]
        );
        assert_eq!(out[3], vec![("EndIf".into(), Highlight::Block(1))]);
        assert_eq!(out[4], vec![("EndIf".into(), Highlight::Block(0))]);
    }

    #[test]
    fn loops_comments_strings_and_colon_statements() {
        let out = collect_lines(&[
            "For i,1,5 © If Then EndIf in comment",
            "  If i=3 Then:Exit:EndIf",
            "  Disp \"EndFor\"",
            "EndFor",
            "EndIf",
        ]);
        assert_eq!(
            out[0],
            vec![
                ("For".into(), Highlight::Block(0)),
                ("© If Then EndIf in comment".into(), Highlight::Comment),
            ]
        );
        assert_eq!(
            out[1],
            vec![
                ("If".into(), Highlight::Block(1)),
                ("Then".into(), Highlight::Block(1)),
                ("Exit".into(), Highlight::Block(0)),
                ("EndIf".into(), Highlight::Block(1)),
            ]
        );
        assert_eq!(
            out[2],
            vec![
                ("Disp".into(), Highlight::Keyword),
                ("\"EndFor\"".into(), Highlight::StringLit),
            ]
        );
        assert_eq!(out[3], vec![("EndFor".into(), Highlight::Block(0))]);
        assert_eq!(out[4], vec![("EndIf".into(), Highlight::Unmatched)]);
    }

    #[test]
    fn change_line_recalculates_incrementally() {
        let mut hl = TiBasicHighlighter::new(&TiBasicHighlightSettings {
            doc_key: (1, 0, 0),
            dark: true,
        });
        let _ = hl.highlight_line("If a Then").collect::<Vec<_>>();
        let _ = hl.highlight_line("If b Then").collect::<Vec<_>>();
        let _ = hl.highlight_line("EndIf").collect::<Vec<_>>();
        assert_eq!(hl.current_line(), 3);

        hl.change_line(1);
        assert_eq!(hl.current_line(), 1);
        let line1: Vec<_> = hl.highlight_line("Disp \"edited\"").collect();
        let line2: Vec<_> = hl.highlight_line("EndIf").collect();
        assert_eq!(line1[0].1, Highlight::Keyword);
        assert_eq!(line2[0].1, Highlight::Block(0));
    }
}
