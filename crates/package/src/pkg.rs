//! 插件包格式、安装状态结构与签名/平台校验核心。安装落盘编排留在宿主。

use crate::crypto::{self, TrustEnvelope};
use acumen_proto::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InstalledPackage {
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub version_epoch: u32,
    pub manifest: Manifest,
    pub package_sha256: String,
    pub file_size: u64,
    pub installed_at: u64,
    pub previous_versions: Vec<String>,
    pub source: String,
    pub features: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InstalledState {
    pub generation: u64,
    pub packages: BTreeMap<String, InstalledPackage>,
}

impl InstalledState {
    pub fn load_at(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text =
            std::fs::read_to_string(path).map_err(|e| format!("read installed state: {e}"))?;
        serde_json::from_str(&text).map_err(|e| format!("parse installed state: {e}"))
    }

    pub fn save_at(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        crate::pkg::atomic_write_0600(path, &text)
            .map_err(|e| format!("write installed state: {e}"))
    }

    pub fn version_dir_at(packages_dir: &Path, id: &str, version: &str) -> PathBuf {
        packages_dir.join(id).join(version)
    }

    pub fn package_for_feature(&self, feature: &str) -> Option<&InstalledPackage> {
        self.packages.values().find(|pkg| {
            let ids = pkg.manifest.feature_ids();
            ids.iter().any(|id| id == feature)
        })
    }
}

pub fn atomic_write_0600(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "tmp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// 平台约束检查的运行环境（由宿主注入，避免包层依赖 Android 探测实现）。
#[derive(Debug, Clone, Default)]
pub struct PlatformEnv {
    pub arch: String,
    pub os: String,
    pub page_size: u32,
    pub android_api: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct PackFile {
    pub path: String,
    pub bytes: Vec<u8>,
    pub mode: u32,
}

pub fn pack(
    source: &Manifest,
    files: Vec<PackFile>,
    publisher_key_id: &str,
    signer_seed_hex: &str,
) -> Result<Vec<u8>, String> {
    let mut manifest = source.clone();
    manifest.manifest_version = 1;
    if manifest.protocol.min == 0 || manifest.protocol.max == 0 {
        manifest.protocol = ProtocolRange::default();
    }
    if manifest.config_version == 0 {
        manifest.config_version = 1;
    }
    if manifest.state_schema == 0 {
        manifest.state_schema = 1;
    }
    let mut decls = Vec::new();
    let mut payload = Vec::new();
    let mut total: u64 = 0;
    for file in &files {
        if !safe_relative_path(&file.path) {
            return Err(format!("unsafe path in package: {}", file.path));
        }
        total += file.bytes.len() as u64;
        if total > MAX_PACKAGE_UNPACKED {
            return Err("package unpacked size exceeds limit".into());
        }
        decls.push(FileDecl {
            path: file.path.clone(),
            sha256: crypto::sha256_hex(&file.bytes),
            size: file.bytes.len() as u64,
            mode: file.mode,
        });
        payload.extend_from_slice(&file.bytes);
    }
    manifest.files = decls;
    manifest.validate().map_err(|e| e.join("; "))?;
    let signing = package_signing_payload(&manifest);
    let signature_hex = crypto::sign_bytes(signer_seed_hex, &signing)?;
    let header = PackageHeader {
        format: PACKAGE_FORMAT,
        manifest,
        signature: PackageSignature {
            algorithm: "ed25519".into(),
            key_id: publisher_key_id.to_string(),
            signature: signature_hex,
        },
    };
    let mut out = encode_header(&header)?;
    out.extend_from_slice(&payload);
    Ok(out)
}

pub struct VerifiedPackage<'a> {
    pub manifest: Manifest,
    pub signature: PackageSignature,
    pub files: Vec<(FileDecl, &'a [u8])>,
}

pub fn verify_package<'a>(
    bytes: &'a [u8],
    trust: &TrustEnvelope,
    env: &PlatformEnv,
) -> Result<VerifiedPackage<'a>, String> {
    verify_package_with(bytes, trust, true, env)
}

/// 仓库发布时校验签名与文件摘要，但不要求目标平台与当前宿主一致（多平台包在同一仓库发布）。
pub fn verify_package_any_platform<'a>(
    bytes: &'a [u8],
    trust: &TrustEnvelope,
    env: &PlatformEnv,
) -> Result<VerifiedPackage<'a>, String> {
    verify_package_with(bytes, trust, false, env)
}

fn verify_package_with<'a>(
    bytes: &'a [u8],
    trust: &TrustEnvelope,
    check_platform_now: bool,
    env: &PlatformEnv,
) -> Result<VerifiedPackage<'a>, String> {
    trust.verify()?;
    let (header, offset) = parse_header(bytes)?;
    if header.format != PACKAGE_FORMAT {
        return Err(format!("unsupported package format {}", header.format));
    }
    header.manifest.validate().map_err(|e| e.join("; "))?;
    if header.signature.algorithm != "ed25519" {
        return Err("unsupported signature algorithm".into());
    }
    let publisher = trust
        .publishers
        .values()
        .find(|p| {
            crypto::key_id(&p.public) == header.signature.key_id
                || p.public.eq_ignore_ascii_case(&header.signature.key_id)
        })
        .ok_or_else(|| "package signing key is not trusted".to_string())?;
    let payload = package_signing_payload(&header.manifest);
    crypto::verify_bytes(&publisher.public, &payload, &header.signature.signature)
        .map_err(|e| format!("package signature invalid: {e}"))?;
    if check_platform_now {
        check_platform(&header.manifest, env)?;
    }
    let mut cursor = offset;
    let mut files = Vec::new();
    for decl in &header.manifest.files {
        let end = cursor
            .checked_add(decl.size as usize)
            .ok_or("size overflow")?;
        if end > bytes.len() {
            return Err(format!("package truncated at {}", decl.path));
        }
        let data = &bytes[cursor..end];
        cursor = end;
        if crypto::sha256_hex(data) != decl.sha256 {
            return Err(format!("file digest mismatch: {}", decl.path));
        }
        files.push((decl.clone(), data));
    }
    if cursor != bytes.len() {
        return Err("package has trailing bytes".into());
    }
    Ok(VerifiedPackage {
        manifest: header.manifest,
        signature: header.signature,
        files,
    })
}

pub fn check_platform(manifest: &Manifest, env: &PlatformEnv) -> Result<(), String> {
    check_platform_req(&manifest.platform, env)
}

pub fn check_platform_req(
    req: &acumen_proto::PlatformReq,
    env: &PlatformEnv,
) -> Result<(), String> {
    let arch = if env.arch.is_empty() {
        std::env::consts::ARCH.to_string()
    } else {
        env.arch.clone()
    };
    if !req.arch.is_empty() && req.arch != arch {
        return Err(format!("arch mismatch: package {} host {}", req.arch, arch));
    }
    let os = if env.os.is_empty() {
        if cfg!(target_os = "android") {
            "android".to_string()
        } else {
            std::env::consts::OS.to_string()
        }
    } else {
        env.os.clone()
    };
    if !req.os.is_empty() && req.os != os {
        return Err(format!("os mismatch: package {} host {}", req.os, os));
    }
    if !req.page_sizes.is_empty() && env.page_size > 0 && !req.page_sizes.contains(&env.page_size) {
        return Err(format!(
            "page size {} unsupported by package",
            env.page_size
        ));
    }
    if req.min_api > 0 {
        if let Some(api) = env.android_api {
            if api < req.min_api {
                return Err(format!("Android API {api} below required {}", req.min_api));
            }
        }
    }
    Ok(())
}
