//! acumen 本机运维子命令：start / stop / restart / console / logs / service。
//! 优先使用 runit（SVDIR 环境变量或 PREFIX/var/service）；没有对应 runit 服务时退回本机后台进程 + pidfile。
//! 绝不主动打印带 ?t= 的控制台口令链接（除非用户显式运行 acumen console --print）。

use crate::instance::Instance;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

fn prefix() -> PathBuf {
    std::env::var("PREFIX")
        .unwrap_or_else(|_| "/data/data/com.termux/files/usr".into())
        .into()
}

fn svs_root() -> PathBuf {
    if let Ok(d) = std::env::var("SVDIR") {
        if !d.trim().is_empty() {
            return PathBuf::from(d);
        }
    }
    prefix().join("var/service")
}

fn sv_bin() -> String {
    let p = prefix().join("bin/sv");
    if p.exists() {
        p.to_string_lossy().to_string()
    } else {
        "sv".into()
    }
}

fn redact(s: &str) -> String {
    s.lines()
        .filter(|l| !l.contains("console ready"))
        .map(|line| {
            if let Some(pos) = line.find("?t=") {
                let tail = &line[pos + 3..];
                let end = tail
                    .find(|c: char| c == '&' || c == ' ' || c == '\n' || c == '"' || c == '\'')
                    .unwrap_or(tail.len());
                format!("{}?t=***{}", &line[..pos], &tail[end..])
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

async fn run_proc(program: &str, args: &[String]) -> Result<String, String> {
    let mut c = tokio::process::Command::new(program);
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = tokio::time::timeout(Duration::from_secs(45), c.output())
        .await
        .map_err(|_| format!("命令超时：{program}"))?
        .map_err(|e| format!("无法执行 {program}: {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if !out.status.success() {
        return Err(redact(&text.trim().to_string()));
    }
    Ok(redact(text.trim()))
}

fn service_name(rest: &[String]) -> String {
    if let Some(s) = crate::flag_value(rest, "--service") {
        return s;
    }
    if let Ok(s) = crate::util::env_var("ACUMEN_SERVICE") {
        if !s.trim().is_empty() {
            return s;
        }
    }
    let root = svs_root();
    if root.join("acumen").exists() {
        "acumen".into()
    } else if root.join("acumen3").exists() {
        "acumen3".into()
    } else {
        "acumen".into()
    }
}

fn service_dir(rest: &[String]) -> PathBuf {
    svs_root().join(service_name(rest))
}

fn instance_from_args(rest: &[String]) -> Result<Instance, String> {
    Instance::resolve(crate::root_arg(rest).as_deref())
}

fn read_console_url(root: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(root.join("state/console-url.txt")).ok()?;
    let u = raw.trim().lines().next().unwrap_or("").trim().to_string();
    if u.starts_with("http://") || u.starts_with("https://") {
        Some(u)
    } else {
        None
    }
}

async fn probe_ready(root: &Path) -> bool {
    let Some(url) = read_console_url(root) else {
        return false;
    };
    let Ok(parsed) = url::Url::parse(&url) else {
        return false;
    };
    let token = parsed
        .query_pairs()
        .find(|(k, _)| k == "t")
        .map(|(_, v)| v.to_string())
        .unwrap_or_default();
    if token.is_empty() {
        return false;
    }
    let host = parsed.host_str().unwrap_or("127.0.0.1");
    let port = parsed.port_or_known_default().unwrap_or(80);
    let api = format!("{}://{}:{}/api/state", parsed.scheme(), host, port);
    let Ok(client) = crate::http::builder()
        .timeout(Duration::from_secs(3))
        .build()
    else {
        return false;
    };
    client
        .get(&api)
        .bearer_auth(&token)
        .send()
        .await
        .map(|r| r.status().is_success())
        .unwrap_or(false)
}

async fn wait_ready(root: &Path, secs: u64) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_secs(secs);
    while std::time::Instant::now() < deadline {
        if probe_ready(root).await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    false
}

fn ensure_runsvdir() {
    let _ = std::process::Command::new("service-daemon")
        .arg("start")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn pidfile(root: &Path) -> PathBuf {
    root.join("run/acumen.pid")
}

async fn bare_stop(root: &Path) {
    let pf = pidfile(root);
    let pid: i32 = std::fs::read_to_string(&pf)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    if pid > 1 {
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
        for _ in 0..40 {
            if unsafe { libc::kill(pid, 0) } != 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }
    let _ = std::fs::remove_file(&pf);
}

async fn bare_start(inst: &Instance, rest: &[String]) -> Result<u32, String> {
    inst.init()?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let log_path = inst.logs_dir().join("serve.log");
    let out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| e.to_string())?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("serve")
        .arg("--root")
        .arg(&inst.root)
        .env("ACUMEN_HOME", &inst.root)
        .stdin(Stdio::null())
        .stdout(Stdio::from(out))
        .stderr(Stdio::from(err));
    let child = cmd.spawn().map_err(|e| format!("启动失败：{e}"))?;
    let pid = child.id().unwrap_or(0);
    std::fs::write(pidfile(&inst.root), format!("{pid}\n")).map_err(|e| e.to_string())?;
    let secs = crate::flag_value(rest, "--timeout")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(30);
    if wait_ready(&inst.root, secs).await {
        println!("知微已启动（PID {pid}），控制台与后台任务已就绪。");
        println!(
            "打开控制台：acumen console    查看详情：acumen status --root {}",
            inst.root.display()
        );
        Ok(0)
    } else {
        Err(format!(
            "后台进程已拉起（PID {pid}）但 {} 秒内未就绪，请查看日志 {}",
            secs,
            log_path.display()
        ))
    }
}

async fn cmd_start(rest: &[String]) -> Result<u32, String> {
    let inst = instance_from_args(rest)?;
    let sdir = service_dir(rest);
    if sdir.join("run").exists() {
        let _ = std::fs::remove_file(sdir.join("down"));
        ensure_runsvdir();
        let path = sdir.to_string_lossy().to_string();
        run_proc(&sv_bin(), &["-w".into(), "15".into(), "up".into(), path]).await?;
        let secs = crate::flag_value(rest, "--timeout")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(45);
        if wait_ready(&inst.root, secs).await {
            println!(
                "知微已启动（runit 服务 {}），控制台已就绪。",
                service_name(rest)
            );
            println!("打开控制台：acumen console");
            Ok(0)
        } else {
            Err(format!(
                "runit 已下发启动指令，但 {} 秒内未检测到控制台就绪；请运行 acumen logs 查看原因",
                secs
            ))
        }
    } else {
        bare_start(&inst, rest).await
    }
}

async fn cmd_stop(rest: &[String]) -> Result<u32, String> {
    let inst = instance_from_args(rest)?;
    let sdir = service_dir(rest);
    if sdir.join("run").exists() {
        let path = sdir.to_string_lossy().to_string();
        let _ = run_proc(&sv_bin(), &["down".into(), path]).await;
        let _ = std::fs::write(sdir.join("down"), b"");
        println!(
            "知微已停止（runit 服务 {} 已保持停机状态）。",
            service_name(rest)
        );
        Ok(0)
    } else {
        bare_stop(&inst.root).await;
        println!("知微已停止。");
        Ok(0)
    }
}

async fn cmd_restart(rest: &[String]) -> Result<u32, String> {
    let inst = instance_from_args(rest)?;
    let sdir = service_dir(rest);
    if sdir.join("run").exists() {
        let _ = std::fs::remove_file(sdir.join("down"));
        let path = sdir.to_string_lossy().to_string();
        run_proc(
            &sv_bin(),
            &["-w".into(), "20".into(), "restart".into(), path],
        )
        .await?;
        let secs = crate::flag_value(rest, "--timeout")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(45);
        if wait_ready(&inst.root, secs).await {
            println!("知微已重启完成，控制台正常在线。");
            Ok(0)
        } else {
            Err(format!(
                "重启指令已执行但 {} 秒内未就绪，请运行 acumen logs 查看日志",
                secs
            ))
        }
    } else {
        bare_stop(&inst.root).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        bare_start(&inst, rest).await
    }
}

async fn cmd_console(rest: &[String]) -> Result<u32, String> {
    let inst = instance_from_args(rest)?;
    let url = read_console_url(&inst.root).ok_or_else(|| {
        format!(
            "还没找到控制台地址（{}）。请确认知微正在运行（acumen start）。",
            inst.state_dir().join("console-url.txt").display()
        )
    })?;
    if crate::flag(rest, "--print") {
        println!("{url}");
        return Ok(0);
    }
    let opener =
        crate::util::env_var("ACUMEN_CONSOLE_OPENER").unwrap_or_else(|_| "termux-open-url".into());
    let ok_open = tokio::process::Command::new(&opener)
        .arg(&url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false);
    if ok_open {
        println!("已在浏览器打开控制台。");
    } else {
        println!(
            "当前环境无法直接拉起浏览器；控制台地址保存在：{}",
            inst.state_dir().join("console-url.txt").display()
        );
        println!("需要打印完整本机地址可运行：acumen console --print");
    }
    Ok(0)
}

async fn cmd_logs(rest: &[String]) -> Result<u32, String> {
    let inst = instance_from_args(rest)?;
    let n: usize = crate::flag_value(rest, "--lines")
        .or_else(|| crate::flag_value(rest, "-n"))
        .and_then(|s| s.parse().ok())
        .unwrap_or(60)
        .clamp(1, 2000);
    let dir = inst.logs_dir();
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_file() {
                let mt = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                files.push((mt, p));
            }
        }
    }
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.truncate(4);
    if files.is_empty() {
        println!("暂无日志文件（{}）", dir.display());
        return Ok(0);
    }
    for (_, p) in files {
        let text = std::fs::read_to_string(&p).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let start = lines.len().saturating_sub(n);
        println!("==> {} (最后 {} 行) <==", p.display(), lines.len() - start);
        println!("{}", redact(&lines[start..].join("\n")));
    }
    Ok(0)
}

async fn cmd_service(rest: &[String]) -> Result<u32, String> {
    let sub = crate::positional(rest)
        .map(String::as_str)
        .unwrap_or("install");
    let inst = instance_from_args(rest)?;
    let sdir = service_dir(rest);
    match sub {
        "install" => {
            inst.init()?;
            std::fs::create_dir_all(&sdir)
                .map_err(|e| format!("创建服务目录失败 {}: {e}", sdir.display()))?;
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let root_s = inst.root.to_string_lossy().to_string();
            let sv_full = sv_bin();
            let sv_dir_s = sdir.to_string_lossy().to_string();
            let run_script = format!(
                "#!/data/data/com.termux/files/usr/bin/sh\nexport PATH=\"{}:$PATH\"\nexport ACUMEN_HOME=\"{root_s}\"\nexport ACUMEN2_HOME=\"{root_s}\"\nexport ACUMEN_SERVICE=\"{}\"\nexport SVDIR=\"{}\"\nexport ACUMEN_POWER_RESTART_CMD=\"{sv_full} -w 20 restart {sv_dir_s}\"\nexport ACUMEN_POWER_STOP_CMD=\"{sv_full} down {sv_dir_s}\"\ncommand -v termux-wake-lock >/dev/null 2>&1 && termux-wake-lock || true\nexec \"{exe}\" serve --root \"{root_s}\" >> \"{log}\" 2>&1\n",
                prefix().join("bin").display(),
                service_name(rest),
                svs_root().display(),
                log = inst.logs_dir().join("runit.log").display(),
                exe = exe.display(),
            );
            let run_path = sdir.join("run");
            std::fs::write(&run_path, run_script).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&run_path, std::fs::Permissions::from_mode(0o755))
                    .map_err(|e| e.to_string())?;
            }
            println!("已生成 runit 服务：{}", sdir.display());
            if crate::flag(rest, "--no-start") {
                return Ok(0);
            }
            let _ = std::fs::remove_file(sdir.join("down"));
            ensure_runsvdir();
            let p = sdir.to_string_lossy().to_string();
            run_proc(&sv_bin(), &["up".into(), p]).await?;
            println!("服务 {} 已启动。", service_name(rest));
            Ok(0)
        }
        "status" => {
            if sdir.join("run").exists() {
                let p = sdir.to_string_lossy().to_string();
                match run_proc(&sv_bin(), &["status".into(), p]).await {
                    Ok(out) => println!("{out}"),
                    Err(e) => println!("{e}"),
                }
            } else {
                println!("runit 服务目录不存在：{}", sdir.display());
            }
            println!(
                "控制台就绪：{}",
                if probe_ready(&inst.root).await {
                    "是"
                } else {
                    "否"
                }
            );
            Ok(0)
        }
        "uninstall" => {
            if sdir.join("run").exists() {
                let p = sdir.to_string_lossy().to_string();
                let _ = run_proc(&sv_bin(), &["down".into(), p]).await;
                let _ = std::fs::write(sdir.join("down"), b"");
                if sdir.parent() == Some(svs_root().as_path()) {
                    std::fs::remove_dir_all(&sdir).map_err(|e| e.to_string())?;
                }
                println!("已移除 runit 服务：{}", sdir.display());
            } else {
                println!("服务不存在，无需移除：{}", sdir.display());
            }
            Ok(0)
        }
        other => Err(format!(
            "未知 service 子命令 {other}（可用 install / status / uninstall）"
        )),
    }
}

pub async fn run(cmd: &str, rest: &[String]) -> Result<u32, String> {
    match cmd {
        "start" => cmd_start(rest).await,
        "stop" => cmd_stop(rest).await,
        "restart" => cmd_restart(rest).await,
        "console" => cmd_console(rest).await,
        "logs" => cmd_logs(rest).await,
        "service" => cmd_service(rest).await,
        other => Err(format!("未知运维命令 {other}")),
    }
}
