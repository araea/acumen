use crate::instance::Instance;
use crate::pkg::InstalledState;
use crate::util::{cmd_exists, tool_version};
use serde_json::{Value, json};
use std::path::Path;

pub fn android_api() -> Option<u32> {
    static CACHE: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        if let Ok(raw) = crate::util::env_var("ACUMEN_API") {
            if let Ok(v) = raw.trim().parse() {
                return Some(v);
            }
        }
        if !cfg!(target_os = "android") {
            return None;
        }
        let out = std::process::Command::new("getprop")
            .arg("ro.build.version.sdk")
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    })
}

pub fn page_size() -> u32 {
    static CACHE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        if let Ok(raw) = crate::util::env_var("ACUMEN_PAGE_SIZE") {
            if let Ok(v) = raw.trim().parse::<u32>() {
                if v >= 4096 {
                    return v;
                }
            }
        }
        #[cfg(unix)]
        {
            unsafe { libc::sysconf(libc::_SC_PAGESIZE) as u32 }.max(4096)
        }
        #[cfg(not(unix))]
        {
            4096
        }
    })
}

pub fn tools_report() -> Value {
    let tools: &[(&str, &[&str])] = &[
        ("chromium-browser", &["--version"]),
        ("ffmpeg", &["-version"]),
        ("ffprobe", &["-version"]),
        ("pdftotext", &["-v"]),
        ("node", &["--version"]),
        ("python3", &["--version"]),
        ("yt-dlp", &["--version"]),
        ("sqlite3", &["--version"]),
    ];
    let mut out = serde_json::Map::new();
    for (name, args) in tools {
        let present = cmd_exists(name);
        let version = if present {
            tool_version(name, args)
        } else {
            None
        };
        out.insert(
            name.to_string(),
            json!({"present": present, "version": version}),
        );
    }
    Value::Object(out)
}

fn u16le(b: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(off..off + 2)?.try_into().ok()?))
}
fn u32le(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(off..off + 4)?.try_into().ok()?))
}
fn u64le(b: &[u8], off: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(off..off + 8)?.try_into().ok()?))
}

pub fn elf_report(path: &Path) -> Result<Value, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    if bytes.len() < 64 || &bytes[..4] != b"\x7fELF" {
        return Err("not an ELF file".into());
    }
    if bytes[4] != 2 || bytes[5] != 1 {
        return Err("only little-endian ELF64 supported".into());
    }
    let e_machine = u16le(&bytes, 18).unwrap_or(0);
    if e_machine != 183 {
        return Err(format!("ELF machine {e_machine} is not aarch64 (183)"));
    }
    let phoff = u64le(&bytes, 32).unwrap_or(0) as usize;
    let phentsize = u16le(&bytes, 54).unwrap_or(0) as usize;
    let phnum = u16le(&bytes, 56).unwrap_or(0) as usize;
    let mut interp = String::new();
    let mut aligns = Vec::new();
    let mut relro = false;
    let mut dynamic: Option<(usize, usize)> = None;
    for i in 0..phnum {
        let base = phoff + i * phentsize;
        let p_type = u32le(&bytes, base).unwrap_or(0);
        let p_offset = u64le(&bytes, base + 8).unwrap_or(0) as usize;
        let p_filesz = u64le(&bytes, base + 32).unwrap_or(0) as usize;
        let p_align = u64le(&bytes, base + 48).unwrap_or(0);
        if p_type == 3 && p_filesz > 0 {
            interp =
                String::from_utf8_lossy(&bytes[p_offset..(p_offset + p_filesz).min(bytes.len())])
                    .trim_end_matches('\0')
                    .to_string();
        }
        if p_type == 1 {
            aligns.push(p_align);
        }
        if p_type == 2 {
            dynamic = Some((p_offset, p_filesz));
        }
        if p_type == 0x6474e552 {
            relro = true;
        }
    }
    let mut needed = Vec::new();
    let mut strtab: Option<usize> = None;
    if let Some((off, size)) = dynamic {
        let mut needed_offsets = Vec::new();
        let mut pos = off;
        let end = off + size;
        while pos + 16 <= end && pos + 16 <= bytes.len() {
            let Ok(raw_tag) = bytes[pos..pos + 8].try_into() else {
                break;
            };
            let tag = i64::from_le_bytes(raw_tag);
            let val = u64le(&bytes, pos + 8).unwrap_or(0);
            if tag == 0 {
                break;
            }
            if tag == 1 {
                needed_offsets.push(val as usize);
            }
            if tag == 5 {
                strtab = Some(val as usize);
            }
            pos += 16;
        }
        if let Some(base) = strtab {
            for rel in needed_offsets {
                let start = base + rel;
                if start < bytes.len() {
                    let rest = &bytes[start..];
                    let end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
                    needed.push(String::from_utf8_lossy(&rest[..end]).to_string());
                }
            }
        }
    }
    Ok(json!({
        "machine": "aarch64",
        "interpreter": interp,
        "needed": needed,
        "load_aligns": aligns,
        "relro": relro,
        "size": bytes.len(),
    }))
}

pub fn report(instance: &Instance) -> Value {
    let state = InstalledState::load(instance).unwrap_or_default();
    let mut packages = Vec::new();
    for pkg in state.packages.values() {
        let dir = instance.packages_dir().join(&pkg.id).join(&pkg.version);
        let binary = dir.join(&pkg.manifest.entry);
        let elf = match elf_report(&binary) {
            Ok(v) => v,
            Err(e) => json!({"error": e}),
        };
        let mut missing_tools = Vec::new();
        for req in &pkg.manifest.requires {
            if !req.optional
                && !state.packages.contains_key(&req.id)
                && state.package_for_feature(&req.id).is_none()
            {
                missing_tools.push(req.id.clone());
            }
        }
        packages.push(json!({
            "id": pkg.id,
            "version": pkg.version,
            "features": pkg.features,
            "entry_exists": binary.exists(),
            "elf": elf,
            "missing_required": missing_tools,
            "schema": pkg.manifest.state_schema,
        }));
    }
    json!({
        "ok": packages.iter().all(|p| p["elf"]["error"].is_null() && p["missing_required"].as_array().is_some_and(|a| a.is_empty())),
        "platform": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "page_size": page_size(),
            "android_api": android_api(),
            "abi": "termux",
        },
        "tools": tools_report(),
        "packages": packages,
        "generation": state.generation,
    })
}
