use crate::site::{Origin, OriginLine, Relay, Status};
use crate::util::*;

fn origin_text(origin: &Origin) -> String {
    if origin.origins.is_empty() {
        return "未配置采集入口".into();
    }
    origin
        .origins
        .iter()
        .map(|line| {
            let OriginLine {
                name,
                down,
                retry_in,
                errors,
                last_ok,
                ..
            } = line;
            if *down {
                format!("{name} 待机（重试 {retry_in} 秒，错误 {errors} 次）")
            } else if *last_ok > 0 {
                format!("{name} 正常（上次 {}）", clock(*last_ok))
            } else {
                format!("{name} 正常")
            }
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

pub fn status_text(s: &Status) -> String {
    let mut lines = vec![if s.alive {
        "排序台｜采集在线".to_string()
    } else {
        "排序台｜采集待机".to_string()
    }];
    if let Some(through) = s.through.filter(|t| *t > 0) {
        let lag = s.lag.unwrap_or(0).max(0);
        lines.push(format!(
            "数据确认 {}（滞后 {}）",
            clock(through),
            age_text(lag)
        ));
    } else {
        lines.push("数据确认：尚未成功采集".into());
    }
    lines.push(format!("来源 {}", source_text(&s.source)));
    if let Some(relay) = &s.relay {
        let Relay {
            active,
            at,
            age,
            source,
            device,
            ..
        } = relay;
        if *active {
            let who = if device.is_empty() {
                source.clone()
            } else {
                device.clone()
            };
            lines.push(format!(
                "现场接力 在线 · {} · 心跳 {}",
                if who.is_empty() { "未知设备" } else { &who },
                age_text(age.unwrap_or(0).max(0))
            ));
        } else if at.unwrap_or(0) > 0 {
            lines.push(format!(
                "现场接力 离线 · 最后心跳 {}（窗口 {} 秒）",
                clock(at.unwrap_or(0)),
                relay.window.max(0)
            ));
        } else {
            lines.push("现场接力 未启用".into());
        }
    }
    if let Some(origin) = &s.origin {
        lines.push(format!("入口 {}", origin_text(origin)));
    }
    if let Some(mirror) = &s.mirror {
        lines.push(format!(
            "发件箱 待发 {} · 已发 {} · 失败 {}",
            mirror.pending, mirror.sent, mirror.failed
        ));
    }
    if !s.status.is_empty() && s.status != "正常" {
        lines.push(format!("提示 {}", s.status));
    }
    lines.push("命令：排序统计 [本班/白班/夜班/周期/上周期] [全文]".into());
    lines.join("\n")
}
