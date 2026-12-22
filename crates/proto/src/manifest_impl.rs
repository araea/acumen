use crate::frame::{PROTOCOL_MAX, PROTOCOL_MIN};
use crate::manifest::*;
use crate::semver::Semver;
use std::collections::BTreeMap;

pub fn safe_relative_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') || path.contains('\0') {
        return false;
    }
    if path.chars().any(|c| c.is_control()) {
        return false;
    }
    path.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        && !id.starts_with('-')
}

impl Manifest {
    pub fn feature_ids(&self) -> Vec<String> {
        if self.features.is_empty() { vec![self.id.clone()] } else { self.features.clone() }
    }

    pub fn requires_permission(&self, permission: &str) -> bool {
        self.permissions.iter().any(|p| p == permission)
    }

    pub fn validate(&self) -> Result<(), Vec<String>> {
        self.validate_impl(true)
    }

    pub fn validate_declaration(&self) -> Result<(), Vec<String>> {
        self.validate_impl(false)
    }

    fn validate_impl(&self, check_files: bool) -> Result<(), Vec<String>> {
        let mut e = Vec::new();
        if self.manifest_version != 1 {
            e.push(format!("manifest_version must be 1, got {}", self.manifest_version));
        }
        if !valid_id(&self.id) {
            e.push(format!("invalid package id: {}", self.id));
        }
        if Semver::parse(&self.version).is_none() {
            e.push(format!("invalid semver: {}", self.version));
        }
        if self.display_name.trim().is_empty() {
            e.push("display_name is required".into());
        }
        if self.protocol.min > self.protocol.max
            || self.protocol.min < PROTOCOL_MIN
            || self.protocol.max > PROTOCOL_MAX
        {
            e.push(format!("unsupported protocol range {}..{}", self.protocol.min, self.protocol.max));
        }
        if self.platform.os.is_empty() || self.platform.arch.is_empty() || self.platform.abi.is_empty() {
            e.push("platform os/arch/abi required".into());
        }
        for feature in self.feature_ids() {
            if !valid_id(&feature) {
                e.push(format!("invalid feature id: {feature}"));
            }
        }
        for perm in &self.permissions {
            if !PERMISSIONS.contains(&perm.as_str()) {
                e.push(format!("unknown permission: {perm}"));
            }
        }
        let mut fields = BTreeMap::new();
        for f in &self.config {
            if f.key.trim().is_empty() || fields.insert(f.key.clone(), ()).is_some() {
                e.push(format!("empty or duplicate config key: {}", f.key));
            }
            if !matches!(f.kind.as_str(), "bool" | "int" | "float" | "string" | "secret" | "enum" | "list" | "table" | "text") {
                e.push(format!("unknown config kind {} for {}", f.kind, f.key));
            }
            if f.kind == "enum" && !f.choices.is_empty() {
                if let Some(default) = f.default.as_str() {
                    if !f.choices.iter().any(|c| c == default) {
                        e.push(format!("default for {} not in choices", f.key));
                    }
                }
            }
        }
        let mut cmds = BTreeMap::new();
        for c in &self.commands {
            let name = c.name.trim();
            if name.is_empty() {
                e.push("command name is required".into());
                continue;
            }
            for alias in std::iter::once(name).chain(c.aliases.iter().map(String::as_str)) {
                let key = alias.to_lowercase();
                if cmds.insert(key.clone(), ()).is_some() {
                    e.push(format!("duplicate command or alias: {key}"));
                }
            }
            if !matches!(c.scope.as_str(), "" | "any" | "group" | "direct") {
                e.push(format!("invalid command scope {} for {}", c.scope, c.name));
            }
        }
        for s in &self.subscriptions {
            if !matches!(s.hook.as_str(), "receive" | "pipeline" | "sent" | "connected" | "init") {
                e.push(format!("unknown subscription hook: {}", s.hook));
            }
            if s.topics.is_empty() {
                e.push("subscription topics required".into());
            }
        }
        if check_files {
        let mut paths = BTreeMap::new();
        if self.files.is_empty() {
            e.push("package has no files".into());
        }
        for f in &self.files {
            if !safe_relative_path(&f.path) {
                e.push(format!("unsafe file path: {}", f.path));
            }
            if paths.insert(f.path.clone(), ()).is_some() {
                e.push(format!("duplicate file path: {}", f.path));
            }
            if f.sha256.len() != 64 || !f.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
                e.push(format!("invalid sha256 for {}", f.path));
            }
        }
        if !safe_relative_path(&self.entry)
            || !self.files.iter().any(|f| f.path == self.entry && (f.mode & 0o111) != 0)
        {
            e.push(format!("entry {} must be an executable file in manifest", self.entry));
        }
        }
        let mut res = BTreeMap::new();
        for r in &self.resources {
            if r.id.trim().is_empty() || res.insert(r.id.clone(), ()).is_some() {
                e.push(format!("empty or duplicate resource id: {}", r.id));
            }
            if !safe_relative_path(&r.path) {
                e.push(format!("unsafe resource path: {}", r.path));
            }
        }
        if e.is_empty() { Ok(()) } else { Err(e) }
    }
}
