use std::collections::BTreeMap;
use std::ops::Range;

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, escape};

use crate::{Error, Result};

pub const DECLARATION: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>"#;

#[derive(Debug)]
pub struct Node {
    pub name: String,
    pub attrs: BTreeMap<String, String>,
    pub outer: Range<usize>,
    pub inner: Range<usize>,
    pub children: Vec<Node>,
}

impl Node {
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|child| child.name == name)
    }

    pub fn text(&self, xml: &str, name: &str) -> Result<Option<String>> {
        self.child(name).map(|child| child.value(xml)).transpose()
    }

    pub fn value(&self, xml: &str) -> Result<String> {
        if !self.children.is_empty() {
            return Err(Error::Unsupported("Komplexes XML-Textfeld"));
        }
        let text = &xml[self.inner.clone()];
        escape::unescape(text)
            .map(|value| value.into_owned())
            .map_err(|_| Error::Format("Ungültige XML-Entität"))
    }

    pub fn descendants<'a>(&'a self, name: &'a str, out: &mut Vec<&'a Node>) {
        for child in &self.children {
            if child.name == name {
                out.push(child);
            }
            child.descendants(name, out);
        }
    }

    fn from_tag(tag: &BytesStart<'_>, range: Range<usize>) -> Result<Self> {
        let name = std::str::from_utf8(tag.local_name().as_ref())
            .map_err(|_| Error::Format("Ungültiger XML-Name"))?
            .to_owned();
        let mut attrs = BTreeMap::new();
        for attr in tag.attributes() {
            let attr = attr.map_err(|_| Error::Format("Ungültiges XML-Attribut"))?;
            let key = std::str::from_utf8(attr.key.as_ref())
                .map_err(|_| Error::Format("Ungültiger XML-Name"))?
                .to_owned();
            let value = attr
                .unescape_value()
                .map_err(|_| Error::Format("Ungültiges XML-Attribut"))?
                .into_owned();
            attrs.insert(key, value);
        }
        Ok(Self {
            name,
            attrs,
            inner: range.end..range.end,
            outer: range,
            children: Vec::new(),
        })
    }

    pub fn empty_tag(&self) -> bool {
        self.outer.end == self.inner.start
    }
}

pub fn parse(input: &str) -> Result<Node> {
    let mut reader = Reader::from_str(input);
    let mut stack: Vec<Node> = Vec::new();
    let mut root = None;
    let mut count = 0;
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        let end = reader.buffer_position() as usize;
        match event {
            Event::Start(ref tag) | Event::Empty(ref tag) => {
                count += 1;
                if count > 100_000 || stack.len() > 96 {
                    return Err(Error::Limit);
                }
                let node = Node::from_tag(tag, start..end)?;
                if matches!(event, Event::Start(_)) {
                    stack.push(node);
                } else {
                    append(&mut stack, &mut root, node)?;
                }
            }
            Event::End(_) => {
                let mut node = stack
                    .pop()
                    .ok_or(Error::Format("XML-Endtag ohne Starttag"))?;
                node.outer.end = end;
                node.inner.end = start;
                append(&mut stack, &mut root, node)?;
            }
            Event::DocType(_) => return Err(Error::Unsupported("XML-Dokumenttyp")),
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(Error::Format("XML-Dokument unvollständig"));
    }
    root.ok_or(Error::Format("XML-Wurzel fehlt"))
}

fn append(stack: &mut [Node], root: &mut Option<Node>, node: Node) -> Result<()> {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(node);
    } else if root.replace(node).is_some() {
        return Err(Error::Format("Mehrere XML-Wurzeln"));
    }
    Ok(())
}

pub fn text(value: &str) -> String {
    escape::escape(value).replace('\r', "&#13;")
}

pub struct Edits(Vec<(Range<usize>, String)>);

impl Edits {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    pub fn replace(&mut self, range: Range<usize>, text: String) {
        self.0.push((range, text));
    }

    pub fn insert(&mut self, offset: usize, text: String) {
        self.replace(offset..offset, text);
    }

    pub fn field(&mut self, xml: &str, node: &Node, name: &str, value: &str) -> Result<()> {
        let child = node
            .child(name)
            .ok_or(Error::Unsupported("Programmeditorfeld fehlt"))?;
        if child.empty_tag() {
            let tag = xml[child.outer.clone()]
                .trim_start_matches('<')
                .split(|c: char| c.is_whitespace() || matches!(c, '/' | '>'))
                .next()
                .filter(|tag| !tag.is_empty())
                .ok_or(Error::Format("Ungültiger XML-Tag"))?;
            self.replace(child.outer.clone(), format!("<{tag}>{}</{tag}>", text(value)));
        } else {
            self.replace(child.inner.clone(), text(value));
        }
        Ok(())
    }

    pub fn apply(mut self, xml: &str) -> Result<Vec<u8>> {
        self.0.sort_by_key(|(range, _)| (range.start, range.end));
        let mut output = String::new();
        let mut offset = 0;
        for (range, value) in self.0 {
            output.push_str(
                xml.get(offset..range.start)
                    .ok_or(Error::Format("Überlappende XML-Änderung"))?,
            );
            output.push_str(&value);
            offset = range.end;
        }
        output.push_str(&xml[offset..]);
        Ok(output.into_bytes())
    }
}
