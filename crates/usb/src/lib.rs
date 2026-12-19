//! File access and live presentation over the TI-Nspire CX II's USB services.

mod notification;
mod screen;
mod transaction;
mod wire;

use std::fmt;
use std::io::{self, Write};

use nusb::MaybeFuture;
use nusb::hotplug::HotplugWatch;

pub use nusb::DeviceId;
pub use nusb::hotplug::HotplugEvent;
pub use screen::{
    LiveTransport, PresentationStream, PresentationUpdate, SCREEN_HEIGHT, SCREEN_WIDTH,
    ScreenFrame, apply_xor_delta, decode_rle2_32bit, decode_screen_rle8, decode_screen_rle32,
    grayscale4_to_rgb565, parse_key_tokens,
};
pub use transaction::{Expected, digest};

use wire::{Link, MAX_PAYLOAD};

const VID: u16 = 0x0451;
const PID: u16 = 0xe022;
const FILE_SERVICE: u16 = 0x4060;
const INFO_SERVICE: u16 = 0x4020;
const MAX_FILE: usize = 64 * 1024 * 1024;

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("USB-Zugriff fehlgeschlagen: {0}")]
    Usb(#[from] nusb::Error),
    #[error("USB-Transfer fehlgeschlagen: {0}")]
    UsbTransfer(#[from] nusb::transfer::TransferError),
    #[error(
        "Der Taschenrechner antwortet nicht. Gerät aktivieren, andere TI-App schließen und USB-Verbindung prüfen."
    )]
    Timeout,
    #[error("CX-II-Protokollfehler: {0}")]
    Protocol(&'static str),
    #[error("Gerät meldet Fehler 0x{0:02x}")]
    Status(u8),
    #[error("Datei oder Ordner auf dem Gerät fehlt: {0}")]
    Missing(DevicePath),
    #[error("Ungültiger Gerätepfad: {0}")]
    Path(String),
    #[error("Das Gerätedokument hat sich geändert oder der Name ist bereits belegt: {0}")]
    Conflict(DevicePath),
    #[error("Die Datei ist größer als das dokumentierte Übertragungslimit der App")]
    Limit,
    #[error("Die Rückleseprüfung des Uploads ist fehlgeschlagen")]
    Verify,
    #[error("Gerätespeicherung abgebrochen. Prüfe {path} und gegebenenfalls {recovery}. {cause}")]
    Recovery {
        path: DevicePath,
        recovery: DevicePath,
        #[source]
        cause: Box<Error>,
    },
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DevicePath(String);

impl DevicePath {
    pub fn root() -> Self {
        Self("/".into())
    }

    pub fn library() -> Self {
        Self("/MyLib".into())
    }

    pub fn parse(path: &str) -> Result<Self> {
        if path == "/" {
            return Ok(Self::root());
        }
        let path = path.strip_prefix('/').unwrap_or(path).trim_end_matches('/');
        let valid = !path.is_empty()
            && path.len() <= 240
            && path.split('/').all(|part| {
                !part.is_empty()
                    && !matches!(part, "." | "..")
                    && !part.chars().any(|c| {
                        c.is_control()
                            || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                    })
            });
        if !valid {
            return Err(Error::Path(path.into()));
        }
        Ok(Self(format!("/{path}")))
    }

    pub fn join(&self, name: &str) -> Result<Self> {
        if name.is_empty() || name.contains('/') {
            return Err(Error::Path(name.into()));
        }
        Self::parse(&format!("{}/{name}", self.0.trim_end_matches('/')))
    }

    pub fn parent(&self) -> Self {
        let (prefix, _) = self.0.rsplit_once('/').expect("absolute device path");
        if prefix.is_empty() {
            Self::root()
        } else {
            Self(prefix.into())
        }
    }

    pub fn name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or("")
    }

    fn padded(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(self.0.as_bytes());
        out.resize(out.len() + 1 + 8_usize.saturating_sub(self.0.len()), 0);
    }

    fn tns(&self) -> Result<()> {
        self.name()
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("tns"))
            .then_some(())
            .ok_or_else(|| Error::Path(self.0.clone()))
    }
}

impl fmt::Display for DevicePath {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.0)
    }
}

#[derive(Debug, Clone)]
pub struct Device(nusb::DeviceInfo);

impl Device {
    pub fn id(&self) -> DeviceId {
        self.0.id()
    }

    pub fn label(&self) -> &str {
        self.0.product_string().unwrap_or("TI-Nspire CX II")
    }

    pub fn serial(&self) -> Option<&str> {
        self.0.serial_number()
    }

    pub fn open(&self) -> Result<Session> {
        let mut link = Link::open(&self.0)?;
        link.start()?;
        Ok(Session {
            link,
            label: self.label().into(),
        })
    }
}

pub fn devices() -> Result<Vec<Device>> {
    let devices = match nusb::list_devices().wait() {
        Err(error) if missing_usb_bus(&error) => return Ok(Vec::new()),
        result => result?,
    };
    Ok(devices
        .filter(|device| device.vendor_id() == VID && device.product_id() == PID)
        .map(Device)
        .collect())
}

pub fn watch_devices() -> Result<HotplugWatch> {
    Ok(nusb::watch_devices()?)
}

fn missing_usb_bus(error: &nusb::Error) -> bool {
    // nusb reports a missing USB directory as Other with the Linux errno ENOENT.
    cfg!(target_os = "linux")
        && error.os_error() == Some(2)
        && !std::path::Path::new("/sys/bus/usb/devices").is_dir()
}

#[derive(Debug, Clone)]
pub struct Info {
    pub model: String,
    pub os: String,
    pub storage_free: u64,
    pub storage_total: u64,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: DevicePath,
    pub folder: bool,
    pub size: u32,
    /// Firmware metadata. The on-wire field is not a verified wall-clock time.
    pub device_date: u32,
}

pub struct Session {
    link: Link,
    label: String,
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes.try_into().expect("checked four-byte field"))
}

fn status(response: &[u8], path: Option<&DevicePath>) -> Result<()> {
    match response {
        [0xff, 0] => Ok(()),
        [0xff, 0x0a] if path.is_some() => Err(Error::Missing(path.expect("path checked").clone())),
        [0xff, code] => Err(Error::Status(*code)),
        _ => Err(Error::Protocol("Statusantwort erwartet")),
    }
}

fn listing_entry(reply: &[u8], folder: &DevicePath) -> Result<Entry> {
    if reply.len() < 3 || reply[0] != 0x10 {
        status(reply, Some(folder))?;
        return Err(Error::Protocol("Verzeichniseintrag erwartet"));
    }
    let fields = &reply[3..];
    let end = fields
        .iter()
        .position(|&b| b == 0)
        .ok_or(Error::Protocol("USB-Dateiname nicht abgeschlossen"))?;
    let name = std::str::from_utf8(&fields[..end])
        .map_err(|_| Error::Protocol("USB-Dateiname außerhalb von UTF-8"))?;
    let attributes = fields
        .get(end.max(8) + 1..)
        .filter(|b| b.len() >= 10)
        .ok_or(Error::Protocol("Fehlende USB-Dateiattribute"))?;
    if name.is_empty() {
        return Err(Error::Protocol("Leerer USB-Dateiname"));
    }
    Ok(Entry {
        path: folder.join(name)?,
        folder: attributes[8] != 0,
        size: be32(&attributes[..4]),
        device_date: be32(&attributes[4..8]),
    })
}

impl Session {
    pub fn info(&mut self) -> Result<Info> {
        let label = self.label.clone();
        self.link.service(INFO_SERVICE, |service| {
            let properties = service.request(&[1])?;
            if !properties.starts_with(&[1]) || properties.len() < 41 {
                return Err(Error::Protocol("Unvollständige Geräteinformationen"));
            }
            let name = service.request(&[2])?;
            let model = name
                .strip_prefix(&[2])
                .and_then(|bytes| std::str::from_utf8(bytes.split(|b| *b == 0).next()?).ok())
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map_or(label, str::to_owned);
            let version = &properties[37..41];
            let os = format!(
                "{}.{}.{}.{}",
                version[0],
                version[1] / 10,
                version[1] % 10,
                u16::from_be_bytes([version[2], version[3]])
            );
            let storage_free =
                u64::from_be_bytes(properties[1..9].try_into().expect("checked properties"));
            let storage_total =
                u64::from_be_bytes(properties[9..17].try_into().expect("checked properties"));
            Ok(Info {
                model,
                os,
                storage_free,
                storage_total,
            })
        })
    }

    pub fn list(&mut self, folder: &DevicePath) -> Result<Vec<Entry>> {
        self.link.service(FILE_SERVICE, |service| {
            let mut request = vec![0x0d];
            folder.padded(&mut request);
            request.push(0);
            status(&service.request(&request)?, Some(folder))?;
            let mut entries = Vec::new();
            for _ in 0..10_000 {
                let reply = service.request(&[0x0e])?;
                if reply == [0xff, 0x11] {
                    status(&service.request(&[0x0f])?, Some(folder))?;
                    entries.sort_by(|a: &Entry, b: &Entry| {
                        b.folder.cmp(&a.folder).then_with(|| {
                            a.path
                                .name()
                                .to_lowercase()
                                .cmp(&b.path.name().to_lowercase())
                        })
                    });
                    return Ok(entries);
                }
                entries.push(listing_entry(&reply, folder)?);
            }
            let _ = service.request(&[0x0f]);
            Err(Error::Protocol("Zu viele Verzeichniseinträge"))
        })
    }

    pub fn stat(&mut self, path: &DevicePath) -> Result<Entry> {
        self.link.service(FILE_SERVICE, |service| {
            let mut request = vec![0x20, 1];
            path.padded(&mut request);
            request.push(0);
            let reply = service.request(&request)?;
            if reply.len() < 11 || reply[0] != 0x20 {
                status(&reply, Some(path))?;
                return Err(Error::Protocol("Dateiattribute erwartet"));
            }
            Ok(Entry {
                path: path.clone(),
                folder: reply[9] != 0,
                size: be32(&reply[1..5]),
                device_date: be32(&reply[5..9]),
            })
        })
    }

    pub fn mkdir(&mut self, path: &DevicePath) -> Result<()> {
        if path == &DevicePath::root() {
            return Err(Error::Path(path.to_string()));
        }
        self.link.service(FILE_SERVICE, |service| {
            let mut request = vec![0x0a, 3];
            path.padded(&mut request);
            status(&service.request(&request)?, Some(path))
        })
    }

    pub fn download(&mut self, path: &DevicePath) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        self.download_into(path, &mut data)?;
        Ok(data)
    }

    pub fn download_into(&mut self, path: &DevicePath, destination: &mut impl Write) -> Result<()> {
        self.download_file(path, destination)?;
        self.dismiss_transfer_dialog(false);
        Ok(())
    }

    fn download_file(&mut self, path: &DevicePath, destination: &mut impl Write) -> Result<()> {
        path.tns()?;
        self.link.service(FILE_SERVICE, |service| {
            let mut request = vec![0x07, 1];
            path.padded(&mut request);
            let reply = service.request(&request)?;
            if reply.len() < 15 || !reply.starts_with(&[0x03, 1]) {
                status(&reply, Some(path))?;
                return Err(Error::Protocol("Dateilänge erwartet"));
            }
            let size = be32(&reply[11..15]) as usize;
            if size > MAX_FILE {
                return Err(Error::Limit);
            }
            service.send(&[4])?;
            let mut remaining = size;
            while remaining != 0 {
                let payload = service.receive()?;
                if !payload.starts_with(&[5]) || payload.len() <= 1 || payload.len() > remaining + 1
                {
                    return Err(Error::Protocol("Unvollständiger USB-Dateiblock"));
                }
                destination.write_all(&payload[1..])?;
                remaining -= payload.len() - 1;
            }
            service.send(&[0xff, 0])
        })
    }

    fn write_file(&mut self, path: &DevicePath, data: &[u8]) -> Result<()> {
        path.tns()?;
        if data.len() > MAX_FILE {
            return Err(Error::Limit);
        }
        self.link.service(FILE_SERVICE, |service| {
            let mut request = vec![0x03, 1];
            path.padded(&mut request);
            request.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let response = service.request(&request)?;
            if response.first() != Some(&4) {
                status(&response, Some(path))?;
                return Err(Error::Protocol("Upload wurde abgelehnt"));
            }
            let mut message = Vec::with_capacity(MAX_PAYLOAD);
            for chunk in data.chunks(MAX_PAYLOAD - 1) {
                message.clear();
                message.push(5);
                message.extend_from_slice(chunk);
                service.send(&message)?;
            }
            status(&service.receive()?, Some(path))
        })
    }

    fn rename(&mut self, from: &DevicePath, to: &DevicePath) -> Result<()> {
        self.link.service(FILE_SERVICE, |service| {
            let mut request = vec![0x21, 1];
            from.padded(&mut request);
            to.padded(&mut request);
            request.push(0);
            if request.len() > 254 {
                return Err(Error::Path(to.to_string()));
            }
            status(&service.request(&request)?, Some(from))
        })
    }

    fn remove_file(&mut self, path: &DevicePath) -> Result<()> {
        path.tns()?;
        self.link.service(FILE_SERVICE, |service| {
            let mut request = vec![0x09, 1];
            path.padded(&mut request);
            request.push(0);
            status(&service.request(&request)?, Some(path))
        })
    }

    pub fn upload_verified(
        &mut self,
        path: &DevicePath,
        expected: Expected,
        data: &[u8],
        backup: impl FnOnce(&[u8]) -> io::Result<()>,
    ) -> Result<()> {
        path.tns()?;
        let removed_previous = transaction::upload(self, path, expected, data, backup)?;
        self.dismiss_transfer_dialog(removed_previous);
        Ok(())
    }
}
