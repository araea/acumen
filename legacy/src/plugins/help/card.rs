//! 网页卡片：共用纸面排版，由 Chromium 完成字体塑形、换行与 PNG 截图。
//!
//! 四张帮助卡（总览、详情、全部指令索引、指令搜索）共用同一套手册语言：
//! 顶部是带品牌标记的头图，分区用 Material Symbols 图标与色调形状区分，
//! 指令按「照原样敲」的字与可替换占位符分色。

use super::{
    Entry, Group, IndexSection, SearchResults, needs_prefix, section_for, split_aliases,
};
use crate::plugins::Cmd;
use crate::render::web::{self, Block, Cmd as WebCmd, Doc, Fact, IndexGroup, Item, SearchGroup, State, Theme, Tile, Tone};

/// 成图宽度：卡面 520 加两侧各 20 的相纸，与智能回复卡同宽。
///
/// 总览与详情共用这一档。早先总览放宽到 920 两列并排、一屏扫完，代价是手机里全屏看时
/// 字只剩 8dp 上下；现在宁可图长一些，也让每个字在手机上不必放大就能读。
const WIDTH: f32 = 560.0;

/// 搜索卡里最多展示的插件与指令条数；与纯文本回退同一口径。
const SEARCH_PLUGIN_LIMIT: usize = 6;
const SEARCH_COMMAND_LIMIT: usize = 24;

/// 带前缀的完整指令。符号指令本身就是完整写法，不再拼前缀。
fn full_cmd(prefix: &str, cmd: &str) -> String {
    if needs_prefix(cmd) {
        format!("{prefix}{cmd}")
    } else {
        cmd.to_string()
    }
}

/// 注册表里的一条指令 → 卡片用的指令：主指令抬出来，别名各自补全前缀。
fn web_cmd(prefix: &str, cmd: &Cmd) -> WebCmd {
    let (primary, aliases) = split_aliases(cmd.cmd);
    WebCmd {
        prefix: if needs_prefix(primary) {
            prefix.into()
        } else {
            String::new()
        },
        cmd: primary.into(),
        note: cmd.note.into(),
        aliases: aliases.iter().map(|alias| full_cmd(prefix, alias)).collect(),
    }
}

/// 一张待渲染的卡片：Doc 与它的渲染入口绑在一起
pub struct Card(Doc);

impl Card {
    /// 出图失败时由调用方回退到完整文本。
    pub async fn render(&self, scale: f64, browser_path: Option<&str>) -> anyhow::Result<String> {
        web::capture(&self.0, scale, browser_path).await
    }

    #[cfg(test)]
    pub fn html(&self) -> String {
        web::html(&self.0)
    }
}

/// 总览卡：头图 + 三格读数 + 按用途分区的紧凑目录。
pub fn overview(groups: &[Group], prefix: &str, commands: usize) -> Card {
    let total = groups.iter().map(|g| g.items.len()).sum::<usize>();
    let on = groups
        .iter()
        .flat_map(|g| g.items.iter())
        .filter(|e| e.enabled)
        .count();
    let mut blocks = vec![
        Block::Hero {
            title: "插件总览".into(),
            pill: None,
            sub: format!("按用途查找功能 · {commands} 条指令 · 指令前缀 {prefix}"),
        },
        Block::Tiles(vec![
            Tile {
                value: total.to_string(),
                label: "全部".into(),
                state: State::Plain,
            },
            Tile {
                value: on.to_string(),
                label: "已启用".into(),
                state: State::On,
            },
            Tile {
                value: (total - on).to_string(),
                label: "已停用".into(),
                state: State::Off,
            },
        ]),
    ];

    for group in groups {
        blocks.push(Block::SectionGuide {
            title: group.title.into(),
            en: group.en.into(),
            count: format!("{} 项", group.items.len()),
            icon: group.icon,
            tone: group.code,
            hint: group.hint.into(),
        });
        blocks.push(Block::Items(
            group
                .items
                .iter()
                .map(|e| Item {
                    name: e.display.into(),
                    key: e.name.into(),
                    desc: e.tagline.into(),
                    on: e.enabled,
                })
                .collect(),
        ));
    }

    blocks.push(Block::Notes(vec![
        "空心点是已停用，没标的都是启用状态".into(),
        format!("开关与配置用 {prefix}ctl；首次启用会自动初始化"),
        "定时排期的改动要到下次连接才生效".into(),
    ]));

    Card(Doc {
        theme: Theme::Help,
        width: WIDTH,
        kicker: "ACUMEN · MANUAL".into(),
        blocks,
        foot: "开关状态以当前配置为准".into(),
        hint: (
            "按关键词搜指令，或看全部指令索引".into(),
            format!("{prefix}help <关键词> · {prefix}help 指令"),
        ),
    })
}

/// 详情卡：头图带状态与分区，简介一段，指令一条一段；照打的字与占位符分开着色。
pub fn detail(entry: &Entry, cmds: &[Cmd], prefix: &str, section: &'static super::Section) -> Card {
    let mut blocks = vec![
        Block::Hero {
            title: entry.display.into(),
            pill: Some((
                if entry.enabled { "已启用" } else { "已停用" }.into(),
                entry.enabled,
            )),
            sub: format!("{} · 配置键 {}", section.name, entry.name),
        },
        Block::Lead(entry.desc.into()),
    ];

    if cmds.is_empty() {
        blocks.push(Block::Callout {
            tone: Tone::Empty,
            text: "该插件自动工作，没有需要手动触发的指令".into(),
        });
    } else {
        blocks.push(Block::SectionGuide {
            title: "指令".into(),
            en: "COMMANDS".into(),
            count: format!("{} 条", cmds.len()),
            icon: "terminal",
            tone: "group",
            hint: "花括号、方括号里换成自己的内容，其余照原样敲".into(),
        });
        blocks.push(Block::Docs(cmds.iter().map(|c| web_cmd(prefix, c)).collect()));
    }

    blocks.push(Block::SectionGuide {
        title: "管理".into(),
        en: "MANAGE".into(),
        count: String::new(),
        icon: "tune",
        tone: "system",
        hint: "在聊天里查配置、开关插件".into(),
    });
    blocks.push(Block::Facts(vec![
        Fact {
            label: "查看配置".into(),
            command: format!("{prefix}ctl show {}", entry.name),
        },
        Fact {
            label: "启用".into(),
            command: format!("{prefix}ctl on {}", entry.name),
        },
        Fact {
            label: "停用".into(),
            command: format!("{prefix}ctl off {}", entry.name),
        },
    ]));
    blocks.push(Block::Callout {
        tone: Tone::Info,
        text: format!("首次启用自动初始化；定时排期的改动要到下次连接才生效。全部插件的状态见 {prefix}ctl list"),
    });

    Card(Doc {
        theme: Theme::Help,
        width: WIDTH,
        kicker: "ACUMEN · PLUGIN".into(),
        blocks,
        foot: "知微 · 插件手册".into(),
        hint: ("回到插件总览".into(), format!("{prefix}help")),
    })
}

/// 全部指令索引卡：按分区 → 插件分组，指令压成等宽小胶囊，一图查全。
pub fn command_index(sections: &[IndexSection], prefix: &str, total_commands: usize) -> Card {
    let plugins: usize = sections.iter().map(|group| group.plugins.len()).sum();
    let mut blocks = vec![Block::Hero {
        title: "全部指令".into(),
        pill: None,
        sub: format!("{plugins} 个插件 · {total_commands} 条指令 · 指令前缀 {prefix}"),
    }];

    for group in sections {
        let cmds: usize = group.plugins.iter().map(|p| p.commands.len()).sum();
        let section = group.section;
        blocks.push(Block::SectionGuide {
            title: section.name.into(),
            en: section.en.into(),
            count: format!("{cmds} 条"),
            icon: section.icon,
            tone: section.code,
            hint: String::new(),
        });
        blocks.push(Block::CommandIndex(
            group
                .plugins
                .iter()
                .map(|plugin| IndexGroup {
                    name: plugin.display_name.into(),
                    key: plugin.name.into(),
                    cmds: plugin
                        .commands
                        .iter()
                        .map(|cmd| {
                            let mut item = web_cmd(prefix, cmd);
                            item.note.clear();
                            item
                        })
                        .collect(),
                })
                .collect(),
        ));
    }

    let total = super::command_total();
    blocks.push(Block::Callout {
        tone: Tone::Info,
        text: format!(
            "方括号可省，花括号与尖括号换成自己的内容。单个插件的完整用法发 {prefix}help <插件名>；{total} 条指令也能发 {prefix}help 指令分页看文字版。"
        ),
    });

    Card(Doc {
        theme: Theme::Help,
        width: WIDTH,
        kicker: "ACUMEN · INDEX".into(),
        blocks,
        foot: "知微 · 指令索引".into(),
        hint: ("按关键词搜一条指令".into(), format!("{prefix}help <关键词>")),
    })
}

/// 指令搜索卡：相关插件 + 按插件归组的命中指令，标亮命中的字。
pub fn search(query: &str, results: &SearchResults, prefix: &str) -> Card {
    let query = query.trim();
    let plugin_total = results.plugins.len();
    let command_total = results.commands.len();
    let mut counts = Vec::new();
    if plugin_total > 0 {
        counts.push(format!("{plugin_total} 个插件"));
    }
    counts.push(format!("{command_total} 条指令"));
    let mut blocks = vec![Block::Hero {
        title: "指令搜索".into(),
        pill: None,
        sub: format!("「{query}」命中 {}", counts.join(" · ")),
    }];

    if !results.plugins.is_empty() {
        blocks.push(Block::SectionGuide {
            title: "相关插件".into(),
            en: "PLUGINS".into(),
            count: format!("{plugin_total} 个"),
            icon: "extension",
            tone: "group",
            hint: format!("发 {prefix}help <插件名> 看它的完整说明与指令"),
        });
        blocks.push(Block::Items(
            results
                .plugins
                .iter()
                .take(SEARCH_PLUGIN_LIMIT)
                .map(|entry| Item {
                    name: entry.display.into(),
                    key: entry.name.into(),
                    desc: entry.tagline.into(),
                    on: entry.enabled,
                })
                .collect(),
        ));
    }

    if !results.commands.is_empty() {
        blocks.push(Block::SectionGuide {
            title: "匹配指令".into(),
            en: "COMMANDS".into(),
            count: format!("{command_total} 条"),
            icon: "search",
            tone: "group",
            hint: "标亮的是命中的字；指令整条照打，方括号里可省".into(),
        });
        let mut groups: Vec<SearchGroup> = Vec::new();
        for (plugin, cmd) in results.commands.iter().take(SEARCH_COMMAND_LIMIT) {
            let section = section_for(plugin.section);
            let item = {
                let mut item = web_cmd(prefix, cmd);
                // 索引与搜索结果都只留命中的内容，占位符与别名仍然完整。
                item.note = cmd.note.into();
                item
            };
            match groups.last_mut() {
                Some(group) if group.key == plugin.name => group.hits.push(item),
                _ => groups.push(SearchGroup {
                    name: plugin.display_name.into(),
                    key: plugin.name.into(),
                    section: section.name.into(),
                    icon: section.icon,
                    tone: section.code,
                    hits: vec![item],
                }),
            }
        }
        blocks.push(Block::SearchHits {
            query: query.into(),
            groups,
        });
    }

    let mut tail = if command_total > SEARCH_COMMAND_LIMIT {
        format!(
            "另有 {} 条指令未列出，把关键词写具体些；",
            command_total - SEARCH_COMMAND_LIMIT
        )
    } else {
        String::new()
    };
    if plugin_total > SEARCH_PLUGIN_LIMIT {
        tail.push_str(&format!("另有 {} 个相关插件未列出；", plugin_total - SEARCH_PLUGIN_LIMIT));
    }
    if results.commands.is_empty() {
        tail.push_str(&format!(
            "没有匹配到指令，但上面这些插件可能对路：发 {prefix}help <插件名> 看它们的用法；"
        ));
    }
    tail.push_str(&format!(
        "插件总览 {prefix}help · 全部 {} 条指令 {prefix}help 指令",
        super::command_total()
    ));
    blocks.push(Block::Callout { tone: Tone::Info, text: tail });

    Card(Doc {
        theme: Theme::Help,
        width: WIDTH,
        kicker: "ACUMEN · SEARCH".into(),
        blocks,
        foot: "知微 · 指令搜索".into(),
        hint: ("回到插件总览".into(), format!("{prefix}help")),
    })
}
