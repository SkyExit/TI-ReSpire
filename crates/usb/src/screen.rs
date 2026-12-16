use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;

use crate::{Error, Result, Session, be32, status};

pub const SCREEN_WIDTH: u16 = 320;
pub const SCREEN_HEIGHT: u16 = 240;

const SCREEN_RLE_SERVICE: u16 = 0x4024;
const PRESENTATION_SERVICE: u16 = 0x4052;
const PRES_RDY_FOR_DATA: u8 = 4;
const PRES_RQST_CLEANUP: u8 = 54;
const PRES_MAX_KEYS_PER_FRAME: u8 = 10;

const FRAME_KEY_PRESS: u32 = 50;
const FRAME_KEY: u32 = 51;
const FRAME_DELTA: u32 = 52;
const FRAME_COMPKEY: u32 = 65;
const FRAME_COMPDEL: u32 = 66;

const MAX_RLE_BYTES: usize = 512 * 1024;
const MAX_KEY_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveTransport {
    Presentation,
    ScreenRle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenFrame {
    pub width: u16,
    pub height: u16,
    /// Little-endian RGB565 pixel buffer (`width * height * 2` bytes).
    pub rgb565: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresentationUpdate {
    pub frame: ScreenFrame,
    pub keys: Vec<String>,
    pub is_keyframe: bool,
}

impl ScreenFrame {
    pub fn to_rgba(&self) -> Vec<u8> {
        let pixels = usize::from(self.width) * usize::from(self.height);
        let mut rgba = Vec::with_capacity(pixels * 4);
        for chunk in self.rgb565.chunks_exact(2).take(pixels) {
            let v = u16::from_le_bytes([chunk[0], chunk[1]]);
            let r5 = ((v >> 11) & 0x1f) as u8;
            let g6 = ((v >> 5) & 0x3f) as u8;
            let b5 = (v & 0x1f) as u8;
            rgba.push((r5 << 3) | (r5 >> 2));
            rgba.push((g6 << 2) | (g6 >> 4));
            rgba.push((b5 << 3) | (b5 >> 2));
            rgba.push(255);
        }
        rgba.resize(pixels * 4, 255);
        rgba
    }

    pub fn to_png(&self) -> Vec<u8> {
        let w = usize::from(self.width);
        let h = usize::from(self.height);
        let mut raw = Vec::with_capacity(h * (1 + w * 3));
        for y in 0..h {
            raw.push(0);
            let row_start = y * w * 2;
            for x in 0..w {
                let idx = row_start + x * 2;
                let (b0, b1) = (
                    self.rgb565.get(idx).copied().unwrap_or(0),
                    self.rgb565.get(idx + 1).copied().unwrap_or(0),
                );
                let v = u16::from_le_bytes([b0, b1]);
                let r5 = ((v >> 11) & 0x1f) as u8;
                let g6 = ((v >> 5) & 0x3f) as u8;
                let b5 = (v & 0x1f) as u8;
                raw.push((r5 << 3) | (r5 >> 2));
                raw.push((g6 << 2) | (g6 >> 4));
                raw.push((b5 << 3) | (b5 >> 2));
            }
        }
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        let _ = encoder.write_all(&raw);
        let idat = encoder.finish().unwrap_or_default();

        let mut png = Vec::with_capacity(64 + idat.len());
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        let mut ihdr = [0u8; 13];
        ihdr[0..4].copy_from_slice(&(self.width as u32).to_be_bytes());
        ihdr[4..8].copy_from_slice(&(self.height as u32).to_be_bytes());
        ihdr[8] = 8; // bit depth
        ihdr[9] = 2; // RGB
        write_png_chunk(&mut png, *b"IHDR", &ihdr);
        write_png_chunk(&mut png, *b"IDAT", &idat);
        write_png_chunk(&mut png, *b"IEND", &[]);
        png
    }
}

fn write_png_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let crc_start = out.len();
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    let crc = crc32fast::hash(&out[crc_start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn be16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

pub fn decode_rle2_32bit(input: &[u8], width: usize, height: usize) -> Result<Vec<u8>> {
    if input.is_empty() {
        return Err(Error::Protocol("Leere Live-Presenter-Bilddaten"));
    }
    let out_len = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(2))
        .ok_or(Error::Protocol("Ungültige Bildschirmabmessungen"))?;
    let mut out = vec![0u8; out_len];
    let mut r = 0usize;
    let mut w = 0usize;
    while r + 4 <= input.len() && w + 4 <= out_len {
        let word = &input[r..r + 4];
        out[w..w + 4].copy_from_slice(word);
        w += 4;
        r += 4;
        if r + 4 <= input.len() && &input[r..r + 4] == word {
            if w + 4 <= out_len {
                out[w..w + 4].copy_from_slice(word);
                w += 4;
            }
            r += 4;
            if r + 4 > input.len() {
                break;
            }
            let repeat = u32::from_le_bytes(input[r..r + 4].try_into().expect("checked 4 bytes"))
                as usize;
            r += 4;
            for _ in 0..repeat {
                if w + 4 > out_len {
                    return Ok(out);
                }
                out[w..w + 4].copy_from_slice(word);
                w += 4;
            }
        }
    }
    while r < input.len() && w < out_len {
        out[w] = input[r];
        w += 1;
        r += 1;
    }
    Ok(out)
}

pub fn apply_xor_delta(frame: &mut [u8], delta: &[u8]) {
    for (dst, src) in frame.iter_mut().zip(delta) {
        *dst ^= *src;
    }
}

pub fn decode_screen_rle32(input: &[u8], out_len: usize) -> Result<Vec<u8>> {
    if !out_len.is_multiple_of(4) {
        return Err(Error::Protocol("Ungültige 32-Bit-Bildpuffergröße"));
    }
    let mut out = Vec::with_capacity(out_len);
    let mut i = 0usize;
    while i < input.len() && out.len() < out_len {
        let tag = input[i] as i8;
        i += 1;
        if tag >= 0 {
            let count = (tag as usize) + 1;
            let word = input
                .get(i..i + 4)
                .ok_or(Error::Protocol("Abgeschnittene RLE32-Wiederholung"))?;
            i += 4;
            for _ in 0..count {
                if out.len() + 4 > out_len {
                    return Err(Error::Protocol("RLE32-Daten überschreiten Puffergröße"));
                }
                out.extend_from_slice(word);
            }
        } else {
            let count = (1_i32 - i32::from(tag)) as usize;
            let byte_len = count * 4;
            let slice = input
                .get(i..i + byte_len)
                .ok_or(Error::Protocol("Abgeschnittene RLE32-Literaldaten"))?;
            i += byte_len;
            if out.len() + slice.len() > out_len {
                return Err(Error::Protocol("RLE32-Daten überschreiten Puffergröße"));
            }
            out.extend_from_slice(slice);
        }
    }
    if out.len() != out_len {
        return Err(Error::Protocol("Unvollständige RLE32-Bilddaten"));
    }
    Ok(out)
}

pub fn decode_screen_rle8(input: &[u8], out_len: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(out_len);
    let mut i = 0usize;
    while i < input.len() && out.len() < out_len {
        let tag = input[i] as i8;
        i += 1;
        if tag >= 0 {
            let count = (tag as usize) + 1;
            let val = *input
                .get(i)
                .ok_or(Error::Protocol("Abgeschnittene RLE8-Wiederholung"))?;
            i += 1;
            if out.len() + count > out_len {
                return Err(Error::Protocol("RLE8-Daten überschreiten Puffergröße"));
            }
            out.resize(out.len() + count, val);
        } else {
            let count = (1_i32 - i32::from(tag)) as usize;
            let slice = input
                .get(i..i + count)
                .ok_or(Error::Protocol("Abgeschnittene RLE8-Literaldaten"))?;
            i += count;
            if out.len() + slice.len() > out_len {
                return Err(Error::Protocol("RLE8-Daten überschreiten Puffergröße"));
            }
            out.extend_from_slice(slice);
        }
    }
    if out.len() != out_len {
        return Err(Error::Protocol("Unvollständige RLE8-Bilddaten"));
    }
    Ok(out)
}

pub fn grayscale4_to_rgb565(packed: &[u8], width: u16, height: u16) -> Vec<u8> {
    let pixels = usize::from(width) * usize::from(height);
    let mut out = Vec::with_capacity(pixels * 2);
    for &byte in packed {
        for nibble in [(byte >> 4) & 0x0f, byte & 0x0f] {
            if out.len() >= pixels * 2 {
                break;
            }
            let level = 15 - nibble;
            let r5 = (level << 1) | (level >> 3);
            let g6 = (level << 2) | (level >> 2);
            let b5 = (level << 1) | (level >> 3);
            let rgb565 = (u16::from(r5) << 11) | (u16::from(g6) << 5) | u16::from(b5);
            out.extend_from_slice(&rgb565.to_le_bytes());
        }
    }
    out.resize(pixels * 2, 0);
    out
}

fn apply_indexed_delta(frame: &mut [u8], delta: &[u8]) -> Result<()> {
    if !delta.len().is_multiple_of(5) {
        return Err(Error::Protocol("Ungültiges Delta-Frame-Format"));
    }
    for chunk in delta.chunks_exact(5) {
        let idx = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as usize;
        if let Some(slot) = frame.get_mut(idx) {
            *slot = chunk[4];
        }
    }
    Ok(())
}

pub fn parse_key_tokens(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    text.trim_matches(|c: char| c == '\0' || c.is_whitespace())
        .split('-')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

pub struct PresentationStream<'a> {
    session: &'a mut Session,
    port: u16,
    framebuffer: Option<Vec<u8>>,
    closed: bool,
}

impl Session {
    pub fn screenshot(&mut self) -> Result<ScreenFrame> {
        self.link.service(SCREEN_RLE_SERVICE, |service| {
            let reply = service.request(&[0x00])?;
            if reply.len() < 15 || reply[0] != 0x01 {
                status(&reply, None)?;
                return Err(Error::Protocol("Ungültiger Screen-Capture-Header"));
            }
            let rle_len = be32(&reply[1..5]) as usize;
            let width = be16(&reply[9..11]);
            let height = be16(&reply[11..13]);
            let bpp = reply[13];
            if width == 0 || height == 0 || width > 640 || height > 480 || rle_len > MAX_RLE_BYTES {
                return Err(Error::Protocol("Ungültige Bildschirmabmessungen"));
            }
            let mut rle = Vec::with_capacity(rle_len);
            while rle.len() < rle_len {
                let pkt = service.receive()?;
                if !pkt.starts_with(&[0x02]) || pkt.len() <= 1 {
                    return Err(Error::Protocol("Ungültiges Screen-Capture-Datenpaket"));
                }
                let take = (rle_len - rle.len()).min(pkt.len() - 1);
                rle.extend_from_slice(&pkt[1..1 + take]);
            }
            let pixels = usize::from(width) * usize::from(height);
            let rgb565 = match bpp {
                16 => decode_screen_rle32(&rle, pixels * 2)?,
                4 => {
                    let packed = decode_screen_rle8(&rle, pixels.div_ceil(2))?;
                    grayscale4_to_rgb565(&packed, width, height)
                }
                _ => return Err(Error::Protocol("Nicht unterstützte Farbtiefe")),
            };
            Ok(ScreenFrame {
                width,
                height,
                rgb565,
            })
        })
    }

    pub fn open_presentation(&mut self) -> PresentationStream<'_> {
        let port = self.link.next_port();
        PresentationStream {
            session: self,
            port,
            framebuffer: None,
            closed: false,
        }
    }
}

impl PresentationStream<'_> {
    pub fn next_frame(&mut self, interval_ms: u16) -> Result<PresentationUpdate> {
        let req = [
            PRES_RDY_FOR_DATA,
            (interval_ms >> 8) as u8,
            (interval_ms & 0xff) as u8,
            PRES_MAX_KEYS_PER_FRAME,
        ];
        self.session
            .link
            .send_on(self.port, PRESENTATION_SERVICE, &req)?;
        let first = self.session.link.receive_on(self.port)?;
        if first.len() < 12 {
            if first.starts_with(&[0xff]) {
                status(&first, None)?;
            }
            return Err(Error::Protocol("Unvollständiger Live-Presenter-Header"));
        }
        let frame_type = be32(&first[0..4]);
        let rle_size = be32(&first[4..8]) as usize;
        let key_size = be32(&first[8..12]) as usize;
        if rle_size > MAX_RLE_BYTES || key_size > MAX_KEY_BYTES {
            return Err(Error::Protocol("Live-Presenter-Datenpaket zu groß"));
        }
        let total = rle_size + key_size;
        let mut payload = Vec::with_capacity(total);
        let initial = first.len() - 12;
        payload.extend_from_slice(&first[12..12 + initial.min(total)]);
        while payload.len() < total {
            let chunk = self.session.link.receive_on(self.port)?;
            let take = (total - payload.len()).min(chunk.len());
            payload.extend_from_slice(&chunk[..take]);
        }
        let rle_bytes = &payload[..rle_size];
        let key_bytes = &payload[rle_size..total];
        let keys = parse_key_tokens(key_bytes);

        let w = usize::from(SCREEN_WIDTH);
        let h = usize::from(SCREEN_HEIGHT);
        let (rgb565, is_keyframe) = match frame_type {
            FRAME_COMPKEY => {
                let decoded = decode_rle2_32bit(rle_bytes, w, h)?;
                self.framebuffer = Some(decoded.clone());
                (decoded, true)
            }
            FRAME_COMPDEL => {
                if rle_bytes.is_empty() {
                    let prev = self
                        .framebuffer
                        .as_ref()
                        .ok_or(Error::Protocol("Delta-Frame ohne Keyframe"))?;
                    (prev.clone(), false)
                } else {
                    let decoded_delta = decode_rle2_32bit(rle_bytes, w, h)?;
                    if let Some(prev) = self.framebuffer.as_mut() {
                        apply_xor_delta(prev, &decoded_delta);
                        (prev.clone(), false)
                    } else {
                        self.framebuffer = Some(decoded_delta.clone());
                        (decoded_delta, true)
                    }
                }
            }
            FRAME_KEY_PRESS => {
                let prev = self
                    .framebuffer
                    .as_ref()
                    .ok_or(Error::Protocol("Key-Frame ohne Keyframe"))?;
                (prev.clone(), false)
            }
            FRAME_KEY => {
                let packed = decode_screen_rle8(rle_bytes, (w * h).div_ceil(2))?;
                self.framebuffer = Some(packed.clone());
                (grayscale4_to_rgb565(&packed, SCREEN_WIDTH, SCREEN_HEIGHT), true)
            }
            FRAME_DELTA => {
                let prev = self
                    .framebuffer
                    .as_mut()
                    .ok_or(Error::Protocol("Delta-Frame ohne Keyframe"))?;
                if !rle_bytes.is_empty() {
                    apply_indexed_delta(prev, rle_bytes)?;
                }
                (grayscale4_to_rgb565(prev, SCREEN_WIDTH, SCREEN_HEIGHT), false)
            }
            _ => return Err(Error::Protocol("Unbekannter Live-Presenter-Frame-Typ")),
        };

        Ok(PresentationUpdate {
            frame: ScreenFrame {
                width: SCREEN_WIDTH,
                height: SCREEN_HEIGHT,
                rgb565,
            },
            keys,
            is_keyframe,
        })
    }

    pub fn close(mut self) -> Result<()> {
        self.close_inner()
    }

    fn close_inner(&mut self) -> Result<()> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        let cleanup_res = self.session.link.send_on(
            self.port,
            PRESENTATION_SERVICE,
            &[PRES_RQST_CLEANUP, 0, 0, 0],
        );
        let close_res = self.session.link.close_service(self.port, PRESENTATION_SERVICE);
        cleanup_res.and(close_res)
    }
}

impl Drop for PresentationStream<'_> {
    fn drop(&mut self) {
        let _ = self.close_inner();
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use flate2::read::ZlibDecoder;

    use super::*;

    #[test]
    fn decode_rle2_32bit_expands_literals_and_runs_and_clamps_bounds() {
        // Two pixels (4 bytes): word A, then word A again + count 3 -> total 5 copies of word A,
        // followed by literal word B.
        let word_a = [0x11, 0x22, 0x33, 0x44];
        let word_b = [0xaa, 0xbb, 0xcc, 0xdd];
        let mut encoded = Vec::new();
        encoded.extend_from_slice(&word_a);
        encoded.extend_from_slice(&word_a);
        encoded.extend_from_slice(&3_u32.to_le_bytes());
        encoded.extend_from_slice(&word_b);

        let decoded = decode_rle2_32bit(&encoded, 12, 1).unwrap();
        assert_eq!(decoded.len(), 24);
        for chunk in decoded[0..20].chunks_exact(4) {
            assert_eq!(chunk, word_a);
        }
        assert_eq!(&decoded[20..24], &word_b);

        // Oversized repeat count must clamp cleanly instead of panicking or overflowing.
        let mut corrupt = Vec::new();
        corrupt.extend_from_slice(&word_a);
        corrupt.extend_from_slice(&word_a);
        corrupt.extend_from_slice(&u32::MAX.to_le_bytes());
        let clamped = decode_rle2_32bit(&corrupt, 4, 2).unwrap();
        assert_eq!(clamped.len(), 16);
        for chunk in clamped.chunks_exact(4) {
            assert_eq!(chunk, word_a);
        }
    }

    #[test]
    fn apply_xor_delta_roundtrips_keyframe_and_empty_delta_is_noop() {
        let mut frame = vec![0x12, 0x34, 0x56, 0x78];
        let snapshot = frame.clone();
        apply_xor_delta(&mut frame, &[]);
        assert_eq!(frame, snapshot);

        let target = vec![0x12, 0xff, 0x00, 0x78];
        let delta: Vec<u8> = frame.iter().zip(&target).map(|(a, b)| a ^ b).collect();
        apply_xor_delta(&mut frame, &delta);
        assert_eq!(frame, target);
    }

    #[test]
    fn decode_screen_rle32_handles_repeats_literals_and_truncation() {
        // Repeat 3x word_a (tag = 2), then 2 literal words (tag = -1 -> 1 - (-1) = 2)
        let word_a = [0x01, 0x02, 0x03, 0x04];
        let word_b = [0x10, 0x20, 0x30, 0x40];
        let word_c = [0x50, 0x60, 0x70, 0x80];
        let mut encoded = Vec::new();
        encoded.push(2);
        encoded.extend_from_slice(&word_a);
        encoded.push((-1_i8) as u8);
        encoded.extend_from_slice(&word_b);
        encoded.extend_from_slice(&word_c);

        let decoded = decode_screen_rle32(&encoded, 20).unwrap();
        assert_eq!(&decoded[0..4], &word_a);
        assert_eq!(&decoded[4..8], &word_a);
        assert_eq!(&decoded[8..12], &word_a);
        assert_eq!(&decoded[12..16], &word_b);
        assert_eq!(&decoded[16..20], &word_c);

        // Truncated input returns Err
        assert!(decode_screen_rle32(&encoded[..3], 20).is_err());
    }

    #[test]
    fn screen_frame_to_rgba_and_png_roundtrip_with_valid_crc_and_zlib() {
        // Pure red (0xf800), pure green (0x07e0), pure blue (0x001f), white (0xffff)
        let mut rgb565 = Vec::new();
        for px in [0xf800_u16, 0x07e0, 0x001f, 0xffff] {
            rgb565.extend_from_slice(&px.to_le_bytes());
        }
        let frame = ScreenFrame {
            width: 2,
            height: 2,
            rgb565,
        };
        assert_eq!(
            frame.to_rgba(),
            vec![
                255, 0, 0, 255, // red
                0, 255, 0, 255, // green
                0, 0, 255, 255, // blue
                255, 255, 255, 255, // white
            ]
        );

        let png = frame.to_png();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");

        let mut pos = 8;
        let mut chunks = Vec::new();
        let mut idat_data = Vec::new();
        while pos < png.len() {
            let len = u32::from_be_bytes(png[pos..pos + 4].try_into().unwrap()) as usize;
            let kind = &png[pos + 4..pos + 8];
            let data = &png[pos + 8..pos + 8 + len];
            let crc = u32::from_be_bytes(png[pos + 8 + len..pos + 12 + len].try_into().unwrap());
            assert_eq!(crc, crc32fast::hash(&png[pos + 4..pos + 8 + len]));
            if kind == b"IDAT" {
                idat_data.extend_from_slice(data);
            }
            chunks.push((kind.to_vec(), data.to_vec()));
            pos += 12 + len;
        }
        assert_eq!(chunks.first().unwrap().0, b"IHDR");
        assert_eq!(
            u32::from_be_bytes(chunks[0].1[0..4].try_into().unwrap()),
            2
        );
        assert_eq!(
            u32::from_be_bytes(chunks[0].1[4..8].try_into().unwrap()),
            2
        );
        assert_eq!(chunks.last().unwrap().0, b"IEND");

        let mut decoder = ZlibDecoder::new(&idat_data[..]);
        let mut scanlines = Vec::new();
        decoder.read_to_end(&mut scanlines).unwrap();
        assert_eq!(
            scanlines,
            vec![
                0, 255, 0, 0, 0, 255, 0, // row 0: filter 0 + red + green
                0, 0, 0, 255, 255, 255, 255, // row 1: filter 0 + blue + white
            ]
        );
    }

    #[test]
    fn parse_key_tokens_splits_dash_delimited_payload() {
        assert_eq!(
            parse_key_tokens(b"1-2-plus-3-enter\0\0"),
            vec!["1", "2", "plus", "3", "enter"]
        );
        assert!(parse_key_tokens(b"\0\0  ").is_empty());
        assert_eq!(parse_key_tokens(b"-ctrl-"), vec!["ctrl"]);
    }
}
