//! 一天的日程：他今天几点起、在哪、干什么、遇见谁、碰上什么事。
//!
//! 从前的生活线只有八个时段，每段三句候选；这里换成按天生成的整张时间表：
//! 工作日与休息日两套骨架，起床、通勤、上午、午饭、下午、加班、晚上、几点睡，
//! 每一段都有地点、手头的事、忙不忙、看不看得见手机、身边有谁，外加这一段里
//! 随机碰上的事（电梯坏了、被组长夸了一句、外卖送晚了、排位连跪）。
//!
//! 一天只生成一次，落盘跨重启：他今天「在加班」就是加班，不会 21:03 说在吃饭、
//! 21:04 说在打游戏。生成时看一眼天气：下雨就不骑车，天热就多点一杯奶茶。

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::body::Profile;
use super::weather::Weather;
use super::{between, chance, pick, roll};
use crate::plugins::ambient::holidays;

/// 一段日程：钟点是当天第几分钟（左闭右开）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Block {
    pub from: u16,
    pub to: u16,
    /// 在哪：家、地铁、公司、食堂、网吧……
    pub place: String,
    /// 在干什么，写成能直接摆进提示词的样子（「在工位上摸鱼」）。
    pub doing: String,
    /// 0 完全闲，1 腾不出手。
    pub busy: f32,
    /// 看手机的勤快程度，0–1；越大越常掏手机。
    pub phone: f32,
    /// 这段事带来的压力，0–1。
    pub stress: f32,
    /// 身边有谁。
    pub people: Vec<String>,
    /// 睡着了。
    pub sleep: bool,
}

impl Block {
    pub(crate) fn label(&self) -> String {
        let mut text = format!("{}，{}", self.place, self.doing);
        if !self.people.is_empty() {
            text.push_str(&format!("（跟{}）", self.people.join("、")));
        }
        text
    }
}

/// 一天里的一件事：到点发生，写进经历，有的还带着身体或钱包上的后果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Event {
    /// 当天第几分钟。
    pub at: u16,
    pub text: String,
    /// 心情上的一下：−1 很糟，+1 很好。
    pub valence: f32,
    /// 精神上的一下：0 平，1 来劲。
    pub arousal: f32,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum Kind {
    /// 吃了东西：热量、咖啡因、花了多少钱。
    #[serde(rename = "meal")]
    Meal {
        #[serde(default)]
        calories: i32,
        #[serde(default)]
        caffeine: f32,
        #[serde(default)]
        money: i32,
    },
    #[serde(rename = "wake")]
    Wake {
        #[serde(default)]
        hours: f32,
    },
    #[serde(rename = "sleep")]
    Sleep,
    #[serde(rename = "exercise")]
    Exercise {
        #[serde(default)]
        minutes: u32,
    },
    /// 进账或花出去（正进负出）。
    #[serde(rename = "money")]
    Money {
        #[serde(default)]
        amount: i32,
    },
    /// 淋雨、吹风、着凉。
    #[serde(rename = "chill")]
    Chill,
    #[serde(rename = "fun")]
    Fun,
    #[serde(rename = "social")]
    Social,
    #[serde(rename = "work")]
    Work,
    #[serde(rename = "buy")]
    Buy,
    #[serde(rename = "other")]
    Other,
}

/// 一整天的时间表。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct DayPlan {
    /// `YYYY-MM-DD`。
    pub date: String,
    pub blocks: Vec<Block>,
    pub events: Vec<Event>,
    /// 已经发生过几件（事件按时间排好，只往前走）。
    pub fired: usize,
    /// 今晚几点睡（分钟；超过 1440 表示次日凌晨）。
    pub bedtime: u16,
    /// 今早几点醒。
    pub wake: u16,
    /// 昨晚实际睡了几个钟头。
    pub slept_hours: f32,
    /// 今天按休息日过（周末或法定节假日）。
    pub weekend: bool,
    /// 今天是不是法定节假日。
    pub holiday: bool,
    /// 假期的名字（「春节」「国庆节」）；不是假期就是空。
    pub holiday_name: String,
}

impl DayPlan {
    /// 今天还是不是这一张；不是就重生成一张。返回有没有换。
    pub(crate) fn ensure(
        &mut self,
        date: NaiveDate,
        profile: &Profile,
        weather: &Weather,
        insomnia: f32,
        previous: Option<&DayPlan>,
    ) -> bool {
        let stamp = date.to_string();
        if self.date == stamp && !self.blocks.is_empty() {
            return false;
        }
        let mut plan = build(date, profile, weather, insomnia);
        plan.date = stamp;
        if let Some(previous) = previous.filter(|old| !old.date.is_empty() && old.date != plan.date)
        {
            let bed = previous.bedtime.min(1439);
            plan.slept_hours = ((plan.wake + 1440 - bed) as f32 / 60.0).max(0.0);
            if let Some(event) = plan
                .events
                .iter_mut()
                .find(|event| matches!(event.kind, Kind::Wake { .. }))
            {
                event.kind = Kind::Wake {
                    hours: plan.slept_hours,
                };
            }
        }
        *self = plan;
        true
    }

    /// 这个分钟在哪一段里。
    pub(crate) fn block(&self, minute: u16) -> &Block {
        self.blocks
            .iter()
            .find(|block| minute >= block.from && minute < block.to)
            .or(self.blocks.last())
            .unwrap_or(&IDLE)
    }

    /// 到点该发生、还没发生的事。
    pub(crate) fn due(&mut self, minute: u16) -> Vec<Event> {
        let mut fired = self.fired.min(self.events.len());
        let count = self.events[fired..]
            .iter()
            .take_while(|event| event.at <= minute)
            .count();
        let due = self.events[fired..fired + count].to_vec();
        fired += count;
        self.fired = fired;
        due
    }

    /// 待会儿还有什么安排（给「一会儿要开会」那种预感用）。
    pub(crate) fn upcoming(&self, minute: u16) -> Option<&Event> {
        self.events
            .iter()
            .skip(self.fired)
            .find(|event| event.at > minute && event.at < 1440)
    }
}

/// 空表时的兜底：闲着。
static IDLE: Block = Block {
    from: 0,
    to: 1440,
    place: String::new(),
    doing: String::new(),
    busy: 0.2,
    phone: 0.6,
    stress: 0.0,
    people: Vec::new(),
    sleep: false,
};

pub(crate) fn clock(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

/// 当天第几分钟。
pub(crate) fn minute_of(at: i64) -> u16 {
    use chrono::{TimeZone as _, Timelike as _};
    chrono::Local
        .timestamp_opt(at, 0)
        .single()
        .map_or(720, |time| (time.hour() * 60 + time.minute()) as u16)
}

pub(crate) fn date_of(at: i64) -> String {
    use chrono::TimeZone as _;
    chrono::Local
        .timestamp_opt(at, 0)
        .single()
        .map_or_else(
            || chrono::Local::now().date_naive(),
            |time| time.date_naive(),
        )
        .to_string()
}

pub(crate) fn date(at: i64) -> NaiveDate {
    use chrono::TimeZone as _;
    chrono::Local
        .timestamp_opt(at, 0)
        .single()
        .unwrap_or_else(chrono::Local::now)
        .date_naive()
}

struct Builder {
    minute: u16,
    /// 最近这一段是从哪一分钟开始的：一段里的事按它算，不是按段尾算。
    last_start: u16,
    blocks: Vec<Block>,
    events: Vec<Event>,
}

impl Builder {
    fn new() -> Self {
        Self {
            minute: 0,
            last_start: 0,
            blocks: Vec::new(),
            events: Vec::new(),
        }
    }

    /// 从当前分钟到 `to` 是一段。
    #[allow(clippy::too_many_arguments)]
    fn span(
        &mut self,
        to: u16,
        place: &str,
        doing: &str,
        busy: f32,
        phone: f32,
        stress: f32,
        people: &[&str],
    ) {
        let to = to.min(1440);
        if to <= self.minute {
            return;
        }
        self.last_start = self.minute;
        self.blocks.push(Block {
            from: self.minute,
            to,
            place: place.to_string(),
            doing: doing.to_string(),
            busy,
            phone,
            stress,
            people: people.iter().map(ToString::to_string).collect(),
            sleep: doing.starts_with("睡着"),
        });
        self.minute = to;
    }

    /// 在最近这一段开始之后 `offset` 分钟发生一件事（吃饭、被点名，都发生在那段里）。
    /// 在指定的分钟发生一件事。
    fn event_at(&mut self, at: u16, text: impl Into<String>, valence: f32, arousal: f32, kind: Kind) {
        self.events.push(Event { at: at.min(1439), text: text.into(), valence, arousal, kind });
    }

    fn event(
        &mut self,
        offset: u16,
        text: impl Into<String>,
        valence: f32,
        arousal: f32,
        kind: Kind,
    ) {
        self.events.push(Event {
            at: (self.last_start + offset).min(1439),
            text: text.into(),
            valence,
            arousal,
            kind,
        });
    }

    fn done(self, bedtime: u16, wake: u16, weekend: bool) -> DayPlan {
        let mut events = self.events;
        events.sort_by_key(|event| event.at);
        DayPlan {
            date: String::new(),
            blocks: self.blocks,
            events,
            fired: 0,
            bedtime,
            wake,
            slept_hours: 0.0,
            weekend,
            holiday: false,
            holiday_name: String::new(),
        }
    }
}

fn coworkers() -> Vec<&'static str> {
    let mut picked = Vec::new();
    if chance(0.7) {
        picked.push("小周");
    }
    if chance(0.5) {
        picked.push("老陈");
    }
    if picked.is_empty() {
        picked.push("小周");
    }
    picked
}

pub(super) fn build(
    date: NaiveDate,
    profile: &Profile,
    weather: &Weather,
    insomnia: f32,
) -> DayPlan {
    let weekend = holidays::is_day_off(date);
    let holiday_name = holidays::name(date).unwrap_or_default().to_string();
    let rainy = weather.rainy();
    let hot = weather.temp >= 30.0;
    let bedtime_shift = (insomnia * between(30.0, 120.0)) as u16;
    let mut b = Builder::new();

    // ---------- 工作日 ----------
    if !weekend {
        let wake = 470 + between(0.0, 35.0) as u16;
        b.span(wake, "家", "睡着", 1.0, 0.0, 0.0, &[]);
        b.event_at(wake, "醒了", 0.05, 0.2, Kind::Wake { hours: 0.0 });
        b.span(wake + 13, "家", "刚醒，在洗漱", 0.6, 0.35, 0.0, &[]);
        if chance(0.8) {
            let (text, money) = pick(&[
                ("楼下买了两个包子一杯豆浆", 7),
                ("在家冲了碗麦片", 4),
                ("路上买了份煎饼果子", 9),
            ]);
            b.span(wake + 27, "家", "在吃早饭", 0.4, 0.5, 0.0, &[]);
            b.event(
                2,
                format!("{text}，花了 {money}"),
                0.1,
                0.1,
                Kind::Meal {
                    calories: 420,
                    caffeine: profile.coffee * 0.4,
                    money: -money,
                },
            );
        } else {
            b.span(
                wake + 27,
                "家",
                "没胃口，没吃早饭就出门了",
                0.5,
                0.3,
                0.0,
                &[],
            );
        }
        // 通勤：下雨就不骑车。
        let commute: &str = if rainy {
            pick(&["公交", "地铁", "地铁"])
        } else {
            pick(&["地铁", "地铁", "公交", "骑车", "走路"])
        };
        let commute_minutes: u16 = if commute == "走路" { 35 } else { 48 };
        b.span(
            b.minute + commute_minutes,
            commute,
            if commute == "骑车" {
                "骑车在路上，风呼呼的"
            } else {
                "在路上，去上班"
            },
            0.6,
            0.55,
            0.1,
            &["一车厢陌生人"],
        );
        if rainy && commute != "地铁" {
            b.event(10, "路上淋了点雨", -0.2, 0.2, Kind::Chill);
        } else if chance(0.3) {
            let (text, valence) = pick(&[
                ("早高峰安检排长队", -0.15),
                ("地铁挤得脚不沾地", -0.2),
                ("路上看到只很亲人的流浪猫", 0.3),
                ("公交上睡着坐过一站", -0.2),
            ]);
            b.event(15, *text, *valence, 0.2, Kind::Other);
        }

        // 上午：九点到十二点，切成几截。
        let work_start = b.minute.clamp(540, 575);
        if work_start > b.minute {
            b.span(work_start, "公司", "刚到，在收拾东西", 0.3, 0.5, 0.0, &[]);
            if chance(0.12) {
                b.event(2, "电梯坏了，爬了六层楼", -0.2, 0.3, Kind::Work);
            }
        }
        let mates = coworkers();
        let mut cursor = work_start;
        while cursor < 715 {
            let rest = 720 - cursor;
            let kind = roll();
            if kind < 0.22 && rest >= 45 {
                let length = between(45.0, (rest as f32).min(75.0)) as u16;
                b.span(
                    cursor + length,
                    "公司",
                    "在会议室开会",
                    1.0,
                    0.0,
                    0.6,
                    &mates,
                );
                if chance(0.3) {
                    b.event(5, "开会有点犯困，被点了名", -0.2, 0.4, Kind::Work);
                }
            } else if kind < 0.45 {
                let length = between(25.0, (rest as f32).min(55.0)) as u16;
                b.span(
                    cursor + length,
                    "公司",
                    "在工位上摸鱼",
                    0.3,
                    0.75,
                    0.05,
                    &mates,
                );
                if chance(0.25) {
                    let (text, valence) = pick(&[
                        ("摸鱼摸得心虚", -0.05),
                        ("跟小周闲扯了几句", 0.15),
                        ("刷到个离谱的新闻", 0.1),
                    ]);
                    b.event(10, *text, *valence, 0.1, Kind::Other);
                }
            } else {
                let length = between(35.0, (rest as f32).min(70.0)) as u16;
                b.span(
                    cursor + length,
                    "公司",
                    pick(&["在工位上干活", "在赶手上的东西", "在改bug", "在写周报"]),
                    0.85,
                    0.3,
                    0.35,
                    &mates,
                );
                if chance(0.18) {
                    let (text, valence, arousal) = pick(&[
                        ("打印机卡纸，弄了十分钟", -0.15, 0.1),
                        ("被组长当众夸了一句", 0.3, 0.3),
                        ("被组长叫去对需求", -0.15, 0.3),
                        ("今天活不多，过得挺闲", 0.15, -0.1),
                    ]);
                    b.event(8, *text, *valence, *arousal, Kind::Work);
                }
            }
            cursor = b.minute;
        }

        // 午饭。
        let lunch_end = 800;
        let (lunch, money) = pick(&[
            ("食堂吃了份辣椒炒肉", 14),
            ("点了个外卖，边刷手机边等", 28),
            ("下楼便利店买了个饭团和关东煮", 17),
            ("跟小周去楼下馆子吃了碗面", 32),
        ]);
        b.span(
            755,
            pick(&["食堂", "公司", "楼下馆子"]),
            "在吃午饭",
            0.3,
            0.7,
            0.0,
            &mates,
        );
        b.event(
            3,
            format!("{lunch}，花了 {money}"),
            0.15,
            0.1,
            Kind::Meal {
                calories: 750,
                caffeine: 0.0,
                money: -money,
            },
        );
        if chance(0.7) {
            b.span(lunch_end, "公司", "吃完饭趴着眯一会儿", 0.6, 0.15, 0.0, &[]);
        } else {
            b.span(lunch_end, "公司", "吃完饭刷手机", 0.25, 0.85, 0.0, &[]);
        }

        // 下午：到十八点，运气不好就加班。
        let overtime = chance(0.28);
        let end = if overtime {
            1140 + between(0.0, 60.0) as u16
        } else {
            1080
        };
        let mut cursor = lunch_end;
        let mut tea_done = false;
        while cursor < end {
            let rest = end - cursor;
            let kind = roll();
            if kind < 0.15 && rest >= 50 {
                let length = between(45.0, (rest as f32).min(70.0)) as u16;
                b.span(
                    cursor + length,
                    "公司",
                    "在会议室开会",
                    1.0,
                    0.0,
                    0.6,
                    &mates,
                );
            } else if kind < 0.4 {
                let length = between(25.0, (rest as f32).min(50.0)) as u16;
                b.span(
                    cursor + length,
                    "公司",
                    "在工位上摸鱼",
                    0.3,
                    0.75,
                    0.05,
                    &mates,
                );
            } else {
                let length = between(35.0, (rest as f32).min(75.0)) as u16;
                b.span(
                    cursor + length,
                    "公司",
                    pick(&["在工位上干活", "手头有活儿，赶着弄", "在改bug", "在等编译"]),
                    0.85,
                    0.3,
                    0.4,
                    &mates,
                );
            }
            if !tea_done && b.minute > 930 && chance(if hot { 0.6 } else { 0.3 }) {
                tea_done = true;
                let price = if hot { 20 } else { 17 };
                b.event(
                    5,
                    format!("点了杯奶茶，花了 {price}"),
                    0.2,
                    0.15,
                    Kind::Meal {
                        calories: 320,
                        caffeine: profile.coffee * 0.5,
                        money: -price,
                    },
                );
            }
            cursor = b.minute;
        }
        if overtime {
            b.events.push(Event {
                at: end.saturating_sub(50),
                text: "下班前被塞了个急活，得留下来弄".into(),
                valence: -0.4,
                arousal: 0.5,
                kind: Kind::Work,
            });
        }

        // 下班路上。
        b.span(
            end + 48,
            commute,
            "下班路上",
            0.6,
            0.55,
            0.1,
            &["一车厢陌生人"],
        );
        if rainy {
            b.event(20, "下班路上又被雨淋了", -0.2, 0.2, Kind::Chill);
        }

        // 晚饭，然后是自己的时间。
        let home = b.minute;
        let (dinner, money) = pick(&[
            ("回家自己煮了碗面", 8),
            ("点了外卖", 32),
            ("楼下吃了份炒饭", 18),
            ("冰箱里翻出昨晚的剩菜热了热", 0),
        ]);
        b.span(home + 45, "家", "在吃晚饭", 0.4, 0.5, 0.0, &[]);
        b.event(
            4,
            format!("{dinner}，花了 {money}"),
            0.1,
            0.05,
            Kind::Meal {
                calories: 850,
                caffeine: 0.0,
                money: -money,
            },
        );
        let bedtime = 1440 + 65 + between(0.0, 60.0) as u16 + bedtime_shift;
        evening(&mut b, profile, bedtime);
        let mut plan = b.done(bedtime, wake, weekend);
        plan.holiday = holidays::is_holiday(date);
        plan.holiday_name = holiday_name.clone();
        plan
    } else {
        // ---------- 休息日 ----------
        let wake = 600 + between(0.0, 110.0) as u16;
        b.span(wake, "家", "睡着", 1.0, 0.0, 0.0, &[]);
        b.event_at(wake, "醒了，睡到自然醒", 0.25, 0.1, Kind::Wake { hours: 0.0 });
        b.span(wake + 20, "家", "赖在床上刷手机", 0.2, 0.9, 0.0, &[]);
        let (brunch, money) = pick(&[
            ("点了个外卖早午饭", 26),
            ("下楼吃了碗牛肉面", 22),
            ("楼下买了份肠粉", 12),
        ]);
        b.span(wake + 50, "家", "在吃早午饭", 0.4, 0.6, 0.0, &[]);
        b.event(
            5,
            format!("{brunch}，花了 {money}"),
            0.2,
            0.1,
            Kind::Meal {
                calories: 700,
                caffeine: profile.coffee * 0.3,
                money: -money,
            },
        );
        if !holiday_name.is_empty() {
            let (text, valence) = pick(&[
                ("给家里打了个电话，聊了挺久", 0.3),
                ("群里在互相发祝福，他也跟着发了两句", 0.2),
                ("街上比平时热闹，出门转了一圈", 0.2),
                ("本来想睡一天，还是被消息吵醒了", 0.05),
            ]);
            b.event(
                25,
                format!("{holiday_name}，{text}"),
                *valence,
                0.15,
                Kind::Social,
            );
        }

        // 下午：出门或者宅着。
        let (doing, place, kind, valence) = pick(&[
            ("在商场闲逛", "商场", Kind::Fun, 0.15),
            ("在公园走着", "公园", Kind::Exercise { minutes: 60 }, 0.2),
            ("在家打游戏", "家", Kind::Fun, 0.2),
            ("窝在沙发上看剧", "家", Kind::Fun, 0.12),
            ("在网吧打 3A", "网吧", Kind::Fun, 0.35),
        ]);
        let length = between(150.0, 260.0) as u16;
        b.span(b.minute + length, place, doing, 0.3, 0.7, 0.05, &[]);
        b.event(20, doing.replacen("在", "", 1), *valence, 0.2, kind.clone());
        if matches!(kind, Kind::Exercise { .. }) {
            b.event(
                30,
                "走了不少路，出了一身汗",
                0.15,
                0.1,
                Kind::Exercise { minutes: 40 },
            );
        }
        if b.minute < 1080 {
            b.span(1110, "家", "回到家，瘫着", 0.2, 0.9, 0.0, &[]);
        }
        let (dinner, money) = pick(&[
            ("点了外卖", 36),
            ("跟朋友出去吃了顿火锅", 130),
            ("自己做了顿饭", 30),
            ("楼下吃了份炒饭", 18),
        ]);
        b.span(1185, "家", "在吃晚饭", 0.4, 0.5, 0.0, &[]);
        b.event(
            5,
            format!("{dinner}，花了 {money}"),
            0.15,
            0.1,
            Kind::Meal {
                calories: 900,
                caffeine: 0.0,
                money: -money,
            },
        );
        if dinner.contains("朋友")
            && let Some(event) = b.events.last_mut()
        {
            event.kind = Kind::Social;
        }
        let bedtime = 1440 + 150 + between(0.0, 90.0) as u16 + bedtime_shift;
        evening(&mut b, profile, bedtime);
        let mut plan = b.done(bedtime, wake, weekend);
        plan.holiday = holidays::is_holiday(date);
        plan.holiday_name = holiday_name;
        plan
    }
}

/// 晚饭到睡觉之间：打游戏、看剧、健身、网吧、跟朋友开黑、发呆。最后一段填到零点。
fn evening(b: &mut Builder, profile: &Profile, bedtime: u16) {
    let mut count = 0;
    while b.minute + 60 <= 1380 && count < 3 {
        let options: Vec<(&str, f32, Kind)> = vec![
            ("在打游戏", 3.0, Kind::Fun),
            ("在看剧", 2.0, Kind::Fun),
            ("躺着刷手机", 2.2, Kind::Fun),
            (
                "在健身房出一身汗",
                profile.exercise * 1.3,
                Kind::Exercise { minutes: 60 },
            ),
            ("跟朋友开黑", 1.4, Kind::Social),
            ("发呆，什么也没干", 0.5, Kind::Fun),
        ];
        let chosen = weighted(&options);
        let length = between(60.0, 150.0) as u16;
        let place = if chosen.0.contains("健身房") {
            "健身房"
        } else {
            "家"
        };
        b.span(b.minute + length, place, chosen.0, 0.3, 0.8, 0.05, &[]);
        let (text, valence, arousal): (&str, f32, f32) = match chosen.2 {
            Kind::Exercise { .. } => ("练得挺爽，一身汗", 0.3, 0.3),
            Kind::Social => ("跟朋友开黑，连麦瞎扯", 0.3, 0.3),
            _ => *pick(&[
                ("排位赢了三把", 0.4, 0.4),
                ("排位连跪，血压上来了", -0.35, 0.5),
                ("追的剧更新了，一口气看完", 0.35, 0.2),
                ("刷到个特别搞笑的视频", 0.3, 0.2),
                ("刷手机刷得有点空虚", -0.15, -0.1),
            ]),
        };
        b.event(15, text, valence, arousal, chosen.2.clone());
        count += 1;
    }
    if chance(0.22) {
        let (text, valence) = pick(&[
            ("我妈打来电话，聊了二十分钟", 0.25),
            ("我妈打电话催找对象", -0.15),
        ]);
        b.event(3, *text, *valence, 0.1, Kind::Social);
    }
    // 零点前收尾：要么还没睡，要么已经在床上刷手机。睡觉那一刻本身记一笔。
    let over = bedtime - 1440;
    if over > 0 {
        b.span(
            1440,
            "家",
            pick(&[
                "还没睡，躺着刷手机",
                "还没睡，在打游戏",
                "刚洗完澡，等头发干",
            ]),
            0.3,
            0.85,
            0.0,
            &[],
        );
        b.events.push(Event {
            at: 1440 - 1,
            text: format!("磨蹭到 {} 才睡", clock(over)),
            valence: -0.05,
            arousal: 0.0,
            kind: Kind::Sleep,
        });
    }
    let _ = profile;
}

/// 按权重抽一个。
fn weighted<'a>(items: &'a [(&'a str, f32, Kind)]) -> (&'a str, f32, Kind) {
    let total: f32 = items.iter().map(|item| item.1.max(0.0)).sum();
    let mut rest = roll() * total;
    for item in items {
        rest -= item.1.max(0.0);
        if rest <= 0.0 {
            return item.clone();
        }
    }
    items[items.len() - 1].clone()
}
