use acumen_sdk::PluginContext;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_RULES: usize = 500;
pub const TRASH_KEEP: usize = 20;
pub const MAX_KEYWORDS: usize = 20;
pub const MAX_REPLIES: usize = 10;
pub const MAX_KEYWORD_CHARS: usize = 60;
pub const MAX_REPLY_CHARS: usize = 4000;
pub const MAX_NODES: usize = 100;

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn default_true() -> bool {
    true
}
fn default_mode() -> String {
    "contains".into()
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Book {
    pub next_id: u32,
    pub rules: Vec<Rule>,
    pub trash: Vec<Trashed>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Trashed {
    pub rule: Rule,
    pub at: i64,
    pub group: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Rule {
    pub id: u32,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub keywords: Vec<String>,
    #[serde(default = "default_mode")]
    pub mode: String,
    pub replies: Vec<Reply>,
    pub groups: Vec<String>,
    pub exclude: Vec<String>,
    pub private: bool,
    pub at_only: bool,
    pub forward: bool,
    pub cooldown_seconds: Option<u64>,
    pub author: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub hits: u64,
    pub last_hit: i64,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            id: 0,
            enabled: true,
            keywords: Vec::new(),
            mode: "contains".into(),
            replies: Vec::new(),
            groups: Vec::new(),
            exclude: Vec::new(),
            private: false,
            at_only: false,
            forward: false,
            cooldown_seconds: None,
            author: String::new(),
            created_at: 0,
            updated_at: 0,
            hits: 0,
            last_hit: 0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Node {
    pub name: String,
    pub user_id: String,
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Bubble {
    pub title: String,
    pub desc: String,
    pub price: String,
    pub shop: String,
    pub image: String,
    pub link: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum Reply {
    Forward { forward: Vec<Node> },
    Bubble { bubble: Bubble },
    Text { text: String },
}

impl Reply {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }
    pub fn blank(&self) -> bool {
        match self {
            Self::Text { text } => text.trim().is_empty(),
            Self::Forward { forward } => forward.iter().all(|n| n.text.trim().is_empty()),
            Self::Bubble { bubble } => {
                bubble.title.trim().is_empty()
                    && bubble.desc.trim().is_empty()
                    && bubble.price.trim().is_empty()
            }
        }
    }
    pub fn brief(&self, max: usize) -> String {
        let raw = match self {
            Self::Forward { forward } => return format!("合并转发 {} 条", forward.len()),
            Self::Bubble { bubble } => {
                return format!(
                    "电商气泡：{}",
                    bubble.title.chars().take(max.min(20)).collect::<String>()
                );
            }
            Self::Text { text } => text.as_str(),
        };
        let clean = raw
            .replace("{at}", "@")
            .replace("{name}", "")
            .replace("\n", " ");
        let mut out: String = clean.chars().take(max).collect();
        if clean.chars().count() > max {
            out.push('…');
        }
        out
    }
}

pub fn book_path(ctx: &PluginContext) -> std::path::PathBuf {
    ctx.data_dir().join("rules.json")
}

pub fn load_book(ctx: &PluginContext) -> Book {
    let path = book_path(ctx);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => return Book::default(),
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save_book(ctx: &PluginContext, book: &Book) -> Result<(), String> {
    let path = book_path(ctx);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text = serde_json::to_string_pretty(book).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}
