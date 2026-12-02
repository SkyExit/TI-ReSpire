use std::collections::VecDeque;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nusb::transfer::{Buffer, Bulk, In, Out};
use nusb::{DeviceInfo, Endpoint, MaybeFuture};

use crate::{Error, Result};

const OUTER: usize = 12;
const INNER: usize = 16;
const MAX_FRAME: usize = OUTER + INNER + 4 + MAX_PAYLOAD;
pub const MAX_PAYLOAD: usize = 1440;
const COMPUTER: u8 = 0xfe;
const HANDHELD: u8 = 1;
const STREAM: u8 = 4;
const ACK: u8 = 0x80;
const IO_TIMEOUT: Duration = Duration::from_secs(3);
static NEXT_SEQUENCE: AtomicU16 = AtomicU16::new(0);
static NEXT_PORT: LazyLock<AtomicU16> = LazyLock::new(|| {
    // The handheld can retain retired service ports across host processes.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    AtomicU16::new((now ^ (now >> 32) ^ u128::from(std::process::id())) as u16)
});

fn be16(bytes: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

fn checksum(bytes: &[u8]) -> u16 {
    let sum = bytes.chunks(2).fold(0_u32, |sum, word| {
        sum + u32::from(u16::from_be_bytes([
            word[0],
            word.get(1).copied().unwrap_or(0),
        ]))
    });
    let folded = (sum & 0xffff) + (sum >> 16);
    ((folded & 0xffff) + (folded >> 16)) as u16
}

fn data_checksum(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0_u16, |acc, &byte| {
        let low = acc & 0xff;
        let mix = (low ^ ((low & 0xf) << 4)) << 8;
        ((u16::from(byte) << 8) | (acc >> 8)) ^ mix ^ (mix >> 5) ^ (mix >> 12)
    })
}

fn navnet(source_port: u16, destination_port: u16, payload: &[u8]) -> Result<Vec<u8>> {
    if payload.len() > MAX_PAYLOAD {
        return Err(Error::Protocol("NavNet-Nachricht zu groß"));
    }
    let mut out = vec![0; INNER];
    out[..4].copy_from_slice(&[0x54, 0xfd, 0x64, 0x00]);
    out[4..6].copy_from_slice(&source_port.to_be_bytes());
    out[6..8].copy_from_slice(&[0x64, 0x01]);
    out[8..10].copy_from_slice(&destination_port.to_be_bytes());
    if payload.len() >= 255 {
        out[12] = 255;
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    } else {
        out[12] = payload.len() as u8;
    }
    out.extend_from_slice(payload);
    let sum = data_checksum(&out[INNER..]);
    out[10..12].copy_from_slice(&sum.to_be_bytes());
    out[15] = out[..15].iter().copied().fold(0, u8::wrapping_add);
    Ok(out)
}

fn navnet_contents(bytes: &[u8]) -> Result<(u16, u16, &[u8])> {
    if bytes.len() < INNER
        || bytes[..2] != [0x54, 0xfd]
        || bytes[..15].iter().copied().fold(0, u8::wrapping_add) != bytes[15]
        || data_checksum(&bytes[INNER..]) != be16(bytes, 10)
    {
        return Err(Error::Protocol("Ungültige NavNet-Nachricht"));
    }
    let content = if bytes[12] == 255 {
        let extra = bytes
            .get(INNER..INNER + 4)
            .ok_or(Error::Protocol("NavNet-Längenfeld fehlt"))?;
        let size = u32::from_be_bytes(extra.try_into().expect("checked length")) as usize;
        bytes[INNER + 4..]
            .get(..size)
            .filter(|b| b.len() + INNER + 4 == bytes.len())
            .ok_or(Error::Protocol("Falsche NavNet-Nachrichtenlänge"))?
    } else {
        &bytes[INNER..]
    };
    if content.len() > MAX_PAYLOAD || (bytes[12] != 255 && content.len() != usize::from(bytes[12]))
    {
        return Err(Error::Protocol("Falsche NavNet-Nachrichtenlänge"));
    }
    Ok((be16(bytes, 4), be16(bytes, 8), content))
}

fn frame(header: [u8; 6], sequence: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(OUTER + data.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&((OUTER + data.len()) as u16).to_be_bytes());
    out.extend_from_slice(&sequence.to_be_bytes());
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(data);
    let sum = !checksum(&out);
    out[10..12].copy_from_slice(&sum.to_be_bytes());
    out
}

pub struct Link {
    read: Endpoint<Bulk, In>,
    write: Endpoint<Bulk, Out>,
    received: Vec<u8>,
    read_buffer: Option<Buffer>,
    write_buffer: Option<Buffer>,
    packets: VecDeque<Vec<u8>>,
    ready: bool,
    last_stream: Option<u16>,
}

impl Link {
    pub fn open(info: &DeviceInfo) -> Result<Self> {
        let device = info.open().wait()?;
        #[cfg(not(target_os = "windows"))]
        if device
            .active_configuration()
            .is_ok_and(|config| config.configuration_value() != 1)
            || device.active_configuration().is_err()
        {
            device.set_configuration(1).wait()?;
        }
        let config = device
            .active_configuration()
            .map_err(|_| Error::Protocol("Keine aktive USB-Konfiguration"))?;
        let descriptor = config
            .interfaces()
            .find(|interface| interface.interface_number() == 0)
            .ok_or(Error::Protocol("CX-II-USB-Schnittstelle fehlt"))?;
        let endpoints = descriptor
            .alt_settings()
            .find_map(|descriptor| {
                let mut endpoints = descriptor.endpoints().filter(|endpoint| {
                    endpoint.transfer_type() == nusb::descriptors::TransferType::Bulk
                });
                let one = endpoints.next()?.address();
                let two = endpoints
                    .find(|endpoint| endpoint.address() & 0x80 != one & 0x80)?
                    .address();
                Some(if one & 0x80 != 0 {
                    (one, two)
                } else {
                    (two, one)
                })
            })
            .ok_or(Error::Protocol("CX-II-Bulk-Endpunkte fehlen"))?;
        let interface = device.claim_interface(0).wait()?;
        let read = interface.endpoint::<Bulk, In>(endpoints.0)?;
        let write = interface.endpoint::<Bulk, Out>(endpoints.1)?;
        if std::env::var_os("TI_RESPIRE_TRACE_USB").is_some() {
            eprintln!(
                "USB config {}, IN {:#04x} ({}), OUT {:#04x} ({})",
                config.configuration_value(),
                endpoints.0,
                read.max_packet_size(),
                endpoints.1,
                write.max_packet_size()
            );
        }
        Ok(Self {
            read,
            write,
            received: Vec::with_capacity(MAX_FRAME),
            read_buffer: None,
            write_buffer: None,
            packets: VecDeque::new(),
            ready: false,
            last_stream: None,
        })
    }

    fn send_frame(&mut self, data: &[u8]) -> Result<()> {
        if std::env::var_os("TI_RESPIRE_TRACE_USB").is_some() {
            eprintln!("USB OUT {:02x?}", &data[..OUTER]);
        }
        let mut buffer = self
            .write_buffer
            .take()
            .unwrap_or_else(|| self.write.allocate(MAX_FRAME));
        buffer.clear();
        buffer.extend_from_slice(data);
        self.write.submit(buffer);
        let done = self
            .write
            .wait_next_complete(IO_TIMEOUT)
            .ok_or(Error::Timeout)?;
        done.status?;
        self.write_buffer = Some(done.buffer);
        if done.actual_len != data.len() {
            return Err(Error::Protocol("Unvollständige USB-Ausgabe"));
        }
        Ok(())
    }

    fn read_frame(&mut self, deadline: Instant) -> Result<Vec<u8>> {
        loop {
            if self.received.len() >= OUTER {
                let size = usize::from(be16(&self.received, 6));
                if !(OUTER..=MAX_FRAME).contains(&size) {
                    return Err(Error::Protocol("Ungültige NNSE-Länge"));
                }
                if self.received.len() >= size {
                    // CX II can append a zero byte to a completed bulk read
                    // containing a full-size file-data message.
                    let padded = size == MAX_FRAME
                        && self.received.len() == size + 1
                        && self.received.last() == Some(&0);
                    let bytes: Vec<_> = self.received.drain(..size).collect();
                    if padded {
                        self.received.clear();
                    }
                    if checksum(&bytes) != u16::MAX {
                        return Err(Error::Protocol("Falsche NNSE-Prüfsumme"));
                    }
                    return Ok(bytes);
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout);
            }
            if self.read.pending() == 0 {
                let size = self.read.max_packet_size().max(1);
                let len = MAX_FRAME.div_ceil(size) * size;
                let mut buffer = self
                    .read_buffer
                    .take()
                    .unwrap_or_else(|| self.read.allocate(len));
                buffer.clear();
                buffer.set_requested_len(len);
                self.read.submit(buffer);
            }
            let done = self.read.wait_next_complete(left).ok_or(Error::Timeout)?;
            if std::env::var_os("TI_RESPIRE_TRACE_USB").is_some() {
                eprintln!(
                    "USB IN {}, {:?}: {:02x?}",
                    done.actual_len,
                    done.status,
                    &done.buffer[..done.actual_len.min(OUTER)]
                );
            }
            done.status?;
            self.received
                .extend_from_slice(&done.buffer[..done.actual_len]);
            self.read_buffer = Some(done.buffer);
        }
    }

    fn emit(&mut self, service: u8, data: &[u8], ack: bool) -> Result<u16> {
        let sequence = NEXT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        self.send_frame(&frame(
            [0, service, COMPUTER, HANDHELD, 0, u8::from(ack)],
            sequence,
            data,
        ))?;
        Ok(sequence)
    }

    fn handle_frame(&mut self, bytes: Vec<u8>) -> Result<Option<u16>> {
        if !matches!(bytes[3], COMPUTER | 0xff) {
            return Ok(None);
        }
        let service = bytes[1];
        let sequence = be16(&bytes, 8);
        if service & ACK != 0 {
            return Ok((service == STREAM | ACK && bytes[2] == HANDHELD).then_some(sequence));
        }
        if bytes[5] & 1 != 0 {
            let header = [
                bytes[0],
                service | ACK,
                bytes[3],
                bytes[2],
                bytes[4],
                bytes[5] & !1,
            ];
            self.send_frame(&frame(header, sequence, &[]))?;
        }
        let data = &bytes[OUTER..];
        match (service, data.first()) {
            (1, Some(0)) => {
                self.last_stream = None;
                self.emit(1, &[0x80], false)?;
                self.emit(1, &[0x80], false)?;
            }
            (2, Some(0)) => {
                let mut response = [0; 17];
                response[0] = 0x80;
                let epoch = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                response[1..5].copy_from_slice(&(epoch as u32).to_be_bytes());
                self.emit(2, &response, false)?;
                self.ready = true;
            }
            (8, Some(1)) => {
                self.emit(8, &[0x81, 3], false)?;
            }
            (STREAM, _) if self.last_stream != Some(sequence) => {
                if self.packets.len() >= 32 {
                    return Err(Error::Protocol("Zu viele unerwartete NavNet-Nachrichten"));
                }
                self.last_stream = Some(sequence);
                let mut bytes = bytes;
                bytes.drain(..OUTER);
                self.packets.push_back(bytes);
            }
            _ => {}
        }
        Ok(None)
    }

    pub fn start(&mut self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_millis(850);
        while !self.ready {
            match self.read_frame(deadline) {
                Ok(bytes) => {
                    self.handle_frame(bytes)?;
                }
                Err(Error::Timeout) => break,
                Err(error) => return Err(error),
            }
        }
        if !self.ready {
            // WinUSB can open after the initial address advertisement. Offer
            // the normal address response once more before the first request.
            self.emit(1, &[0x80], false)?;
            let deadline = Instant::now() + Duration::from_millis(650);
            while !self.ready {
                match self.read_frame(deadline) {
                    Ok(bytes) => {
                        self.handle_frame(bytes)?;
                    }
                    Err(Error::Timeout) => break,
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }

    fn send(&mut self, source: u16, destination: u16, payload: &[u8]) -> Result<()> {
        let data = navnet(source, destination, payload)?;
        let sequence = self.emit(STREAM, &data, true)?;
        let deadline = Instant::now() + IO_TIMEOUT;
        loop {
            let bytes = self.read_frame(deadline)?;
            if self.handle_frame(bytes)? == Some(sequence) {
                return Ok(());
            }
        }
    }

    fn receive(&mut self, port: u16) -> Result<Vec<u8>> {
        let deadline = Instant::now() + IO_TIMEOUT;
        loop {
            if let Some(packet) = self.packets.pop_front() {
                let (source, destination, payload) = navnet_contents(&packet)?;
                if destination == port && source == 0xd3 {
                    return Err(Error::Protocol("Gerätedienst nicht verfügbar"));
                }
                if destination == port && !matches!(source, 0xfe | 0xff) {
                    return Ok(payload.to_vec());
                }
            } else {
                let bytes = self.read_frame(deadline)?;
                self.handle_frame(bytes)?;
            }
        }
    }

    pub fn service<T>(
        &mut self,
        destination: u16,
        work: impl FnOnce(&mut Service<'_>) -> Result<T>,
    ) -> Result<T> {
        let port = 0x8000 | (NEXT_PORT.fetch_add(1, Ordering::Relaxed) & 0x7fff);
        let result = work(&mut Service {
            link: self,
            port,
            destination,
        });
        if !matches!(&result, Err(Error::Timeout | Error::UsbTransfer(_))) {
            let closed = self.send(0x40de, destination, &port.to_be_bytes());
            if result.is_ok() {
                closed?;
            }
        }
        result
    }
}

pub struct Service<'a> {
    link: &'a mut Link,
    port: u16,
    destination: u16,
}

impl Service<'_> {
    pub fn send(&mut self, payload: &[u8]) -> Result<()> {
        self.link.send(self.port, self.destination, payload)
    }

    pub fn receive(&mut self) -> Result<Vec<u8>> {
        self.link.receive(self.port)
    }

    pub fn request(&mut self, payload: &[u8]) -> Result<Vec<u8>> {
        self.send(payload)?;
        self.receive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_checksums_and_long_navnet_payload() {
        assert_eq!(data_checksum(&[0, 0xff]), 0xff00);
        assert_eq!(data_checksum(&[0x05, 0, 0]), 0x57ad);
        assert_eq!(data_checksum(&[0x20, 0, 0, 0, 0, 0, 0, 0, 5, 1, 0]), 0xa095);

        let body = vec![0x42; MAX_PAYLOAD];
        let navnet = navnet(0x8001, 0x4060, &body).unwrap();
        assert_eq!(
            navnet_contents(&navnet).unwrap(),
            (0x8001, 0x4060, body.as_slice())
        );
        let packet = frame([0, STREAM, COMPUTER, HANDHELD, 0, 1], 0xffff, &navnet);
        assert_eq!(checksum(&packet), u16::MAX);
        assert_eq!(packet.len(), MAX_FRAME);
        let mut broken = navnet;
        broken[17] ^= 1;
        assert!(navnet_contents(&broken).is_err());
    }
}
