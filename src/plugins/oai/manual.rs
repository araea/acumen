//! `oai` 的帮助卡：接入状态、常用指令、思考强度与全部用法。
//!
//! 版式走手册卡那套文档模型（[`crate::render::web`]）。阅读顺序照着用户真正会问的
//! 那件事排：先看现在能不能用、默认模型是谁、思考强度在哪调，再是每天会打的几句，
//! 最后才动模型与接入。说明只留关键动作与后果，能意会的重复解释删掉。
//!
//! 卡片与纯文本回退从同一份数据出（[`GROUPS`] 与 [`Overview`]），图里一套、字里另一套
//! 迟早对不上。出图走 [`crate::render::web::capture`] 的内容缓存：状态没变就直接发上次那张。

use super::setup::Overview;
use super::types::{Tools, THINKING_LEVELS};
use crate::render::web::{Block, Cmd, Doc, Fact, Theme, Tone};

/// 一组指令：标题、英文代号，以及（指令、说明）。
///
/// 指令里要原样敲的字写在外面，要换成自己内容的占位符用 `{…}`、可省的用 `[…]`。
struct Group {
    title: &'static str,
    en: &'static str,
    cmds: &'static [(&'static str, &'static str)],
}

/// 三步上手：新读者从建房间到开口。
const STEPS: &[(&str, &str, &str)] = &[
    ("建一间房", "##{名称} {提示词}", "性格或用途写在提示词里；模型可省"),
    ("开聊", "{房间} {内容}", "引用、图片也算；长文自动排成图"),
    ("按需开能力", "{房间}?联网", "默认只聊天；?全量 能跑命令、办群事"),
];

/// 思考强度的三条用法。默认档位直接拉满，想省钱或想快时才往下调。
const THINKING: &[(&str, &str)] = &[
    ("{房间}%思考 [档位]", "设强度；只写它看当前；写 默认 跟随默认"),
    ("{房间}%{模型}:max", "换模型并设强度；不带 :档位 保留原强度"),
];

/// 分组顺序即阅读顺序：先会聊，再管房间，再翻历史，最后才是接模型。
const GROUPS: &[Group] = &[
    Group {
        title: "对话",
        en: "CHAT",
        cmds: &[
            ("{房间} {内容}", "直接对话；引用一条消息也算"),
            ("~{房间} {内容}", "临时会话，说完就忘"),
            ("\"{房间} {内容}", "只回文字，不排成图"),
            ("&{房间} {内容}", "只用自己的私有历史"),
            ("{房间}~", "重新生成上一条"),
            ("{房间}!", "让它停下来"),
        ],
    },
    Group {
        title: "房间",
        en: "ROOMS",
        cmds: &[
            ("##{名称} [模型] [提示词]", "新建或更新，后两项可省"),
            ("{房间}%", "看当前模型；带模型就是换模型"),
            ("{房间}%思考 [档位]", "看或改思考强度；默认 跟随默认"),
            ("{房间}?{档位}", "看或切换工具：无工具 / 联网 / 全量"),
            ("{房间}${提示词}", "改提示词；只写 $ 清空"),
            ("{房间}~={新名}", "重命名；~# 复制一间"),
            ("{房间}:{描述}", "写描述；##: 批量生成"),
            ("-#{名称}", "删除房间"),
            ("/#", "房间列表；/% 模型表"),
        ],
    },
    Group {
        title: "历史",
        en: "HISTORY",
        cmds: &[
            ("{房间}/*", "全部；/1-5 看一段"),
            ("{房间}_*", "导出成 .txt"),
            ("{房间}'{序号} {内容}", "改第几条"),
            ("{房间}-{序号}", "删第几条；-* 清空"),
        ],
    },
    Group {
        title: "模型与接入",
        en: "MODELS",
        cmds: &[
            ("oai {供应商} {密钥}", "接上一家，存好撤回消息"),
            ("oai 用 {模型}", "换默认，跟随的一起换"),
            ("oai {名字} {地址} {密钥}", "接自己的中转站，之后 名字/模型 都能用"),
            ("oai {名字} 清除", "清掉一家的密钥"),
        ],
    },
];

/// 画图、写歌、拍片的几句速记。
const MEDIA: &[&str] = &[
    "建一间用图像 / 音乐 / 视频模型的房间（如 ##画画 gpt-image-2.5），发内容就直接出成品",
    "发图、引用图片，或在房间名后 @某人，那张图当垫图；可加 --size、--quality",
    "模型手里的画图 / 写歌 / 拍片工具按 [oai.media] 指定的接口走；一类没接就不挂那件工具",
];

fn media_line(overview: &Overview) -> String {
    if overview.media.iter().all(|(_, state)| state == "没接") {
        return "都没接（可选）".to_string();
    }
    overview
        .media
        .iter()
        .map(|(kind, state)| format!("{kind} {state}"))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn who(tools: Tools) -> &'static str {
    match tools {
        Tools::Full => "仅号主与管理员",
        _ => "任何人",
    }
}

fn level(tools: Tools) -> u8 {
    match tools {
        Tools::Off => 1,
        Tools::Web => 2,
        Tools::Full => 3,
    }
}

fn gap(overview: &Overview) -> Option<String> {
    if overview.ready {
        return None;
    }
    Some(match &overview.switch_to {
        Some(name) => format!(
            "默认模型 {} 这家还没接。已经接上的 {name} 能用：发 oai 用 {name}",
            overview.default_model
        ),
        None => format!(
            "还没接模型供应商：号主发 oai deepseek 密钥，验过就能用（默认模型 {}）",
            overview.default_model
        ),
    })
}

fn providers_line(overview: &Overview) -> String {
    if overview.providers.is_empty() {
        return "一家都没配".to_string();
    }
    overview
        .providers
        .iter()
        .map(|(name, state)| if state == "已接上" { name.clone() } else { format!("{name}（{state}）") })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// 房间数与其中挂着工具（联网或全量）的几间。
pub(super) struct Rooms {
    pub(super) total: usize,
    pub(super) tooled: usize,
}

fn cmd(cmd: &str, note: &str) -> Cmd {
    Cmd {
        prefix: String::new(),
        cmd: cmd.into(),
        note: note.into(),
        aliases: Vec::new(),
    }
}

/// 帮助卡的文档模型。
///
/// 结构即引导：页首状态（能不能用、默认模型与思考强度）→ 三步上手 → 思考强度
/// → 对话 / 房间 / 历史（日常）→ 模型与接入 → 画图与慎用。每一段只回答一个问题，
/// 往下读不必回头。
pub(super) fn doc(overview: &Overview, rooms: &Rooms) -> Doc {
    let mut blocks = vec![Block::Title {
        title: "智能对话".into(),
        pill: Some(if overview.ready { ("可以用了".into(), true) } else { ("还没接上".into(), false) }),
        sub: format!(
            "{} 间房 · {} 间挂着工具 · {} 家供应商已接",
            rooms.total,
            rooms.tooled,
            overview.connected
        ),
    }];
    let mut facts = vec![
        Fact {
            label: "默认模型".into(),
            command: format!("{} · 思考 {}", overview.default_model, overview.default_thinking),
        },
        Fact {
            label: "联网".into(),
            command: overview
                .search
                .as_ref()
                .filter(|chain| !chain.is_empty())
                .map(|chain| chain.join(" → "))
                .unwrap_or_else(|| "关闭".into()),
        },
        Fact {
            label: "供应商".into(),
            command: providers_line(overview),
        },
    ];
    if !overview.media.is_empty() {
        facts.push(Fact { label: "媒体".into(), command: media_line(overview) });
    }
    if !overview.relay.is_empty() {
        facts.push(Fact {
            label: "默认接口".into(),
            command: if overview.relay_key { overview.relay.clone() } else { format!("{}（缺密钥）", overview.relay) },
        });
    }
    blocks.push(Block::Facts(facts));
    if let Some(text) = gap(overview) {
        blocks.push(Block::Callout { tone: Tone::Info, text });
    }

    if !overview.ready {
        blocks.push(Block::Section {
            title: "三步上手".into(),
            en: "START".into(),
            count: "3 步".into(),
        });
        blocks.push(Block::CommandGrid(
            STEPS
                .iter()
                .map(|(_, command, note)| cmd(command, note))
                .collect(),
        ));
    }

    blocks.push(Block::Section {
        title: "思考强度".into(),
        en: "THINKING".into(),
        count: if overview.default_thinking == "自动" { "模型默认".into() } else { format!("默认 {}", overview.default_thinking) },
    });
    let thinking_lead = if overview.default_thinking == "自动" {
        format!("{} 用模型默认档位；随时一句指令改思考强度。", overview.default_model)
    } else {
        format!(
            "{} 默认拉满 {}：想得最深、效果最强；档位越高越慢，随时一句指令就改。",
            overview.default_model, overview.default_thinking
        )
    };
    blocks.push(Block::Lead(thinking_lead));
    blocks.push(Block::Choices {
        items: THINKING_LEVELS.iter().map(|level| (*level).to_string()).collect(),
        active: overview.default_thinking.clone(),
    });
    blocks.push(Block::CommandGrid(THINKING.iter().map(|(c, n)| cmd(c, n)).collect()));

    blocks.push(Block::Section {
        title: "工具三档".into(),
        en: "TOOLS".into(),
        count: format!("{} 档", Tools::ALL.len()),
    });
    blocks.push(Block::Tiers(
        Tools::ALL
            .iter()
            .map(|&tools| crate::render::web::Tier {
                level: level(tools),
                name: tools.label().into(),
                summary: tools.summary().into(),
                command: format!("{{房间}}?{}", tools.label()),
                who: who(tools).into(),
                default: tools == Tools::default(),
            })
            .collect(),
    ));

    for group in GROUPS {
        blocks.push(Block::Section {
            title: group.title.into(),
            en: group.en.into(),
            count: format!("{} 条", group.cmds.len()),
        });
        blocks.push(Block::CommandGrid(
            group.cmds.iter().map(|(c, n)| cmd(c, n)).collect(),
        ));
    }

    blocks.push(Block::Section {
        title: "画图与媒体".into(),
        en: "MEDIA".into(),
        count: format!("{} 条", MEDIA.len()),
    });
    blocks.push(Block::Notes(MEDIA.iter().map(|line| (*line).to_string()).collect()));
    blocks.push(Block::Callout {
        tone: Tone::Info,
        text: "慎用：-* 清空所有房间的公有历史，-*! 连私有历史一起清；发了就算数，不可撤销".into(),
    });

    Doc {
        theme: Theme::Help,
        width: super::lists::WIDTH,
        kicker: "ACUMEN · OAI".into(),
        blocks,
        foot: format!(
            "花括号换成自己的内容，方括号可省；oai 与符号指令带不带前缀都认，~ \" & 可叠加。认得的供应商：{}",
            super::setup::known_list()
        ),
        hint: ("看帮助 · 调思考".into(), "oai  ·  {房间}%思考 max".into()),
    }
}

/// 出图关掉或失败时发的文本；与卡片同一份数据。
pub(super) fn markdown(overview: &Overview, rooms: &Rooms) -> String {
    let mut out = String::from("## 接入状态\n");
    out.push_str(&format!(
        "- 默认模型：{} · 思考 {}（{}）\n",
        overview.default_model,
        overview.default_thinking,
        if overview.ready { "可以用了" } else { "这家还没接" }
    ));
    match &overview.search {
        Some(chain) if !chain.is_empty() => out.push_str(&format!("- 联网：{}\n", chain.join(" → "))),
        Some(_) => out.push_str("- 联网：没有可用的后端\n"),
        None => out.push_str("- 联网：已关闭\n"),
    }
    out.push_str(&format!("- 供应商：{}\n", providers_line(overview)));
    out.push_str(&format!("- 媒体：{}\n", media_line(overview)));
    if !overview.relay.is_empty() {
        out.push_str(&format!("- 默认接口：{}{}\n", overview.relay, if overview.relay_key { "" } else { "（缺密钥）" }));
    }
    out.push_str(&format!("- 房间：{} 间，{} 间挂着工具\n", rooms.total, rooms.tooled));
    if let Some(text) = gap(overview) {
        out.push_str(&format!("\n💡 {text}\n"));
    }

    if !overview.ready {
        out.push_str("\n## 三步上手\n");
        for (index, (title, command, note)) in STEPS.iter().enumerate() {
            out.push_str(&format!("{}. **{title}**：`{command}` {note}\n", index + 1));
        }
    }
    out.push_str("\n## 思考强度\n");
    out.push_str(&format!(
        "{} 默认思考 {}；档位：{}。\n",
        overview.default_model,
        overview.default_thinking,
        THINKING_LEVELS.join(" / ")
    ));
    for (command, note) in THINKING {
        out.push_str(&format!("- `{command}` {note}\n"));
    }
    out.push_str("\n## 工具三档\n");
    for tools in Tools::ALL {
        out.push_str(&format!(
            "- `{{房间}}?{}` {}（{}{}）\n",
            tools.label(),
            tools.summary(),
            who(tools),
            if tools == Tools::default() { "；新房间默认" } else { "" }
        ));
    }
    for group in GROUPS {
        out.push_str(&format!("\n## {}\n", group.title));
        for (command, note) in group.cmds {
            out.push_str(&format!("- `{command}` {note}\n"));
        }
    }
    out.push_str("\n## 画图与媒体\n");
    for line in MEDIA {
        out.push_str(&format!("- {line}\n"));
    }
    out.push_str("\n慎用：`-*` 清空所有房间的公有历史，`-*!` 连私有历史一起清。指令前缀可省。\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::web;

    fn sample(ready: bool) -> Overview {
        Overview {
            default_model: "deepseek/deepseek-flash".into(),
            default_thinking: "max".into(),
            ready,
            switch_to: (!ready).then(|| "mimo".to_string()),
            relay: "https://api.example.com/v1".into(),
            relay_key: true,
            providers: vec![("DeepSeek".into(), "已接上".into()), ("小米 MiMo".into(), "缺密钥".into())],
            media: vec![
                ("图像".into(), "relay/gpt-image-2.5".into()),
                ("音乐".into(), "没接".into()),
                ("视频".into(), "没接".into()),
            ],
            connected: 1,
            search: Some(vec!["deepseek".into(), "bing".into(), "duckduckgo".into()]),
        }
    }

    #[test]
    fn card_and_text_list_every_tier_group_and_thinking_command() {
        let rooms = Rooms { total: 4, tooled: 1 };
        let html = web::html(&doc(&sample(true), &rooms));
        let text = markdown(&sample(true), &rooms);
        for tools in Tools::ALL {
            assert!(html.contains(tools.label()) && text.contains(tools.label()));
        }
        for group in GROUPS {
            assert!(html.contains(group.title) && text.contains(group.title));
        }
        assert!(html.contains("思考强度") && text.contains("思考强度"));
        assert!(html.contains("%思考") && text.contains("{房间}%思考 [档位]"));
        assert!(html.contains("md-choices") && html.contains("md-cmd-grid"));
        assert!(html.contains("active") && text.contains("max"));
        // 分组在纯文本里按阅读顺序出现：对话在前，模型与接入殿后。
        let chat = text.find("## 对话").unwrap();
        let rooms_i = text.find("## 房间").unwrap();
        let history = text.find("## 历史").unwrap();
        let models = text.find("## 模型与接入").unwrap();
        assert!(chat < rooms_i && rooms_i < history && history < models);
        assert!(text.contains("`oai 用 {模型}`"));
        assert!(markdown(&sample(false), &Rooms { total: 0, tooled: 0 }).contains("oai 用 mimo"));
    }

    /// 出一份 HTML 看版式：`ACUMEN_DUMP=目录 cargo test --release manual::tests::dump -- --ignored`。
    #[test]
    #[ignore]
    fn dump() {
        let dir = std::env::var("ACUMEN_DUMP").expect("ACUMEN_DUMP");
        let rooms = Rooms { total: 4, tooled: 1 };
        std::fs::write(format!("{dir}/oai-help.html"), web::html(&doc(&sample(true), &rooms))).unwrap();
        let empty = Rooms { total: 0, tooled: 0 };
        std::fs::write(format!("{dir}/oai-help-gap.html"), web::html(&doc(&sample(false), &empty))).unwrap();
    }
}
