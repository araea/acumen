//! 法定节假日：日子是不是放假、叫什么名字、哪天是调休上班。
//!
//! 沙盒里的作息与「计价高峰」都要用到同一张表：放假的日子他不用上班，写日程时按
//! 休息日铺；高峰时段则整天不是高峰。表里只抄国务院办公厅公布的那一份，调休上班
//! 的周末另写一行——周末本来不是高峰，但人要去上班。
//!
//! 2026 年照《关于 2026 年部分节假日安排的通知》（2025-11-04）；
//! 2027 年照《关于 2027 年部分节假日安排的通知》（国办发明电〔2026〕10 号，2026-11-05）。

use chrono::{Datelike as _, NaiveDate};

/// 一段假期：起止日期（含两端）与名字。
struct Break {
    from: (i32, u32, u32),
    to: (i32, u32, u32),
    name: &'static str,
}

const BREAKS: &[Break] = &[
    // 2026
    break_of((2026, 1, 1), (2026, 1, 3), "元旦"),
    break_of((2026, 2, 15), (2026, 2, 23), "春节"),
    break_of((2026, 4, 4), (2026, 4, 6), "清明节"),
    break_of((2026, 5, 1), (2026, 5, 5), "劳动节"),
    break_of((2026, 6, 19), (2026, 6, 21), "端午节"),
    break_of((2026, 9, 25), (2026, 9, 27), "中秋节"),
    break_of((2026, 10, 1), (2026, 10, 7), "国庆节"),
    // 2027
    break_of((2027, 1, 1), (2027, 1, 3), "元旦"),
    break_of((2027, 2, 5), (2027, 2, 13), "春节"),
    break_of((2027, 4, 3), (2027, 4, 5), "清明节"),
    break_of((2027, 5, 1), (2027, 5, 5), "劳动节"),
    break_of((2027, 6, 9), (2027, 6, 9), "端午节"),
    break_of((2027, 9, 15), (2027, 9, 15), "中秋节"),
    break_of((2027, 10, 1), (2027, 10, 7), "国庆节"),
];

const fn break_of(from: (i32, u32, u32), to: (i32, u32, u32), name: &'static str) -> Break {
    Break { from, to, name }
}

/// 调休上班的周末：这些日子按工作日过，但不是高峰（周末本来不是）。
const MAKEUP_WORKDAYS: &[(i32, u32, u32)] = &[
    (2026, 2, 14),
    (2026, 2, 28),
    (2026, 5, 9),
    (2026, 9, 19),
    (2027, 1, 31),
    (2027, 2, 14),
    (2027, 5, 8),
    (2027, 9, 26),
    (2027, 10, 9),
];

fn stamp(day: NaiveDate) -> (i32, u32, u32) {
    (day.year(), day.month(), day.day())
}

/// 这一天放不放假、是什么假。
pub(crate) fn name(day: NaiveDate) -> Option<&'static str> {
    let today = stamp(day);
    BREAKS
        .iter()
        .find(|entry| entry.from <= today && today <= entry.to)
        .map(|entry| entry.name)
}

/// 这一天是不是法定节假日。
pub(crate) fn is_holiday(day: NaiveDate) -> bool {
    name(day).is_some()
}

/// 这一天是不是调休上班（周末但要上班）。
pub(crate) fn is_makeup_workday(day: NaiveDate) -> bool {
    MAKEUP_WORKDAYS.contains(&stamp(day))
}

/// 按「人要不要上班」判断：周末或法定节假日是休息日，调休上班的周末除外。
pub(crate) fn is_day_off(day: NaiveDate) -> bool {
    if is_makeup_workday(day) {
        return false;
    }
    is_holiday(day) || day.weekday().number_from_monday() >= 6
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_2027_spring_festival_and_makeup_days() {
        let day = |m, d| NaiveDate::from_ymd_opt(2027, m, d).unwrap();
        assert_eq!(name(day(2, 5)), Some("春节"));
        assert_eq!(name(day(2, 13)), Some("春节"));
        assert!(is_holiday(day(2, 6)));
        assert!(!is_holiday(day(2, 14)));
        assert!(is_makeup_workday(day(2, 14)));
        assert!(!is_day_off(day(2, 14)));
        assert!(is_day_off(day(2, 6)));
        assert!(is_day_off(day(10, 2)));
    }
}
