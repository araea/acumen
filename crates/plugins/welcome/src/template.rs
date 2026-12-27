#![allow(dead_code)]
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Template(pub Vec<String>);

impl Template {
    pub fn of(values: &[&str]) -> Self {
        Self(values.iter().map(|s| s.to_string()).collect())
    }
    pub fn one(value: &str) -> Self {
        Self(vec![value.to_string()])
    }
    pub fn variants(&self) -> impl Iterator<Item = &str> {
        self.0
            .iter()
            .map(String::as_str)
            .filter(|t| !t.trim().is_empty())
    }
    pub fn count(&self) -> usize {
        self.variants().count()
    }
    pub fn silent(&self) -> bool {
        self.count() == 0
    }
    pub fn pick(&self) -> Option<String> {
        let list: Vec<&str> = self.variants().collect();
        if list.is_empty() {
            return None;
        }
        Some(list[rand_index(list.len())].to_string())
    }
    pub fn normalized(&self) -> Self {
        Self(
            self.0
                .iter()
                .filter(|t| !t.trim().is_empty())
                .cloned()
                .collect(),
        )
    }
}

impl Serialize for Template {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter())
    }
}

impl<'de> Deserialize<'de> for Template {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            One(String),
            Many(Vec<String>),
        }
        Ok(Self(match Raw::deserialize(deserializer)? {
            Raw::One(text) => vec![text],
            Raw::Many(list) => list,
        }))
    }
}

static RAND_COUNTER: AtomicU64 = AtomicU64::new(0);
pub fn rand_index(len: usize) -> usize {
    if len <= 1 {
        return 0;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    let c = RAND_COUNTER.fetch_add(0x9E3779B97F4A7C15u64, Ordering::Relaxed);
    let mut x = nanos ^ c ^ (std::process::id() as u64).rotate_left(17);
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    ((x.wrapping_mul(0x2545F4914F6CDD1D)) as usize) % len
}

pub fn rand_range(start: u32, end: u32) -> u32 {
    if end <= start {
        return start;
    }
    start + (rand_index((end - start) as usize + 1) as u32)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    At,
    Image(Option<String>),
    Avatar,
    Face(String),
}

pub struct Vars {
    pub values: HashMap<String, String>,
    pub custom: std::collections::BTreeMap<String, Template>,
}

impl Vars {
    pub fn new() -> Self {
        Self {
            values: HashMap::new(),
            custom: Default::default(),
        }
    }
    pub fn set(mut self, key: &str, value: impl Into<String>) -> Self {
        self.values.insert(key.to_string(), value.into());
        self
    }
    pub fn set_mut(&mut self, key: &str, value: impl Into<String>) {
        self.values.insert(key.to_string(), value.into());
    }
}

pub fn parse_pieces(template: &str, vars: &Vars, allow_media: bool) -> Vec<Piece> {
    parse_inner(template, vars, allow_media, 0)
}

fn parse_inner(template: &str, vars: &Vars, allow_media: bool, depth: usize) -> Vec<Piece> {
    let chars: Vec<char> = template.chars().collect();
    let mut out: Vec<Piece> = Vec::new();
    let mut text = String::new();
    let flush = |out: &mut Vec<Piece>, text: &mut String| {
        if !text.is_empty() {
            out.push(Piece::Text(std::mem::take(text)));
        }
    };
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '{' {
            text.push(chars[i]);
            i += 1;
            continue;
        }
        let Some(rel) = chars[i + 1..].iter().position(|c| *c == '}') else {
            text.push(chars[i]);
            i += 1;
            continue;
        };
        let end = i + 1 + rel;
        let inner: String = chars[i + 1..end].iter().collect();
        i = end + 1;
        if inner.is_empty() {
            text.push_str("{}");
            continue;
        }
        if inner.contains('|') {
            let options: Vec<&str> = inner.split('|').collect();
            let pick = options[rand_index(options.len())];
            text.push_str(pick);
            continue;
        }
        if let Some(face) = inner.strip_prefix("face:") {
            if allow_media && !face.trim().is_empty() {
                flush(&mut out, &mut text);
                out.push(Piece::Face(face.trim().to_string()));
            } else {
                text.push_str(&format!("{{{inner}}}"));
            }
            continue;
        }
        match inner.as_str() {
            "at" => {
                flush(&mut out, &mut text);
                out.push(Piece::At);
            }
            "image" if allow_media => {
                flush(&mut out, &mut text);
                out.push(Piece::Image(None));
            }
            "avatar" if allow_media => {
                flush(&mut out, &mut text);
                out.push(Piece::Avatar);
            }
            _ => {
                if let Some(value) = vars.values.get(&inner) {
                    text.push_str(value);
                } else if depth == 0 {
                    if let Some(custom) = vars.custom.get(&inner) {
                        if let Some(choice) = custom.pick() {
                            let sub = parse_inner(&choice, vars, allow_media, depth + 1);
                            for piece in sub {
                                match piece {
                                    Piece::Text(t) => text.push_str(&t),
                                    other => {
                                        flush(&mut out, &mut text);
                                        out.push(other);
                                    }
                                }
                            }
                        }
                    } else {
                        text.push_str(&format!("{{{inner}}}"));
                    }
                } else {
                    text.push_str(&format!("{{{inner}}}"));
                }
            }
        }
    }
    flush(&mut out, &mut text);
    out
}

pub fn plain_text(template: &str, vars: &Vars) -> String {
    parse_pieces(template, vars, false)
        .into_iter()
        .filter_map(|p| match p {
            Piece::Text(t) => Some(t),
            _ => None,
        })
        .collect()
}

pub fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn template_accepts_string_or_array_and_skips_blank() {
        let one: Template = serde_json::from_str("\"你好\"").unwrap();
        assert_eq!(one.0, vec!["你好"]);
        let many: Template = serde_json::from_str("[\"a\",\"\",\"b\"]").unwrap();
        assert_eq!(many.count(), 2);
        assert!(Template::of(&["", "  "]).silent());
    }

    #[test]
    fn placeholders_render_text_at_face_and_custom() {
        let mut vars = Vars::new();
        vars.set_mut("name", "小林");
        vars.set_mut("group", "测试群");
        vars.custom.insert(
            "群规".into(),
            Template::of(&["不发广告，欢迎来到{group}{face:14}"]),
        );
        let pieces = parse_pieces("欢迎 {at} {name} {群规}", &vars, true);
        assert!(pieces.iter().any(|p| matches!(p, Piece::At)));
        assert!(pieces.iter().any(|p| matches!(p, Piece::Text(t) if t.contains("小林") && t.contains("测试群") && t.contains("不发广告"))));
        assert!(
            pieces
                .iter()
                .any(|p| matches!(p, Piece::Face(id) if id == "14"))
        );
    }

    #[test]
    fn custom_placeholders_do_not_recurse_and_random_choices_resolve() {
        let mut vars = Vars::new();
        let mut custom = BTreeMap::new();
        custom.insert("套娃".into(), Template::of(&["{群规}"]));
        custom.insert("群规".into(), Template::of(&["守规矩"]));
        vars.custom = custom;
        assert_eq!(plain_text("{套娃}", &vars), "{群规}");
        let picked = plain_text("{甲|乙}", &vars);
        assert!(picked == "甲" || picked == "乙");
    }

    #[test]
    fn xml_escape_covers_attributes() {
        assert_eq!(xml_escape("a<&>\"b"), "a&lt;&amp;&gt;&quot;b");
    }
}
