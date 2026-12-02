//! TI's XML token stream. Format references and notices are in NOTICE.md.

use crate::{Error, MAX_ENTRY, Result};

const MAGIC: &[u8] = b"TIXC0100-";
const ETA: &[u8] = b" etaionsrhAlcduFmfpgybwvkxqjz,.'";
const DIGITS: &[u8] = b"0123456789AN,.EFx; (){}[]^+-/*PB";

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn peek(&self) -> Option<u8> {
        self.0.first().copied()
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let Some((head, tail)) = self.0.split_at_checked(count) else {
            return Err(Error::Format("Unvollständiger TIXC-Datenstrom"));
        };
        self.0 = tail;
        Ok(head)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn until(&mut self, predicate: impl Fn(u8) -> bool) -> Result<&'a [u8]> {
        let len = self
            .0
            .iter()
            .position(|&b| predicate(b))
            .ok_or(Error::Format("Abschließendes TIXC-Zeichen fehlt"))?;
        self.take(len)
    }
}

fn character(out: &mut Vec<u8>, code: u32) -> Result<()> {
    let c = char::from_u32(code).ok_or(Error::Format("Ungültiges TIXC-Unicode-Zeichen"))?;
    out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
    Ok(())
}

fn text_token(cursor: &mut Cursor<'_>, out: &mut Vec<u8>) -> Result<()> {
    let first = cursor.byte()?;
    match first {
        0..=7 => character(out, u32::from(u16::from_be_bytes([first, cursor.byte()?]))),
        8 => {
            let code = cursor.take(3)?;
            character(out, u32::from_be_bytes([0, code[0], code[1], code[2]]))
        }
        9 | 10 | 13 | 32..=126 => {
            out.push(first);
            Ok(())
        }
        0x80..=0x8f => {
            for _ in 0..=(first & 0x0f) {
                let code = cursor.take(2)?;
                character(out, u32::from(u16::from_be_bytes([code[0], code[1]])))?;
            }
            Ok(())
        }
        0xa0..=0xaf | 0xf0..=0xff => {
            let (table, extend, stop) = if first >= 0xf0 {
                (DIGITS, 10, 15)
            } else {
                (ETA, 15, 10)
            };
            let mut extended = false;
            let mut second = Some(first & 0x0f);
            loop {
                let nibble = match second.take() {
                    Some(nibble) => nibble,
                    None => {
                        let byte = cursor.byte()?;
                        second = Some(byte & 15);
                        byte >> 4
                    }
                };
                if !extended && nibble == stop {
                    break;
                }
                if !extended && nibble == extend {
                    extended = true;
                    continue;
                }
                let index = usize::from(nibble) + if extended { 16 } else { 0 };
                let symbol = table
                    .get(index)
                    .copied()
                    .ok_or(Error::Format("Ungültiges TIXC-Textkürzel"))?;
                extended = false;
                if first >= 0xf0 {
                    match symbol {
                        b'N' => out.extend_from_slice("−".as_bytes()),
                        b'E' => out.extend_from_slice("\u{f000}".as_bytes()),
                        b'P' => out.extend_from_slice(b"))"),
                        b'B' => out.extend_from_slice(b"]["),
                        _ => out.push(symbol),
                    }
                } else {
                    out.push(symbol);
                }
                if out.len() > MAX_ENTRY {
                    return Err(Error::Limit);
                }
            }
            Ok(())
        }
        _ => Err(Error::Unsupported("TIXC-Textvariante")),
    }
}

fn dictionary<'a>(dict: &[&'a [u8]], index: u8) -> Result<&'a [u8]> {
    dict.get(usize::from(index))
        .copied()
        .ok_or(Error::Format("Ungültiger TIXC-Wörterbuchverweis"))
}

fn close(cursor: &mut Cursor<'_>, tags: &[&[u8]], out: &mut Vec<u8>) -> Result<()> {
    out.extend_from_slice(b"</");
    out.extend_from_slice(dictionary(tags, cursor.byte()?)?);
    out.push(b'>');
    Ok(())
}

fn start_tag<'a>(
    cursor: &mut Cursor<'a>,
    literal: bool,
    tags: &mut Vec<&'a [u8]>,
    attributes: &mut Vec<&'a [u8]>,
    out: &mut Vec<u8>,
) -> Result<()> {
    let name = if literal {
        let name = cursor.until(|b| matches!(b, b' ' | b'/' | b'>' | 0x0e | 0x0f))?;
        if name.is_empty() || name.len() > 64 {
            return Err(Error::Format("Ungültiger TIXC-Tagname"));
        }
        if tags.len() < 256 {
            tags.push(name);
        }
        name
    } else {
        dictionary(tags, cursor.byte()?)?
    };
    out.push(b'<');
    out.extend_from_slice(name);
    let mut implicit_end = !literal;
    while let Some(b' ' | 0x0f) = cursor.peek() {
        let delimiter = cursor.byte()?;
        let attribute = if delimiter == 0x0f {
            dictionary(attributes, cursor.byte()?)?
        } else {
            let name = cursor.until(|b| b == b'=')?;
            if name.is_empty() || name.len() > 256 {
                return Err(Error::Format("Ungültiges TIXC-Attribut"));
            }
            cursor.byte()?;
            while cursor.peek() == Some(b' ') {
                cursor.byte()?;
            }
            if cursor.byte()? != b'"' {
                return Err(Error::Format("TIXC-Attribut ohne Anführungszeichen"));
            }
            if attributes.len() < 256 {
                attributes.push(name);
            }
            name
        };
        out.push(b' ');
        out.extend_from_slice(attribute);
        out.extend_from_slice(b"=\"");
        while cursor.peek() != Some(b'"') {
            text_token(cursor, out)?;
        }
        cursor.byte()?;
        out.push(b'"');
        implicit_end = false;
    }
    match cursor.peek() {
        Some(b'/') => {
            cursor.byte()?;
            if cursor.peek() == Some(b'>') {
                cursor.byte()?;
                out.push(b'/');
            } else if !implicit_end {
                return Err(Error::Format("Unvollständiger TIXC-Leertag"));
            }
            out.push(b'>');
        }
        Some(b'>') if !implicit_end => {
            cursor.byte()?;
            out.push(b'>');
        }
        Some(0x0e) if !implicit_end => {
            cursor.byte()?;
            out.push(b'>');
            close(cursor, tags, out)?;
        }
        _ if implicit_end => out.push(b'>'),
        _ => return Err(Error::Format("Unvollständiger TIXC-Starttag")),
    }
    Ok(())
}

pub fn decode(bytes: &[u8]) -> Result<Vec<u8>> {
    let payload = bytes
        .strip_prefix(MAGIC)
        .ok_or(Error::Unsupported("TIXC-Version"))?;
    let mut cursor = Cursor(payload);
    let version = cursor.until(|b| b == b'?')?;
    if version != b"1.0" || cursor.take(2)? != b"?>" {
        return Err(Error::Unsupported("TIXC-XML-Version"));
    }
    let mut out = b"<?xml version=\"1.0\" encoding=\"UTF-8\" ?>".to_vec();
    let mut tags = Vec::new();
    let mut attributes = Vec::new();
    while let Some(marker) = cursor.peek() {
        if out.len() > MAX_ENTRY {
            return Err(Error::Limit);
        }
        match marker {
            b'<' if cursor.0.starts_with(b"<![CDATA[") => {
                let end = cursor
                    .0
                    .windows(3)
                    .position(|w| w == b"]]>")
                    .ok_or(Error::Format("Unvollständiger TIXC-CDATA-Abschnitt"))?;
                out.extend_from_slice(cursor.take(end + 3)?);
            }
            b'<' | 0x0c => {
                cursor.byte()?;
                start_tag(
                    &mut cursor,
                    marker == b'<',
                    &mut tags,
                    &mut attributes,
                    &mut out,
                )?;
            }
            0x0e => {
                cursor.byte()?;
                close(&mut cursor, &tags, &mut out)?;
            }
            _ => text_token(&mut cursor, &mut out)?,
        }
    }
    if out.len() > MAX_ENTRY {
        return Err(Error::Limit);
    }
    Ok(out)
}

fn encode_text(out: &mut Vec<u8>, bytes: &[u8]) -> Result<()> {
    let text = std::str::from_utf8(bytes).map_err(|_| Error::Format("Ungültiges XML UTF-8"))?;
    for c in text.chars() {
        match c as u32 {
            9 | 10 | 13 | 32..=126 => out.push(c as u8),
            code @ 0x80..=0x7ff => out.extend_from_slice(&(code as u16).to_be_bytes()),
            code @ 0x800..=0xffff => {
                out.push(0x80);
                out.extend_from_slice(&(code as u16).to_be_bytes());
            }
            code @ 0x10000..=0x10ffff => {
                out.push(8);
                out.extend_from_slice(&code.to_be_bytes()[1..]);
            }
            _ => return Err(Error::Unsupported("XML-Steuerzeichen")),
        }
    }
    Ok(())
}

pub fn encode(xml: &[u8]) -> Result<Vec<u8>> {
    use quick_xml::Reader;
    use quick_xml::events::Event;

    let mut reader = Reader::from_reader(xml);
    let mut out = b"TIXC0100-1.0?>".to_vec();
    let mut names = std::collections::HashMap::<Vec<u8>, u8>::new();
    let mut tag_count = 0;
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        let end = reader.buffer_position() as usize;
        let raw = &xml[start..end];
        match event {
            Event::Decl(_) if start == 0 => {}
            Event::Start(ref tag) | Event::Empty(ref tag) => {
                let name = tag.name();
                let key = name.as_ref();
                let tail = xml.get(end).copied();
                let has_attrs = raw.get(1 + key.len()) == Some(&b' ');
                let empty = matches!(event, Event::Empty(_));
                let reference = names
                    .get(key)
                    .copied()
                    .filter(|_| empty || has_attrs || !matches!(tail, Some(b' ' | b'/')));
                if let Some(index) = reference {
                    out.extend_from_slice(&[0x0c, index]);
                } else {
                    if tag_count < 256 {
                        names.entry(key.to_vec()).or_insert(tag_count as u8);
                        tag_count += 1;
                    }
                    out.push(b'<');
                    out.extend_from_slice(key);
                }
                if has_attrs {
                    let close = if empty { 2 } else { 1 };
                    encode_text(&mut out, &raw[1 + key.len()..raw.len() - close])?;
                }
                if empty {
                    out.extend_from_slice(b"/>");
                } else if has_attrs || reference.is_none() {
                    out.push(b'>');
                }
            }
            Event::End(tag) => {
                let name = tag.name();
                let index = names
                    .get(name.as_ref())
                    .ok_or(Error::Unsupported("Mehr als 256 verschiedene TIXC-Tags"))?;
                out.extend_from_slice(&[0x0e, *index]);
            }
            Event::CData(_) => out.extend_from_slice(raw),
            Event::Text(_) | Event::GeneralRef(_) => encode_text(&mut out, raw)?,
            Event::Eof => break,
            _ => return Err(Error::Unsupported("XML-Markup außerhalb des TIXC-Formats")),
        }
    }
    if decode(&out)? != xml {
        return Err(Error::Unsupported(
            "XML kann nicht verlustfrei als TIXC geschrieben werden",
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_xml_token_round_trip() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8" ?><doc><row/> <row x="value"> &amp; a</row><row>/x</row><row><![CDATA[>!?]]></row></doc>"#;
        assert_eq!(decode(&encode(xml).unwrap()).unwrap(), xml);
        let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?><doc>α → π © 𐀀</doc>";
        assert_eq!(
            decode(&encode(xml.as_bytes()).unwrap()).unwrap(),
            xml.as_bytes()
        );
    }
}
