use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use ti_basic::{Access, Kind};

use crate::AppData;

pub const MAX_BRIDGE_LINE_BYTES: usize = 4 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);
const IO_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineSpec {
    pub name: String,
    #[serde(default)]
    pub params: Vec<String>,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub access: Access,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum BridgeRequest {
    Ping,
    WorkspaceStatus,
    ListLibrary {
        subfolder: Option<String>,
    },
    OpenDocument {
        path: String,
    },
    CreateDocument {
        name: String,
        subfolder: Option<String>,
        save: bool,
        definitions: Vec<RoutineSpec>,
    },
    ReadDocument {
        document: Option<String>,
    },
    GetDefinition {
        document: Option<String>,
        problem: Option<usize>,
        name: String,
    },
    UpsertDefinition {
        document: Option<String>,
        problem: Option<usize>,
        name: String,
        new_name: Option<String>,
        kind: Option<Kind>,
        access: Option<Access>,
        params: Option<Vec<String>>,
        body: String,
        save: Option<bool>,
    },
    PatchDefinition {
        document: Option<String>,
        problem: Option<usize>,
        name: String,
        old_text: String,
        new_text: String,
        save: Option<bool>,
    },
    CheckSyntax {
        document: Option<String>,
        problem: Option<usize>,
        name: Option<String>,
        code: Option<String>,
        kind: Option<Kind>,
    },
    RunExpression {
        document: Option<String>,
        expression: String,
    },
    SaveDocument {
        document: Option<String>,
        path: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeEnvelope {
    pub token: String,
    pub request: BridgeRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeResponse {
    pub ok: bool,
    pub data: serde_json::Value,
    #[serde(default)]
    pub error: Option<String>,
}

impl BridgeResponse {
    pub fn ok(data: serde_json::Value) -> Self {
        Self {
            ok: true,
            data,
            error: None,
        }
    }

    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: serde_json::Value::Null,
            error: Some(message.into()),
        }
    }
}

/// Sends a request to the running TI-ReSpire GUI if a live bridge is active.
/// Returns `None` if no live GUI instance is listening.
pub fn send(data: &AppData, request: BridgeRequest) -> Option<io::Result<BridgeResponse>> {
    let info = data.read_bridge().ok().flatten()?;
    let addr = SocketAddr::from(([127, 0, 0, 1], info.port));
    let mut stream = match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::ConnectionRefused
                    | io::ErrorKind::TimedOut
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::AddrNotAvailable
            ) =>
        {
            return None;
        }
        Err(error) => return Some(Err(error)),
    };
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let envelope = BridgeEnvelope {
        token: info.token,
        request,
    };
    let mut payload = match serde_json::to_vec(&envelope) {
        Ok(bytes) => bytes,
        Err(error) => return Some(Err(io::Error::new(io::ErrorKind::InvalidData, error))),
    };
    payload.push(b'\n');
    if let Err(error) = stream.write_all(&payload).and_then(|()| stream.flush()) {
        return Some(Err(error));
    }

    let mut reader = BufReader::new(stream);
    match read_bounded_line(&mut reader) {
        Ok(Some(line)) => match serde_json::from_str::<BridgeResponse>(&line) {
            Ok(response) => Some(Ok(response)),
            Err(error) => Some(Err(io::Error::new(io::ErrorKind::InvalidData, error))),
        },
        Ok(None) => Some(Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "Live-Bridge hat keine Antwort gesendet",
        ))),
        Err(error) => Some(Err(error)),
    }
}

pub fn read_bounded_line<R: BufRead>(reader: &mut R) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    let read = reader
        .take((MAX_BRIDGE_LINE_BYTES + 1) as u64)
        .read_until(b'\n', &mut buf)?;
    if read == 0 {
        return Ok(None);
    }
    if buf.len() > MAX_BRIDGE_LINE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Nachricht überschreitet das Größenlimit der Live-Bridge",
        ));
    }
    while buf.last().is_some_and(|&b| matches!(b, b'\n' | b'\r')) {
        buf.pop();
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::thread;

    use crate::BridgeInfo;

    use super::*;

    #[test]
    fn bridge_roundtrip_and_token_validation() {
        let dir = tempfile::tempdir().unwrap();
        let data = AppData::open(dir.path().to_path_buf()).unwrap();
        assert!(send(&data, BridgeRequest::Ping).is_none());

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let expected_token = "secret-token-123".to_owned();
        data.write_bridge(&BridgeInfo {
            port,
            token: expected_token.clone(),
            pid: std::process::id(),
        })
        .unwrap();

        let server_token = expected_token.clone();
        let handle = thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let line = read_bounded_line(&mut reader).unwrap().unwrap();
                let env: BridgeEnvelope = serde_json::from_str(&line).unwrap();
                let resp = if constant_time_eq(env.token.as_bytes(), server_token.as_bytes()) {
                    BridgeResponse::ok(serde_json::json!({"pong": true}))
                } else {
                    BridgeResponse::err("unauthorized")
                };
                let mut out = serde_json::to_vec(&resp).unwrap();
                out.push(b'\n');
                stream.write_all(&out).unwrap();
            }
        });

        let ok = send(&data, BridgeRequest::Ping).unwrap().unwrap();
        assert!(ok.ok);
        assert_eq!(ok.data["pong"], true);

        data.write_bridge(&BridgeInfo {
            port,
            token: "wrong-token".into(),
            pid: std::process::id(),
        })
        .unwrap();
        let denied = send(&data, BridgeRequest::Ping).unwrap().unwrap();
        assert!(!denied.ok);
        assert_eq!(denied.error.as_deref(), Some("unauthorized"));

        handle.join().unwrap();
        data.remove_bridge_if_pid(std::process::id());
        assert!(data.read_bridge().unwrap().is_none());
    }
}
