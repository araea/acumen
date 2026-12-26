//! 语音与视觉辅助：群消息语音转写（DeepSeek 官方 ASR 或配置的官方根地址）、
//! 回复朗读（TTS，keyword/always 模式）、图片转模型可收的 PNG data URL。
use crate::attachments;
use crate::state::{self, DeepSeekCfg, OaiCfg, StoredConfig};
use acumen_sdk::PluginContext;
use base64::Engine as _;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;

const SPEAK_KEYWORDS: &[&str] = &[
    "念出来",
    "读出来",
    "念一下",
    "读一下",
    "朗读",
    "念给我",
    "说出来",
    "发语音",
    "用语音",
    "语音回",
];

pub fn wants_tts(deep: &DeepSeekCfg, trigger: &str) -> bool {
    let mode = deep.tts.trim().to_ascii_lowercase();
    match mode.as_str() {
        "off" | "none" | "关" | "关闭" | "" => false,
        "always" | "all" | "on" | "总是" | "全部" => true,
        _ => SPEAK_KEYWORDS.iter().any(|word| trigger.contains(word)),
    }
}

fn deepseek_endpoint(
    cfg: &OaiCfg,
    stored: &StoredConfig,
    ctx: &PluginContext,
) -> Option<(String, String)> {
    let deep = &cfg.deepseek;
    if !deep.enabled {
        return None;
    }
    let ep = state::resolve_endpoint(ctx, cfg, stored, "deepseek/deepseek-flash").ok()?;
    let custom = deep.official_base.trim_end_matches('/');
    let root = if !custom.is_empty() && custom != "https://api.deepseek.com" {
        custom.to_string()
    } else {
        if !ep.base.contains("api.deepseek.com") {
            return None;
        }
        "https://api.deepseek.com".to_string()
    };
    Some((root, ep.key))
}

fn ffmpeg_program() -> String {
    if let Ok(bin) =
        std::env::var("ACUMEN_FFMPEG_BIN").or_else(|_| std::env::var("ACUMEN2_FFMPEG_BIN"))
    {
        if !bin.trim().is_empty() {
            return bin;
        }
    }
    if let Ok(prefix) = std::env::var("PREFIX") {
        let candidate = format!("{prefix}/bin/ffmpeg");
        if std::path::Path::new(&candidate).exists() {
            return candidate;
        }
    }
    "ffmpeg".to_string()
}

async fn to_wav16k(ctx: &PluginContext, input: &std::path::Path) -> Result<PathBuf, String> {
    let out_dir = ctx.data_dir().join("out");
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("建输出目录失败：{e}"))?;
    let out = out_dir.join(format!(
        "asr-{}-{}.wav",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let mut cmd = tokio::process::Command::new(ffmpeg_program());
    cmd.arg("-y")
        .arg("-nostdin")
        .arg("-v")
        .arg("error")
        .arg("-i")
        .arg(input)
        .arg("-ar")
        .arg("16000")
        .arg("-ac")
        .arg("1")
        .arg("-c:a")
        .arg("pcm_s16le")
        .arg(&out);
    let status = tokio::time::timeout(Duration::from_secs(60), cmd.output())
        .await
        .map_err(|_| "ffmpeg 转换语音超时".to_string())?
        .map_err(|e| format!("起不了 ffmpeg：{e}"))?;
    if !status.status.success() {
        let _ = std::fs::remove_file(&out);
        let err = String::from_utf8_lossy(&status.stderr);
        return Err(format!(
            "音频转 WAV 失败：{}",
            err.lines()
                .last()
                .unwrap_or("")
                .chars()
                .take(160)
                .collect::<String>()
        ));
    }
    Ok(out)
}

fn is_wav(bytes: &[u8]) -> bool {
    bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE"
}

fn is_ogg(bytes: &[u8]) -> bool {
    bytes.len() > 4 && &bytes[..4] == b"OggS"
}

pub async fn transcribe_file(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    stored: &StoredConfig,
    rel_name: &str,
) -> Result<String, String> {
    if !cfg.deepseek.enabled || !cfg.deepseek.asr {
        return Err("语音转写未开启".into());
    }
    let (root, key) =
        deepseek_endpoint(cfg, stored, ctx).ok_or("未接 DeepSeek 官方接口或缺少密钥")?;
    let path = attachments::inbox_path(ctx, rel_name).ok_or("语音附件不在收件箱")?;
    let bytes = std::fs::read(&path).map_err(|e| format!("读取语音失败：{e}"))?;
    if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
        return Err("语音为空或超过 8 MiB".into());
    }
    let mut temp: Option<PathBuf> = None;
    let audio = if is_wav(&bytes) || is_ogg(&bytes) {
        bytes
    } else {
        let wav = to_wav16k(ctx, &path).await?;
        let data = std::fs::read(&wav).map_err(|e| format!("读取转码语音失败：{e}"))?;
        temp = Some(wav);
        data
    };
    let boundary = format!(
        "----acumen-asr-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
    );
    let mut body: Vec<u8> = Vec::with_capacity(audio.len() + 512);
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"voice.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    body.extend_from_slice(&audio);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let url = format!("{root}/v1/tools/asr");
    let headers = json!({
        "Authorization": format!("Bearer {key}"),
        "Content-Type": format!("multipart/form-data; boundary={boundary}"),
    });
    // 音频往往超过协议帧上限：先落盘再让宿主按文件读取并作为请求体发送。
    let req_rel = crate::fetch::temp_rel("asr-req", "bin");
    crate::fetch::write_temp(ctx, &req_rel, &body)?;
    let result = ctx
        .call_timeout(
            "http_request",
            json!({
                "method": "POST", "url": url, "headers": headers,
                "body_file": req_rel,
                "max_bytes": 512 * 1024, "timeout_ms": 90_000,
            }),
            95_000,
        )
        .await;
    let _ = std::fs::remove_file(ctx.data_dir().join(&req_rel));
    let _ = temp.map(|p| std::fs::remove_file(p));
    let resp = result.map_err(|e| format!("ASR 请求失败：{}", e.message))?;
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
    let text_body = resp.get("body").and_then(Value::as_str).unwrap_or("");
    if !(200..300).contains(&status) {
        return Err(format!(
            "ASR HTTP {status}：{}",
            text_body.chars().take(160).collect::<String>()
        ));
    }
    let value: Value =
        serde_json::from_str(text_body).map_err(|e| format!("ASR 响应不是 JSON：{e}"))?;
    let text = value
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if text.is_empty() {
        return Err("ASR 没识别出文字".into());
    }
    Ok(text)
}

fn clean_for_speech(text: &str) -> String {
    let mut out = String::new();
    let mut in_url = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let line = line.replace("**", "").replace("__", "").replace('`', "");
        let mut cleaned = String::new();
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '!' && chars.peek() == Some(&'[') {
                in_url = true;
                continue;
            }
            if in_url {
                if c == ')' {
                    in_url = false;
                }
                continue;
            }
            cleaned.push(c);
        }
        if !cleaned.trim().is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(cleaned.trim());
        }
    }
    out
}

pub async fn synthesize_wav(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    stored: &StoredConfig,
    text: &str,
) -> Result<Vec<u8>, String> {
    let (root, key) =
        deepseek_endpoint(cfg, stored, ctx).ok_or("未接 DeepSeek 官方接口或缺少密钥")?;
    let clean = clean_for_speech(text);
    if clean.is_empty() {
        return Err("没有可朗读的文本".into());
    }
    let voice = if cfg.deepseek.voice_id.trim().eq_ignore_ascii_case("tide") {
        "tide"
    } else {
        "stella"
    };
    let body =
        json!({ "text": clean, "voice_id": voice, "format": "wav", "filter_markdown": true });
    let url = format!("{root}/v1/tools/tts");
    let headers =
        json!({ "Content-Type": "application/json", "Authorization": format!("Bearer {key}") });
    let resp_rel = crate::fetch::temp_rel("tts-resp", "wav");
    let resp_path = ctx.data_dir().join(&resp_rel);
    let result = ctx
        .call_timeout(
            "http_request",
            json!({
                "method": "POST", "url": url, "headers": headers,
                "body": body.to_string(), "response_file": resp_rel,
                "max_bytes": 16 * 1024 * 1024, "timeout_ms": 90_000,
            }),
            95_000,
        )
        .await;
    let resp = match result {
        Ok(value) => value,
        Err(error) => {
            let _ = std::fs::remove_file(&resp_path);
            return Err(format!("TTS 请求失败：{}", error.message));
        }
    };
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
    let detail = resp
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !(200..300).contains(&status) {
        let _ = std::fs::remove_file(&resp_path);
        return Err(format!(
            "TTS HTTP {status}：{}",
            detail.chars().take(160).collect::<String>()
        ));
    }
    let bytes = std::fs::read(&resp_path).map_err(|e| format!("读取 TTS 音频失败：{e}"));
    let _ = std::fs::remove_file(&resp_path);
    let bytes = bytes?;
    if bytes.len() < 100 || !is_wav(&bytes) {
        return Err("TTS 返回的音频不完整".into());
    }
    Ok(bytes)
}

pub async fn wav_to_mp3(
    ctx: &PluginContext,
    wav: &[u8],
    job_id: &str,
) -> Result<(String, Vec<u8>), String> {
    let out_dir = ctx.data_dir().join("out");
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("建输出目录失败：{e}"))?;
    let safe_id: String = job_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(48)
        .collect();
    let input = out_dir.join(format!("tts-{safe_id}.wav"));
    let output = out_dir.join(format!("tts-{safe_id}.mp3"));
    std::fs::write(&input, wav).map_err(|e| format!("写 TTS 音频失败：{e}"))?;
    let mut cmd = tokio::process::Command::new(ffmpeg_program());
    cmd.arg("-y")
        .arg("-nostdin")
        .arg("-v")
        .arg("error")
        .arg("-i")
        .arg(&input)
        .arg("-c:a")
        .arg("libmp3lame")
        .arg("-b:a")
        .arg("96k")
        .arg(&output);
    let result = tokio::time::timeout(Duration::from_secs(60), cmd.output()).await;
    let _ = std::fs::remove_file(&input);
    match result {
        Ok(Ok(out)) if out.status.success() => {
            let bytes = std::fs::read(&output).map_err(|e| format!("读取 MP3 失败：{e}"))?;
            let _ = std::fs::remove_file(&output);
            if bytes.len() < 100 {
                return Err("MP3 为空".into());
            }
            Ok((format!("out/tts-{safe_id}.mp3"), bytes))
        }
        Ok(Ok(out)) => {
            let _ = std::fs::remove_file(&output);
            Err(format!(
                "WAV 转 MP3 失败：{}",
                String::from_utf8_lossy(&out.stderr)
                    .lines()
                    .last()
                    .unwrap_or("")
                    .chars()
                    .take(120)
                    .collect::<String>()
            ))
        }
        Ok(Err(error)) => {
            let _ = std::fs::remove_file(&output);
            Err(format!("起不了 ffmpeg：{error}"))
        }
        Err(_) => {
            let _ = std::fs::remove_file(&output);
            Err("ffmpeg 转换超时".into())
        }
    }
}

pub fn normalize_image_to_data_url(ctx: &PluginContext, rel_name: &str) -> Result<String, String> {
    let path = attachments::inbox_path(ctx, rel_name)
        .ok_or_else(|| format!("收件箱找不到 {rel_name} 或路径不安全"))?;
    let meta = std::fs::metadata(&path).map_err(|e| format!("读图片元数据失败：{e}"))?;
    if meta.len() == 0 || meta.len() > 8 * 1024 * 1024 {
        return Err(format!("图片大小不合适（{} 字节）", meta.len()));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("读图片失败：{e}"))?;
    let mut image = image::load_from_memory(&bytes).map_err(|e| format!("图片解码失败：{e}"))?;
    if image.width() > 1024 || image.height() > 1024 {
        image = image.thumbnail(1024, 1024);
    }
    let mut png = std::io::Cursor::new(Vec::new());
    use image::ImageEncoder as _;
    let rgb = image.to_rgb8();
    let encoder = image::codecs::png::PngEncoder::new(&mut png);
    encoder
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| format!("图片转 PNG 失败：{e}"))?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png.into_inner())
    ))
}
