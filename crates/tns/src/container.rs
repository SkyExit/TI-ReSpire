use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Write};
use std::ops::Range;
use std::sync::Arc;

use des::TdesEde3;
use des::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;

use crate::{Error, MAX_ENTRY, MAX_FILE, Result, tixc};

const LOCAL: &[u8] = b"PK\x03\x04";
const CENTRAL: &[u8] = b"PK\x01\x02";
const END: &[u8] = b"TIPD";
const ZIP_END: &[u8] = b"PK\x05\x06";
const PREFIX: &[u8] = b"*TIMLP";
const HEADER_KEY: [u8; 24] = [
    0x79, 0xc4, 0xe0, 0xf4, 0x5e, 0xef, 0x7a, 0x5b, 0x70, 0x13, 0x7a, 0x57, 0xc2, 0xfd, 0x3d, 0x2c,
    0xc2, 0x70, 0x7c, 0xc1, 0xad, 0x2f, 0x15, 0x75,
];
// TI method 13 uses a fixed public envelope key. The body key and seed
// below are the compatibility defaults used by the TnsTools encoder.
const BODY_KEY: [u8; 21] = [
    0x8d, 0x24, 0xef, 0x91, 0x1c, 0x6e, 0xb6, 0x27, 0x02, 0xb5, 0x38, 0xe0, 0x4b, 0x13, 0xe0, 0xe9,
    0xd4, 0xe0, 0x3d, 0x75, 0x16,
];
const SEED: u32 = 0x6d65_7468;

#[derive(Debug)]
pub struct Entry {
    pub name: String,
    pub method: u16,
    size: usize,
    crc: u32,
    flags: u16,
    data: Range<usize>,
    local: Range<usize>,
    central: Range<usize>,
}

#[derive(Debug)]
pub struct Archive {
    bytes: Arc<[u8]>,
    pub entries: Vec<Entry>,
    prefix: [u8; 10],
    footer: Range<usize>,
}

fn read_u16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("checked fixed header"))
}

fn tdes(key: &[u8; 24]) -> TdesEde3 {
    TdesEde3::new(key.into())
}

fn body_cipher(key: &[u8]) -> TdesEde3 {
    let mut expanded = [0; 24];
    for (packed, key) in key
        .as_chunks::<7>()
        .0
        .iter()
        .zip(expanded.as_chunks_mut::<8>().0)
    {
        let bits = u64::from_be_bytes([
            0, packed[0], packed[1], packed[2], packed[3], packed[4], packed[5], packed[6],
        ]);
        for (index, byte) in key.iter_mut().enumerate() {
            let value = ((bits >> (49 - index * 7)) as u8 & 0x7f) << 1;
            *byte = value | u8::from(value.count_ones().is_multiple_of(2));
        }
    }
    tdes(&expanded)
}

fn crypt_body(payload: &mut [u8], seed: u32, key: &[u8]) {
    let cipher = body_cipher(key);
    // The device wraps its counter every 1024 blocks. Cache that small period
    // for larger XML entries so a large document has the same crypto cost.
    let mut stream = Vec::<[u8; 8]>::with_capacity(payload.len().div_ceil(8).min(1024));
    for (index, block) in payload.chunks_mut(8).enumerate() {
        let index = index % 1024;
        if index == stream.len() {
            let mut iv = [0; 8];
            iv[4..].copy_from_slice(&seed.wrapping_add(index as u32).to_le_bytes());
            cipher.encrypt_block((&mut iv).into());
            stream.push(iv);
        }
        for (byte, key) in block.iter_mut().zip(stream[index]) {
            *byte ^= key;
        }
    }
}

fn inflate(payload: &[u8]) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    DeflateDecoder::new(payload)
        .take((MAX_ENTRY + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_ENTRY {
        return Err(Error::Limit);
    }
    Ok(bytes)
}

fn decode_method13(bytes: &[u8]) -> Result<Vec<u8>> {
    let (header, encrypted) = bytes
        .split_at_checked(40)
        .ok_or(Error::Format("Unvollständiger TIEN-Header"))?;
    let mut header: [u8; 40] = header.try_into().expect("fixed TIEN header");
    let cipher = tdes(&HEADER_KEY);
    for block in header.as_chunks_mut::<8>().0 {
        cipher.decrypt_block(block.into());
    }
    if &header[..8] != b"TIEN0100" || read_u32(&header, 8) != 1024 {
        return Err(Error::Unsupported("TIEN-Format"));
    }
    let mut payload = encrypted.to_vec();
    crypt_body(&mut payload, read_u32(&header, 12), &header[16..37]);
    tixc::decode(&inflate(&payload)?)
}

fn encode_method13(xml: &[u8]) -> Result<Vec<u8>> {
    let tixc = tixc::encode(xml)?;
    let mut compressor = DeflateEncoder::new(Vec::new(), Compression::default());
    compressor.write_all(&tixc)?;
    let mut payload = compressor.finish()?;
    let mut header = [0; 40];
    header[..8].copy_from_slice(b"TIEN0100");
    header[8..12].copy_from_slice(&1024_u32.to_le_bytes());
    header[12..16].copy_from_slice(&SEED.to_le_bytes());
    header[16..37].copy_from_slice(&BODY_KEY);
    let cipher = tdes(&HEADER_KEY);
    for block in header.as_chunks_mut::<8>().0 {
        cipher.encrypt_block(block.into());
    }
    crypt_body(&mut payload, SEED, &BODY_KEY);
    let mut result = Vec::with_capacity(40 + payload.len());
    result.extend_from_slice(&header);
    result.extend(payload);
    Ok(result)
}

impl Archive {
    pub fn empty() -> Self {
        Self {
            bytes: Arc::from([]),
            entries: Vec::new(),
            prefix: *b"*TIMLP0601",
            footer: 0..0,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn bytes_shared(&self) -> Arc<[u8]> {
        Arc::clone(&self.bytes)
    }

    pub fn opaque(bytes: Arc<[u8]>) -> Self {
        Self {
            bytes,
            ..Self::empty()
        }
    }

    pub fn read(bytes: Arc<[u8]>) -> Result<Self> {
        if bytes.len() > MAX_FILE {
            return Err(Error::Limit);
        }
        let prefix: [u8; 10] = bytes
            .get(..10)
            .and_then(|b| b.try_into().ok())
            .filter(|header: &[u8; 10]| {
                header.starts_with(PREFIX) && header[6..].iter().all(u8::is_ascii_digit)
            })
            .ok_or(Error::Format("Unbekannte TNS-Dateikennung"))?;
        let footer = (bytes.len().saturating_sub(65_557)..=bytes.len().saturating_sub(22))
            .rev()
            .find(|&at| {
                bytes.get(at..at + 22).is_some_and(|header| {
                    (&header[..4] == END || &header[..4] == ZIP_END)
                        && at + 22 + usize::from(read_u16(header, 20)) == bytes.len()
                })
            })
            .ok_or(Error::Format("TNS-Verzeichnis fehlt"))?;
        if read_u16(&bytes, footer + 4) != 0 || read_u16(&bytes, footer + 6) != 0 {
            return Err(Error::Unsupported("Mehrteiliger TNS-Container"));
        }
        let count = usize::from(read_u16(&bytes, footer + 10));
        let central_len = read_u32(&bytes, footer + 12) as usize;
        let stored_central = read_u32(&bytes, footer + 16) as usize;
        let central = footer
            .checked_sub(central_len)
            .ok_or(Error::Format("Ungültiges TNS-Verzeichnis"))?;
        if count == 0 || count > 1024 || stored_central.abs_diff(central) > 6 {
            return Err(Error::Unsupported("TNS-Verzeichnisvariante"));
        }
        let mut cursor = central;
        let mut entries = Vec::with_capacity(count);
        let mut names = HashSet::new();
        for _ in 0..count {
            let header = bytes
                .get(cursor..cursor + 46)
                .filter(|b| b.starts_with(CENTRAL))
                .ok_or(Error::Format("Ungültiger TNS-Verzeichniseintrag"))?;
            let name_len = usize::from(read_u16(header, 28));
            let end = cursor
                + 46
                + name_len
                + usize::from(read_u16(header, 30))
                + usize::from(read_u16(header, 32));
            let name = bytes
                .get(cursor + 46..cursor + 46 + name_len)
                .filter(|_| end <= footer)
                .ok_or(Error::Format("Unvollständiger TNS-Verzeichniseintrag"))?;
            let key = std::str::from_utf8(name)
                .map_err(|_| Error::Unsupported("TNS-Dateiname außerhalb von UTF-8"))?;
            if !names.insert(key.to_ascii_lowercase()) {
                return Err(Error::Unsupported("Doppelte TNS-Einträge"));
            }
            let local_hint = read_u32(header, 42) as usize;
            let (local, local_size) = [
                local_hint,
                local_hint.saturating_add(6),
                local_hint.saturating_sub(6),
            ]
            .into_iter()
            .find_map(|at| {
                let head = bytes.get(at..at + 4)?;
                let signature = if at == 0 {
                    10
                } else if head == LOCAL {
                    4
                } else {
                    return None;
                };
                let local = bytes.get(at + signature..at + signature + 26)?;
                let start = at + signature + 26;
                let len = usize::from(read_u16(local, 22));
                if bytes.get(start..start + len)? != name {
                    return None;
                }
                Some((at, start + len + usize::from(read_u16(local, 24))))
            })
            .ok_or(Error::Format("TNS-Dateiheader fehlt"))?;
            let compressed = read_u32(header, 20) as usize;
            let data_end = local_size + compressed;
            if data_end > central || entries.last().is_some_and(|e: &Entry| e.data.end > local) {
                return Err(Error::Unsupported(
                    "Überlappende oder ungeordnete TNS-Blöcke",
                ));
            }
            entries.push(Entry {
                name: key.into(),
                flags: read_u16(header, 8),
                method: read_u16(header, 10),
                crc: read_u32(header, 16),
                size: read_u32(header, 24) as usize,
                data: local_size..data_end,
                local: local..data_end,
                central: cursor..end,
            });
            cursor = end;
        }
        if cursor != footer || entries[0].local.start != 0 {
            return Err(Error::Unsupported("TNS-Zusatzverzeichnis"));
        }
        for i in 0..entries.len() {
            entries[i].local.end = entries
                .get(i + 1)
                .map_or(central, |entry| entry.local.start);
        }
        let end = bytes.len();
        Ok(Self {
            bytes,
            entries,
            prefix,
            footer: footer..end,
        })
    }

    pub fn path(&self, name: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.name.eq_ignore_ascii_case(name))
    }

    pub fn payload(&self, index: usize) -> Result<Vec<u8>> {
        let entry = &self.entries[index];
        if entry.flags & 1 != 0 {
            return Err(Error::Unsupported("Verschlüsselter ZIP-Eintrag"));
        }
        if entry.size > MAX_ENTRY {
            return Err(Error::Limit);
        }
        let payload = &self.bytes[entry.data.clone()];
        let bytes = match entry.method {
            0 => payload.to_vec(),
            8 => inflate(payload)?,
            13 => decode_method13(payload)?,
            _ => return Err(Error::Unsupported("TNS-Kompressionsmethode")),
        };
        if bytes.len() != entry.size || crc32fast::hash(&bytes) != entry.crc {
            return Err(Error::Integrity(entry.name.clone()));
        }
        Ok(bytes)
    }

    pub fn write(&self, mut changed: BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>> {
        if changed.is_empty() && !self.bytes.is_empty() {
            return Ok(self.bytes.to_vec());
        }
        let mut file = Vec::new();
        let mut catalog = Vec::new();
        for entry in &self.entries {
            if let Some(xml) = changed.remove(&entry.name) {
                self.write_xml(&mut file, &mut catalog, &entry.name, &xml)?;
            } else {
                let position = file.len() as u32;
                file.extend_from_slice(&self.bytes[entry.local.clone()]);
                let header = &self.bytes[entry.central.clone()];
                catalog.extend_from_slice(&header[..42]);
                catalog.extend_from_slice(&position.to_le_bytes());
                catalog.extend_from_slice(&header[46..]);
            }
        }
        let mut count = self.entries.len();
        for (name, xml) in changed {
            self.write_xml(&mut file, &mut catalog, &name, &xml)?;
            count += 1;
        }
        if file.len() + catalog.len() > MAX_FILE || count > 1024 {
            return Err(Error::Limit);
        }
        let central = file.len() as u32;
        file.extend_from_slice(&catalog);
        let footer = &self.bytes[self.footer.clone()];
        let trailer = if footer.is_empty() {
            &[][..]
        } else {
            &footer[22..]
        };
        file.extend_from_slice(footer.get(..4).unwrap_or(END));
        file.extend_from_slice(&[0; 4]);
        for _ in 0..2 {
            file.extend_from_slice(&(count as u16).to_le_bytes());
        }
        file.extend_from_slice(&(catalog.len() as u32).to_le_bytes());
        file.extend_from_slice(&central.to_le_bytes());
        file.extend_from_slice(&(trailer.len() as u16).to_le_bytes());
        file.extend_from_slice(trailer);
        Ok(file)
    }

    fn write_xml(
        &self,
        file: &mut Vec<u8>,
        catalog: &mut Vec<u8>,
        name: &str,
        xml: &[u8],
    ) -> Result<()> {
        if xml.len() > MAX_ENTRY || name.len() > u16::MAX as usize {
            return Err(Error::Limit);
        }
        let packed = encode_method13(xml)?;
        let offset = file.len() as u32;
        let signature = if offset == 0 { &self.prefix[..] } else { LOCAL };
        let mut common = Vec::with_capacity(24);
        for value in [20_u16, 0, 13, 0, 33] {
            common.extend_from_slice(&value.to_le_bytes());
        }
        for value in [crc32fast::hash(xml), packed.len() as u32, xml.len() as u32] {
            common.extend_from_slice(&value.to_le_bytes());
        }
        common.extend_from_slice(&(name.len() as u16).to_le_bytes());
        common.extend_from_slice(&[0; 2]);

        file.extend_from_slice(signature);
        file.extend_from_slice(&common);
        file.extend_from_slice(name.as_bytes());
        file.extend(packed);

        catalog.extend_from_slice(CENTRAL);
        catalog.extend_from_slice(&20_u16.to_le_bytes());
        catalog.extend_from_slice(&common);
        for value in [0_u16, 0, 1] {
            catalog.extend_from_slice(&value.to_le_bytes());
        }
        catalog.extend_from_slice(&0x20_u32.to_le_bytes());
        catalog.extend_from_slice(&offset.to_le_bytes());
        catalog.extend_from_slice(name.as_bytes());
        Ok(())
    }
}
