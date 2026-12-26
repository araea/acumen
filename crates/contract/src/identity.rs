//! 统一账号身份与会话纪元。
//!
//! 一个登录账号由 `platform + self_id` 唯一确定，规范字符串为 `platform:self_id`。
//! 适配器会话（进程/重连）由 `SessionEpoch { id, epoch }` 描述；跨 epoch 的旧事件、
//! 跨账号目标绝不允许隐式兜底。

use acumen_proto::satori_contract::SessionEpoch;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub fn normalize_platform_token(raw: &str) -> Result<String, String> {
    let p = raw.trim().to_ascii_lowercase();
    if p.is_empty() || p.len() > 64 {
        return Err(format!("invalid platform id: {raw:?}"));
    }
    if !p
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!("invalid platform id: {raw:?}"));
    }
    Ok(p)
}

pub fn validate_self_id(raw: &str) -> Result<String, String> {
    let id = raw.trim();
    if id.is_empty() || id.len() > 256 || id.contains(':') {
        return Err(format!("invalid self id: {raw:?}"));
    }
    if id.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("invalid self id: {raw:?}"));
    }
    Ok(id.to_string())
}

/// 规范登录 ID：`platform:self_id`。
pub fn canonical_login_id(platform: &str, self_id: &str) -> Result<String, String> {
    let platform = normalize_platform_token(platform)?;
    let self_id = validate_self_id(self_id)?;
    Ok(format!("{platform}:{self_id}"))
}

/// 解析并校验规范登录 ID；平台部分必须与 self_id 分离，不接受空值。
pub fn parse_login_id(raw: &str) -> Result<(String, String), String> {
    let raw = raw.trim();
    let (platform, self_id) = raw
        .split_once(':')
        .ok_or_else(|| format!("login id must be platform:self_id: {raw:?}"))?;
    let platform = normalize_platform_token(platform)?;
    let self_id = validate_self_id(self_id)?;
    Ok((platform, self_id))
}

/// 一次适配器连接会话的身份快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionStamp {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub session_epoch: u32,
    #[serde(default)]
    pub sequence: u64,
}

impl Default for SessionStamp {
    fn default() -> Self {
        Self {
            session_id: String::new(),
            session_epoch: 0,
            sequence: 0,
        }
    }
}

impl SessionStamp {
    pub fn new(session_id: impl Into<String>, session_epoch: u32, sequence: u64) -> Self {
        Self {
            session_id: session_id.into(),
            session_epoch,
            sequence,
        }
    }

    pub fn from_section(value: &Value) -> Option<Self> {
        let session = value.get("session")?;
        let id = session
            .get("id")
            .and_then(Value::as_str)?
            .trim()
            .to_string();
        let epoch = session
            .get("epoch")
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_i64().and_then(|n| (n >= 0).then_some(n as u64)))
            })
            .and_then(|n| u32::try_from(n).ok())?;
        let sequence = value.get("sequence").and_then(Value::as_u64).unwrap_or(0);
        if id.is_empty() || epoch == 0 {
            return None;
        }
        Some(Self {
            session_id: id,
            session_epoch: epoch,
            sequence,
        })
    }

    pub fn from_epoch(epoch: &SessionEpoch, sequence: u64) -> Self {
        Self {
            session_id: epoch.id.clone(),
            session_epoch: epoch.epoch,
            sequence,
        }
    }
}

/// 宿主内统一账号身份：所有事件、授权、发送与回执都从这里取值，不允许各自拼接。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountIdentity {
    pub login_id: String,
    pub platform: String,
    pub adapter: String,
    pub self_id: String,
    pub session: SessionEpoch,
}

impl AccountIdentity {
    pub fn new(
        platform: &str,
        adapter: &str,
        self_id: &str,
        session: SessionEpoch,
    ) -> Result<Self, String> {
        let platform = normalize_platform_token(platform)?;
        let adapter = adapter.trim();
        if adapter.is_empty() {
            return Err("adapter is required".into());
        }
        let self_id = validate_self_id(self_id)?;
        if session.id.trim().is_empty() || session.epoch == 0 {
            return Err("session id and epoch are required".into());
        }
        Ok(Self {
            login_id: format!("{platform}:{self_id}"),
            platform,
            adapter: adapter.to_string(),
            self_id,
            session,
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        let expect = canonical_login_id(&self.platform, &self.self_id)?;
        if self.login_id != expect {
            return Err(format!(
                "login_id {} does not match platform/self_id {expect}",
                self.login_id
            ));
        }
        if self.adapter.trim().is_empty() {
            return Err("adapter is required".into());
        }
        if self.session.id.trim().is_empty() || self.session.epoch == 0 {
            return Err("session id and epoch are required".into());
        }
        Ok(())
    }

    /// 事件里的 login 身份必须与当前连接身份一致；不一致即为跨账号事件，拒绝接收。
    pub fn accepts(&self, platform: &str, self_id: &str) -> bool {
        platform.eq_ignore_ascii_case(&self.platform) && self_id == self.self_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_id_round_trip_and_validation() {
        let id = canonical_login_id("QQ", "12345").unwrap();
        assert_eq!(id, "qq:12345");
        assert_eq!(parse_login_id(&id).unwrap(), ("qq".into(), "12345".into()));
        assert!(parse_login_id("qq").is_err());
        assert!(parse_login_id("qq:").is_err());
        assert!(parse_login_id(":123").is_err());
        assert!(parse_login_id("qq:a:b").is_err());
    }

    #[test]
    fn account_identity_requires_matching_login_and_session() {
        let sess = SessionEpoch {
            id: "s1".into(),
            epoch: 3,
        };
        let id = AccountIdentity::new("red", "satori-qq", "42", sess.clone()).unwrap();
        assert_eq!(id.login_id, "red:42");
        assert!(id.validate().is_ok());
        assert!(id.accepts("red", "42"));
        assert!(!id.accepts("red", "43"));
        assert!(!id.accepts("wechat", "42"));
        assert!(AccountIdentity::new("red", "", "42", sess).is_err());
    }

    #[test]
    fn session_stamp_parses_contract_envelope() {
        let value = serde_json::json!({
            "session": {"id": "s-9", "epoch": 7},
            "sequence": 12
        });
        let stamp = SessionStamp::from_section(&value).unwrap();
        assert_eq!(stamp, SessionStamp::new("s-9", 7, 12));
        assert!(
            SessionStamp::from_section(&serde_json::json!({"session": {"id": "", "epoch": 1}}))
                .is_none()
        );
        assert!(
            SessionStamp::from_section(&serde_json::json!({"session": {"id": "x", "epoch": 0}}))
                .is_none()
        );
    }
}
