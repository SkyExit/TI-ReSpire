use crate::{Diagnostic, Span};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Name(String),
    Number(String),
    String(String),
    Unsupported(char),
    Punctuation(char),
    Symbol(&'static str),
    Separator,
    Hole,
    Eof,
}

#[derive(Debug, Clone)]
pub(crate) struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

pub(crate) fn tokenize(source: &str) -> Result<Vec<Token>, Diagnostic> {
    use TokenKind::*;
    let mut tokens = Vec::new();
    let mut chars = source.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        let kind = match ch {
            '\n' => Separator,
            '\r' if !chars.peek().is_some_and(|&(_, c)| c == '\n') => Separator,
            c if c.is_whitespace() => continue,
            '©' => {
                while chars.next_if(|&(_, c)| !matches!(c, '\r' | '\n')).is_some() {}
                continue;
            }
            '"' => {
                let mut value = std::string::String::new();
                loop {
                    match chars.next() {
                        Some((_, '"')) if chars.next_if(|&(_, c)| c == '"').is_some() => {
                            value.push('"');
                        }
                        Some((_, '"')) => break,
                        Some((_, c)) if !matches!(c, '\n' | '\r') => value.push(c),
                        position => {
                            let end = position.map_or(source.len(), |(offset, _)| offset);
                            return Err(Diagnostic::at(
                                source,
                                start..end,
                                "Zeichenkette nicht geschlossen",
                            ));
                        }
                    }
                }
                String(value)
            }
            c if c.is_ascii_digit()
                || c == '.' && chars.peek().is_some_and(|(_, c)| c.is_ascii_digit()) =>
            {
                while chars.next_if(|&(_, c)| c.is_ascii_digit()).is_some() {}
                if c != '.' && chars.next_if(|&(_, c)| c == '.').is_some() {
                    while chars.next_if(|&(_, c)| c.is_ascii_digit()).is_some() {}
                }
                let ascii_exponent = chars.clone().take(2).map(|(_, c)| c).eq(['@', 'E']);
                let exponent = ascii_exponent
                    || chars.peek().is_some_and(|&(_, c)| c == '\u{f000}')
                    || chars.peek().is_some_and(|&(_, c)| matches!(c, 'e' | 'E'))
                        && {
                            let mut after = chars.clone().skip(1);
                            matches!(after.next(), Some((_, c)) if c.is_ascii_digit() || matches!(c, '+' | '-' | '−'))
                        };
                if exponent {
                    chars.next();
                    if ascii_exponent {
                        chars.next();
                    }
                    chars.next_if(|&(_, c)| matches!(c, '+' | '-' | '−'));
                    let mut found = false;
                    while chars.next_if(|&(_, c)| c.is_ascii_digit()).is_some() {
                        found = true;
                    }
                    if !found {
                        let end = chars.peek().map_or(source.len(), |&(offset, _)| offset);
                        return Err(Diagnostic::at(source, start..end, "Exponent ohne Ziffern"));
                    }
                }
                let end = chars.peek().map_or(source.len(), |&(offset, _)| offset);
                Number(
                    source[start..end]
                        .replace("@E", "e")
                        .replace('\u{f000}', "e")
                        .replace('−', "-"),
                )
            }
            '.' if chars.peek().is_some_and(|&(_, c)| {
                matches!(c, '+' | '-' | '−' | '*' | '·' | '×' | '/' | '÷' | '^')
            }) =>
            {
                let (_, op) = chars.next().expect("peeked operator");
                match op {
                    '+' => Symbol(".+"),
                    '-' | '−' => Symbol(".-"),
                    '*' | '·' | '×' => Symbol(".*"),
                    '/' | '÷' => Symbol("./"),
                    '^' => Symbol(".^"),
                    _ => unreachable!(),
                }
            }
            '\u{f002}' | 'ᵀ' => Symbol("^T"),
            '@' if chars.next_if(|&(_, c)| c == 't').is_some() => Symbol("^T"),
            '@' if chars.next_if(|&(_, c)| c == 'd').is_some() => Symbol("°"),
            '@' if chars.next_if(|&(_, c)| c == '>').is_some() => Symbol("▶"),
            '@' if chars.next_if(|&(_, c)| c == 'i').is_some() => Name("𝐢".into()),
            '@' if chars.next_if(|&(_, c)| c == 'e').is_some() => Name("ℯ".into()),
            c if c.is_alphabetic() || matches!(c, '_' | '\u{f042}') => {
                while let Some(&(_, next)) = chars.peek() {
                    if next == 'ᵀ' {
                        break;
                    }
                    if next.is_alphanumeric() || matches!(next, '_' | '\\' | '.' | '\u{f005}') {
                        chars.next();
                    } else if next == '▶' {
                        let mut look = chars.clone();
                        look.next();
                        let rest: std::string::String =
                            look.take(4).map(|(_, ch)| ch.to_ascii_lowercase()).collect();
                        if rest.starts_with("list") || rest.starts_with("mat") {
                            chars.next();
                        } else {
                            break;
                        }
                    } else {
                        break;
                    }
                }
                let end = chars.peek().map_or(source.len(), |&(offset, _)| offset);
                Name(source[start..end].to_owned())
            }
            '?' => Name("?".into()),
            '\u{f03e}' | '\u{f03f}' | '\u{f02f}' | 'ℯ' | 'ⅈ' | '𝐢' | '∞' => {
                Name(ch.to_string())
            }
            '\u{f008}' => Name("derivative".into()),
            '∫' => Name("integral".into()),
            '∑' => Name("∑".into()),
            '∏' => Name("∏".into()),
            '\u{f005}' => Symbol("^-1"),
            '▶' => Symbol("▶"),
            '°' => Symbol("°"),
            '%' => Symbol("%"),
            '/' if chars.next_if(|&(_, c)| c == '=').is_some() => Symbol("!="),
            '=' if chars.next_if(|&(_, c)| c == ':').is_some() => Symbol("→"),
            '\'' => Symbol("'"),
            ':' if chars.next_if(|&(_, c)| c == '=').is_some() => Symbol(":="),
            ':' => Separator,
            '<' if chars.next_if(|&(_, c)| c == '=').is_some() => Symbol("<="),
            '>' if chars.next_if(|&(_, c)| c == '=').is_some() => Symbol(">="),
            '<' if chars.next_if(|&(_, c)| c == '>').is_some() => Symbol("!="),
            '!' if chars.next_if(|&(_, c)| c == '=').is_some() => Symbol("!="),
            '-' if chars.next_if(|&(_, c)| c == '>').is_some() => Symbol("→"),
            '≤' => Symbol("<="),
            '≥' => Symbol(">="),
            '≠' => Symbol("!="),
            '→' | '⇒' => Symbol("→"),
            '−' => Punctuation('-'),
            '·' | '×' => Punctuation('*'),
            '÷' => Punctuation('/'),
            '√' => Name("sqrt".into()),
            '□' => Hole,
            '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '+' | '-' | '*' | '/' | '^' | '='
            | '<' | '>' | '!' | '|' | '&' | '#' => Punctuation(ch),
            other => Unsupported(other),
        };
        let end = chars.peek().map_or(source.len(), |&(offset, _)| offset);
        tokens.push(Token {
            kind,
            span: start..end,
        });
    }
    tokens.push(Token {
        kind: Eof,
        span: source.len()..source.len(),
    });
    Ok(tokens)
}
