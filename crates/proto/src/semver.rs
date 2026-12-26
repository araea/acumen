use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Semver {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Semver {
    pub fn parse(text: &str) -> Option<Self> {
        let core = text.trim().trim_start_matches('v');
        let core = core.split(['-', '+']).next()?;
        let mut parts = core.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }
}

pub fn version_satisfies(version: &str, req: &str) -> bool {
    let req = req.trim();
    if req.is_empty() || req == "*" {
        return true;
    }
    let Some(v) = Semver::parse(version) else {
        return false;
    };
    for part in req.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (op, rest) = if let Some(r) = part.strip_prefix(">=") {
            (">=", r)
        } else if let Some(r) = part.strip_prefix("<=") {
            ("<=", r)
        } else if let Some(r) = part.strip_prefix('>') {
            (">", r)
        } else if let Some(r) = part.strip_prefix('<') {
            ("<", r)
        } else if let Some(r) = part.strip_prefix('^') {
            ("^", r)
        } else if let Some(r) = part.strip_prefix('~') {
            ("~", r)
        } else if let Some(r) = part.strip_prefix('=') {
            ("=", r)
        } else {
            ("^", part)
        };
        let Some(target) = Semver::parse(rest) else {
            return false;
        };
        let ok = match op {
            ">=" => v >= target,
            "<=" => v <= target,
            ">" => v > target,
            "<" => v < target,
            "=" => v == target,
            "~" => v.major == target.major && v.minor == target.minor && v >= target,
            "^" => {
                if target.major > 0 {
                    v.major == target.major && v >= target
                } else if target.minor > 0 {
                    v.major == 0 && v.minor == target.minor && v >= target
                } else {
                    v == target
                }
            }
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProtocolRange {
    pub min: u32,
    pub max: u32,
}

impl Default for ProtocolRange {
    fn default() -> Self {
        Self { min: 1, max: 1 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_rules() {
        assert!(version_satisfies("2.1.0", "^2.0.0"));
        assert!(!version_satisfies("3.0.0", "^2.0.0"));
        assert!(version_satisfies("2.1.5", ">=2.1.0,<2.2.0"));
        assert!(version_satisfies("0.2.3", "^0.2.1"));
        assert!(!version_satisfies("0.3.0", "^0.2.1"));
        assert!(Semver::parse("v2.0.0-beta").is_some());
    }
}
