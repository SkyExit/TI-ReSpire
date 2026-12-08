use std::fmt::Write as _;
use std::ops::Range;

use ti_basic::{Access, Kind, Routine, name_key, parse_definition};

use crate::xml::{self, Edits, Node};
use crate::{Error, Result};

const PUBLIC: u32 = 0x10000;
const PRIVATE: u32 = 0x30000;
const LIBRARY_MASK: u32 = 0x30000;

#[derive(Debug)]
pub struct Stored {
    pub routine: Routine,
    pub symbol: Range<usize>,
    pub flags: u32,
    pub category: Option<String>,
    pub editable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredSymbolKind {
    Value,
    ExpressionFunction(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSymbol {
    pub name: String,
    pub access: Access,
    pub kind: StoredSymbolKind,
    pub value: String,
}

pub fn read_symbol(symbol: &Node, xml: &str) -> Result<Option<StoredSymbol>> {
    let Some(name) = symbol.text(xml, "n")? else {
        return Ok(None);
    };
    let Some(raw_val) = symbol.text(xml, "v")? else {
        return Ok(None);
    };
    let value = normalize_stored_source(&raw_val).trim().to_owned();
    if value.is_empty() {
        return Ok(None);
    }
    let flags = symbol
        .attrs
        .get("f")
        .and_then(|flags| flags.parse::<u32>().ok())
        .unwrap_or_default();
    let access = match flags & LIBRARY_MASK {
        PUBLIC => Access::Public,
        PRIVATE => Access::Private,
        _ => Access::Local,
    };
    let kind = match symbol.attrs.get("t").map(String::as_str) {
        Some("6") => {
            let params_text = symbol.text(xml, "p")?.unwrap_or_default();
            let params = params_text
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect();
            StoredSymbolKind::ExpressionFunction(params)
        }
        Some("7") => return Ok(None),
        _ => StoredSymbolKind::Value,
    };
    Ok(Some(StoredSymbol {
        name,
        access,
        kind,
        value,
    }))
}

pub fn read(symbol: &Node, xml: &str) -> Result<Option<Stored>> {
    let kind = match symbol.attrs.get("t").map(String::as_str) {
        Some("6") => Kind::Function,
        Some("7") => Kind::Program,
        _ => return Ok(None),
    };
    let Some(name) = symbol.text(xml, "n")? else {
        return Ok(None);
    };
    let Some(value) = symbol.text(xml, "v")? else {
        return Ok(None);
    };
    let parameters = symbol.text(xml, "p")?.unwrap_or_default();
    let (begin, close) = keywords(kind);
    let Some(body) = value
        .trim()
        .strip_prefix(begin)
        .and_then(|code| code.strip_suffix(close))
        .map(|code| {
            let code = normalize_stored_source(code);
            let code = code.strip_prefix('\n').unwrap_or(&code);
            code.strip_suffix('\n').unwrap_or(code).to_owned()
        })
    else {
        return Ok(None);
    };
    let flags = symbol
        .attrs
        .get("f")
        .and_then(|flags| flags.parse::<u32>().ok())
        .unwrap_or_default();
    let access = match flags & LIBRARY_MASK {
        PUBLIC => Access::Public,
        PRIVATE => Access::Private,
        _ => Access::Local,
    };
    let editable = symbol
        .attrs
        .keys()
        .all(|key| matches!(key.as_str(), "t" | "f" | "c"))
        && symbol
            .attrs
            .get("f")
            .is_none_or(|value| value.parse::<u32>().is_ok())
        && matches!(flags & LIBRARY_MASK, 0 | PUBLIC | PRIVATE)
        && symbol
            .children
            .iter()
            .all(|child| matches!(child.name.as_str(), "n" | "p" | "v"))
        && symbol
            .children
            .iter()
            .all(|child| child.attrs.is_empty() && child.children.is_empty())
        && ["n", "p", "v"].iter().all(|field| {
            symbol
                .children
                .iter()
                .filter(|child| &child.name == field)
                .count()
                <= 1
        });
    Ok(Some(Stored {
        routine: Routine {
            name,
            params: parameters
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect(),
            kind,
            access,
            body,
        },
        symbol: symbol.outer.clone(),
        flags,
        category: symbol.attrs.get("c").cloned(),
        editable,
    }))
}

pub fn editor<'a>(root: &'a Node, xml: &str, name: &str) -> Result<Vec<&'a Node>> {
    let mut widgets = Vec::new();
    root.descendants("wdgt", &mut widgets);
    let mut matching = Vec::new();
    for widget in widgets {
        if widget
            .attrs
            .get("type")
            .is_some_and(|kind| kind == "TI.ProgramEditor")
            && let Some(data) = widget.child("data")
            && data
                .text(xml, "name")?
                .is_some_and(|value| name_key(&value) == name_key(name))
        {
            matching.push(data);
        }
    }
    Ok(matching)
}

pub fn sole_editor_cards<'a>(root: &'a Node, xml: &str, name: &str) -> Result<Vec<&'a Node>> {
    let mut matching = Vec::new();
    for card in &root.children {
        if card.name != "card" {
            continue;
        }
        let mut widgets = Vec::new();
        card.descendants("wdgt", &mut widgets);
        if widgets.len() != 1 {
            continue;
        }
        let widget = widgets[0];
        if widget
            .attrs
            .get("type")
            .is_some_and(|kind| kind == "TI.ProgramEditor")
            && let Some(data) = widget.child("data")
            && data
                .text(xml, "name")?
                .is_some_and(|value| name_key(&value) == name_key(name))
        {
            matching.push(card);
        }
    }
    Ok(matching)
}

pub fn draft_matches(data: &Node, xml: &str, stored: &Routine) -> bool {
    if data.text(xml, "dirty").ok().flatten().as_deref() != Some("0") {
        return false;
    }
    let Some(source) = data.text(xml, "laststoredexpr").ok().flatten() else {
        return false;
    };
    let normalized = normalize_stored_source(&source);
    parse_definition(&normalized).is_ok_and(|routine| {
        name_key(&routine.name) == name_key(&stored.name)
            && routine.access == stored.access
            && routine.kind == stored.kind
            && routine
                .params
                .iter()
                .map(|name| name_key(name))
                .eq(stored.params.iter().map(|name| name_key(name)))
            && (routine.body.trim() == stored.body.trim()
                || ti_basic::equivalent_body(&routine, stored))
    })
}

pub fn encode(routine: &Routine, old: Option<&Stored>) -> Result<String> {
    let flags = old.map_or(0, |stored| stored.flags & !LIBRARY_MASK)
        | match routine.access {
            Access::Local => 0,
            Access::Private => PRIVATE,
            Access::Public => PUBLIC,
        };
    let mut category = String::new();
    if let Some(value) = old.map_or(Some("0"), |stored| stored.category.as_deref()) {
        write!(category, r#" c="{}""#, xml::text(value)).expect("write to string");
    }
    let value = device_value(routine)?;
    Ok(format!(
        "<e t=\"{}\" f=\"{flags}\"{category}><n>{}</n><p>{}</p><v>{}</v></e>",
        if routine.kind == Kind::Function { 6 } else { 7 },
        xml::text(&routine.name),
        xml::text(&routine.params.join(",")),
        xml::text(&value)
    ))
}

fn keywords(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Function => ("Func", "EndFunc"),
        Kind::Program => ("Prgm", "EndPrgm"),
    }
}

fn visibility(access: Access) -> &'static str {
    match access {
        Access::Local => "",
        Access::Private => "LibPriv ",
        Access::Public => "LibPub ",
    }
}

fn normalize_stored_source(source: &str) -> String {
    let mut result = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    let mut quoted = false;
    let mut comment = false;
    while let Some(ch) = chars.next() {
        match ch {
            '\r' | '\n' => {
                if ch == '\r' {
                    chars.next_if_eq(&'\n');
                }
                // Native TNS uses CR plus a colon. Some exporters use LF.
                if chars.peek() == Some(&':') && chars.clone().nth(1) != Some('=') {
                    chars.next();
                }
                result.push('\n');
                quoted = false;
                comment = false;
            }
            '"' if !comment => {
                result.push(ch);
                if quoted && chars.next_if_eq(&'"').is_some() {
                    result.push('"');
                } else {
                    quoted = !quoted;
                }
            }
            '©' if !quoted => {
                result.push(ch);
                comment = true;
            }
            ':' if !quoted && !comment && chars.peek() != Some(&'=') => result.push('\n'),
            _ => result.push(ch),
        }
    }
    result
}

fn device_value(routine: &Routine) -> Result<String> {
    let (begin, end) = keywords(routine.kind);
    let body = ti_basic::native_source(&routine.body).map_err(|source| Error::Compile {
        problem: 0,
        routine: routine.name.clone(),
        source,
    })?;
    let body = normalize_stored_source(body.trim_end_matches(['\n', '\r']));
    Ok(format!("{begin}\r:{}\r:{end}", body.replace('\n', "\r:")))
}

fn stored_expression(routine: &Routine) -> Result<String> {
    Ok(format!(
        "Define {}{}=\n {}",
        visibility(routine.access),
        routine.signature(),
        device_value(routine)?
    ))
}

pub fn update_editor(edits: &mut Edits, xml: &str, data: &Node, routine: &Routine) -> Result<()> {
    for (name, value) in [
        ("dirty", "0".into()),
        ("visibility", visibility(routine.access).into()),
        ("name", routine.name.clone()),
        ("type", keywords(routine.kind).0.into()),
        ("laststoredexpr", stored_expression(routine)?),
        ("editor", editor_tree(routine)?),
    ] {
        edits.field(xml, data, name, &value)?;
    }
    Ok(())
}

pub fn card(routine: &Routine) -> Result<String> {
    Ok(format!(
        concat!(
            "<card clay=\"0\" h1=\"10000\" h2=\"10000\" w1=\"10000\" w2=\"10000\">",
            "<isDummyCard>0</isDummyCard><flag>0</flag>",
            "<wdgt xmlns:pe=\"urn:TI.ProgramEditor\" type=\"TI.ProgramEditor\" ver=\"1.0\">",
            "<pe:data><pe:dirty>0</pe:dirty><pe:visibility>{}</pe:visibility>",
            "<pe:name>{}</pe:name><pe:type>{}</pe:type>",
            "<pe:laststoredexpr>{}</pe:laststoredexpr><pe:editor>{}</pe:editor>",
            "</pe:data><pe:mFlags>1024</pe:mFlags><pe:value>6</pe:value></wdgt></card>"
        ),
        visibility(routine.access),
        xml::text(&routine.name),
        keywords(routine.kind).0,
        xml::text(&stored_expression(routine)?),
        xml::text(&editor_tree(routine)?),
    ))
}

fn editor_tree(routine: &Routine) -> Result<String> {
    const EMPTY: &str = r#"<leaf name="0text" hide="1" np="1" id0="0" pp0="0"/>"#;
    let (begin, _) = keywords(routine.kind);
    let text = ti_basic::native_source(&routine.body).map_err(|source| Error::Compile {
        problem: 0,
        routine: routine.name.clone(),
        source,
    })?;
    let text = normalize_stored_source(text.trim_end_matches(['\n', '\r']));
    let declaration = format!(
        "Define {}{}=",
        visibility(routine.access),
        routine.signature()
    );
    // The handheld's program editor uses a native r2dt tree with a
    // multiline statement and one expression node per editable line.
    let mut tree = format!(
        concat!(
            "<r2dtotree version=\"1\"><formatManager tableSize=\"1\" capacity=\"10\">",
            "<formatEntry entryIndex=\"0\" entryID=\"0\" entryRefCnt=\"{}\" tc=\"1\"",
            " fc=\"268435199\" fs=\"11\" fst=\"0\" cc=\"0\" fest=\"0\" feun=\"0\"",
            " fesub=\"0\" fesup=\"0\" fn0=\"TI-Nspire\"></formatEntry></formatManager>",
            "<node name=\"0el\" id0=\"0\">{EMPTY}<node name=\"0mlstatement\">",
            "<node name=\"0el\" id0=\"0\">"
        ),
        text.lines().count() + 8,
        EMPTY = EMPTY,
    );
    leaf(&mut tree, &declaration, true);
    let block = if begin == "Func" { "0func" } else { "0prgm" };
    write!(
        tree,
        "</node>\\:<node name=\"0el\" id0=\"0\">{EMPTY}<node name=\"{block}\" readonly=\"1\">"
    )
    .expect("write to string");
    for (index, line) in text.lines().enumerate() {
        if index != 0 {
            tree.push_str("\\:");
        }
        tree.push_str("<node name=\"0el\" id0=\"0\">");
        leaf(&mut tree, line, false);
        tree.push_str("</node>");
    }
    write!(
        tree,
        "</node>{EMPTY}</node></node>{EMPTY}</node></r2dtotree>"
    )
    .expect("write to string");
    Ok(tree)
}

fn leaf(tree: &mut String, string: &str, readonly: bool) {
    let readonly = if readonly { r#" readonly="1""# } else { "" };
    let width = string.encode_utf16().count();
    write!(
        tree,
        r#"<leaf name="0text"{readonly} np="1" id0="0" pp0="{width}">{}</leaf>"#,
        xml::text(string)
    )
    .expect("write to string");
}
