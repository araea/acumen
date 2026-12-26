use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

pub const PROTOCOL_MIN: u32 = 1;
/// v3 host supports protocol 1 (old plugins/hosts) and 2 (plugins requiring jobs/host 3.0).
/// v3 package manifests declare 2..2, so 2.x old hosts reject installation (PROTOCOL_MAX=1).
pub const PROTOCOL_MAX: u32 = 2;
pub const MAX_FRAME_BYTES: usize = 1 << 20;
pub const MAX_QUEUE_BYTES: usize = 8 << 20;
pub const MAX_RESULT_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProtoError {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub retryable: bool,
}

impl ProtoError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            retryable: false,
        }
    }
    pub fn retryable(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            retryable: true,
        }
    }
}

impl std::fmt::Display for ProtoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Frame {
    Hello {
        protocol: u32,
        host_version: String,
        plugin_id: String,
        plugin_version: String,
        generation: u64,
        permissions: Vec<String>,
        config: serde_json::Value,
        instance: serde_json::Value,
        max_frame: u32,
        #[serde(default)]
        host_protocol_max: u32,
    },
    Ready {
        protocol: u32,
        plugin_id: String,
        plugin_version: String,
        pid: u32,
        commands: Vec<String>,
        subscriptions: Vec<String>,
        config_ok: bool,
        config_error: Option<String>,
        /// 可选能力协商（v3 起）：jobs / events / 未来能力。旧宿主忽略此字段。
        #[serde(default)]
        capabilities: Vec<String>,
    },
    Request {
        id: u64,
        method: String,
        params: serde_json::Value,
        deadline_ms: u64,
    },
    Response {
        id: u64,
        ok: bool,
        #[serde(default)]
        result: Option<serde_json::Value>,
        #[serde(default)]
        error: Option<ProtoError>,
    },
    Cancel {
        id: u64,
        #[serde(default)]
        reason: Option<String>,
    },
    Event {
        event: String,
        data: serde_json::Value,
    },
    Log {
        level: String,
        message: String,
    },
}

impl Frame {
    pub fn response_ok(id: u64, result: serde_json::Value) -> Self {
        Frame::Response {
            id,
            ok: true,
            result: Some(result),
            error: None,
        }
    }
    pub fn response_err(id: u64, error: ProtoError) -> Self {
        Frame::Response {
            id,
            ok: false,
            result: None,
            error: Some(error),
        }
    }
}

#[derive(Debug)]
pub enum CodecError {
    Io(std::io::Error),
    TooLarge(usize),
    Invalid(String),
}

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodecError::Io(e) => write!(f, "frame io error: {e}"),
            CodecError::TooLarge(n) => write!(f, "frame too large: {n} > {MAX_FRAME_BYTES}"),
            CodecError::Invalid(s) => write!(f, "invalid frame: {s}"),
        }
    }
}
impl std::error::Error for CodecError {}
impl From<std::io::Error> for CodecError {
    fn from(value: std::io::Error) -> Self {
        CodecError::Io(value)
    }
}

pub fn encode_frame(frame: &Frame) -> Result<Vec<u8>, CodecError> {
    let body = serde_json::to_vec(frame).map_err(|e| CodecError::Invalid(e.to_string()))?;
    if body.len() > MAX_FRAME_BYTES {
        return Err(CodecError::TooLarge(body.len()));
    }
    let mut out = Vec::with_capacity(body.len() + 4);
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

pub fn decode_frame(body: &[u8]) -> Result<Frame, CodecError> {
    serde_json::from_slice(body).map_err(|e| CodecError::Invalid(e.to_string()))
}

pub fn read_frame_blocking<R: Read>(reader: &mut R) -> Result<Frame, CodecError> {
    let mut head = [0u8; 4];
    reader.read_exact(&mut head)?;
    let len = u32::from_be_bytes(head) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(CodecError::TooLarge(len));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    decode_frame(&body)
}

pub fn write_frame_blocking<W: Write>(writer: &mut W, frame: &Frame) -> Result<(), CodecError> {
    writer.write_all(&encode_frame(frame)?)?;
    writer.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_round_trip_and_limit() {
        let frame = Frame::Request {
            id: 7,
            method: "send_message".into(),
            params: serde_json::json!({"text": "hi"}),
            deadline_ms: 1000,
        };
        let bytes = encode_frame(&frame).unwrap();
        assert_eq!(&bytes[..4], &(bytes.len() as u32 - 4).to_be_bytes());
        let decoded = read_frame_blocking(&mut &bytes[..]).unwrap();
        assert!(matches!(decoded, Frame::Request { id: 7, .. }));
        let too_big = vec![b'x'; MAX_FRAME_BYTES + 1];
        let mut buf = Vec::new();
        buf.extend_from_slice(&(too_big.len() as u32).to_be_bytes());
        buf.extend_from_slice(&too_big);
        assert!(matches!(
            read_frame_blocking(&mut &buf[..]),
            Err(CodecError::TooLarge(_))
        ));
    }
}
