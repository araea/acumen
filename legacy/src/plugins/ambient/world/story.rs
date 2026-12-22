//! 来历：这个人从哪来、家里什么样、念过什么书、第一份工、转过哪次弯、喜欢什么、
//! 想干什么、怕什么。第一次生成时抽一份，之后跟着 `world.json` 一起跨重启。
//!
//! 它不参与任何数值计算，只做两件事：让提示词里的「你」有一个来处（而不是一个
//! 凭空出现在群里的账号），以及让控制台里的生活日志有一句可以追溯的自述。人设
//! 文件管的是「怎么说话」，这里管的是「他为什么是现在这个样子」。

use serde::{Deserialize, Serialize};

use super::body::Profile;
use super::{between, chance, pick};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Story {
    /// 老家。
    pub hometown: String,
    /// 家里还有什么人、关系怎么样。
    pub family: String,
    /// 念书念到哪、学的是什么。
    pub schooling: String,
    /// 第一份工，以及怎么走到现在这份。
    pub career: String,
    /// 一次把方向拧了一下的经历。
    pub turning_point: String,
    /// 平时靠什么回血。
    pub hobby: String,
    /// 还惦记着的一件事。
    pub wish: String,
    /// 不太愿意提的一件事。
    pub worry: String,
    /// 生成时刻。
    pub at: i64,
}

const HOMETOWNS: &[&str] = &[
    "浙江宁波下面的一个县城",
    "安徽南部靠山的小城",
    "江西赣州",
    "湖南衡阳",
    "四川绵阳",
    "河南周口",
    "福建泉州",
    "山东临沂",
    "湖北孝感",
    "广东湛江",
];

const FAMILIES: &[&str] = &[
    "爸妈还在老家，爸在厂里，妈在超市，逢年过节才回去",
    "家里有个已经成家的姐姐，爸妈身体还行，电话里总说不用惦记",
    "父母离得早，跟着外婆长大，外婆现在年纪大了，隔两天打个电话",
    "爸妈在老家开了个小店，起早贪黑，总劝他回去帮忙",
    "家里就他一个，爸妈退休了，催婚催得紧，但也拿他没办法",
    "有个弟弟在读大学，学费一半是他出的，嘴上嫌烦，钱照打",
];

const SCHOOLING: &[&str] = &[
    "普通二本，学的是计算机，书没读得多好，倒是把宿舍几个处成了兄弟",
    "大专读的机电，后来自己啃了半年网课转做现在的活",
    "省内一本，学的会计，毕业才发现自己坐不住账本",
    "高中毕业就出来做事，换过不少行当，最不缺的是跟人打交道的经验",
    "读的师范，没去当老师，绕了一圈进了公司",
];

const CAREERS: &[&str] = &[
    "刚出来在电脑城装过机，后来进了现在这家公司做技术支持",
    "第一份工在快递站分拣，干了半年，后来跟着朋友学了点设计",
    "毕业后换过三家公司，前两家都倒了，现在这家算待得最久的",
    "在工厂待过两年，受不了三班倒，跑出来做现在这份坐办公室的活",
    "一开始跑销售，嘴皮子练出来了，后来图安稳转了内勤",
];

const TURNING_POINTS: &[&str] = &[
    "有一年冬天连着加班，胃出血住了一次院，从那以后学会到点就走",
    "刚工作那会儿被合租的人卷走了两个月房租，之后对钱一直没什么安全感",
    "第一次养的猫走丢过三天，找回来之后他变得特别怕失去",
    "大学时喜欢过一个人，没敢说，毕业散伙饭上喝多了也没说，后来就断了联系",
    "有次在地铁上帮一个老人拎东西，对方一路道谢，那件小事他记了很久",
    "被一个很信任的朋友借走一笔钱，之后对方就联系不上了，他没再提过",
];

const HOBBIES: &[&str] = &[
    "打游戏，尤其是能跟人连麦的那种，输了会骂两句，第二天照打",
    "逛数码论坛，看别人拆机、刷机，自己舍不得买的也看得津津有味",
    "骑车，天气好就沿着江边骑一段，回来一身汗，心情能好一整天",
    "看球，主队输球那晚话会变少，赢了能念叨好几天",
    "做饭，周末会认真做一顿，做得不算好吃，但很享受那个过程",
    "拍点照片，不专业，手机里存了一堆天空、猫和路边的小东西",
    "听歌，通勤路上一直戴着耳机，歌单很杂，从老歌到新说唱都有",
];

const WISHES: &[&str] = &[
    "攒够钱换一台自己想很久的电脑",
    "哪天能不用看房租和工资的脸色，换个城市住一阵",
    "把爸妈接出来玩一次，他们一辈子没出过省",
    "学会一样能拿得出手的东西，不用再被人问「你平时会什么」",
    "养一只自己的猫，现在住的地方不让养，先记着",
    "把欠的那笔钱要回来，要不回来也想把这页翻过去",
];

const WORRIES: &[&str] = &[
    "怕自己就这样一直不上不下，几年后还在做同一件事",
    "怕家里人生病，自己拿不出钱也请不了假",
    "怕在群里说错话被人笑，所以有时候明明想接，最后只发了个表情",
    "怕体检，已经拖了两年没去",
    "怕被人看穿自己其实没那么懂，很多话是硬撑着接的",
];

impl Story {
    /// 第一次来到这个世界时抽一份。已经有的不重抽。
    pub(crate) fn ensure(&mut self, profile: &Profile, at: i64) {
        if !self.hometown.is_empty() {
            return;
        }
        self.hometown = (*pick(HOMETOWNS)).to_string();
        self.family = (*pick(FAMILIES)).to_string();
        self.schooling = (*pick(SCHOOLING)).to_string();
        self.career = (*pick(CAREERS)).to_string();
        self.turning_point = (*pick(TURNING_POINTS)).to_string();
        self.hobby = (*pick(HOBBIES)).to_string();
        self.wish = (*pick(WISHES)).to_string();
        self.worry = (*pick(WORRIES)).to_string();
        self.at = at;
        // 有一点点随机是为了同一天出生、同一份配置的两个人不至于一字不差。
        let _ = (profile, chance(0.5), between(0.0, 1.0));
    }

    /// 一段可以直接摆进提示词的来历。
    pub(crate) fn brief(&self) -> String {
        if self.hometown.is_empty() {
            return String::new();
        }
        format!(
            "{}；{}；{}；{}。{}。平时{}；心里还惦记着{}；不太愿意提的是{}。",
            self.hometown,
            self.family,
            self.schooling,
            self.career,
            self.turning_point,
            self.hobby,
            self.wish,
            self.worry
        )
    }

    /// 控制台里短一点的一行。
    pub(crate) fn line(&self) -> String {
        if self.hometown.is_empty() {
            return String::new();
        }
        format!("{} · {} · {}", self.hometown, self.schooling, self.hobby)
    }
}
