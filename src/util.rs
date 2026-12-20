//! 금액·연월·일시 문자열 공통 처리.
//!
//! 일시는 DB와 동일하게 `"yyyy-MM-dd HH:mm:ss"` 문자열로 다룬다(사전순 = 시간순).

use std::fmt;

/// 연월(귀속월 등). 정렬 = 시간순.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub struct Ym {
    pub year: i32,
    pub month: u32,
}

impl Ym {
    pub fn new(year: i32, month: u32) -> Self {
        Ym { year, month }
    }

    /// `"2026-01"` 또는 `"2026-01-05 ..."` 처럼 앞 7자리가 연월인 문자열.
    pub fn parse(s: &str) -> Option<Ym> {
        let s = s.trim();
        let year: i32 = s.get(0..4)?.parse().ok()?;
        let month: u32 = s.get(5..7)?.parse().ok()?;
        (1..=12).contains(&month).then_some(Ym { year, month })
    }

    /// 일시 문자열의 연월.
    pub fn of(at: &str) -> Ym {
        Ym::parse(at).unwrap_or(Ym::new(1970, 1))
    }

    pub fn next(self) -> Ym {
        self.add(1)
    }

    pub fn prev(self) -> Ym {
        self.add(-1)
    }

    pub fn add(self, months: i32) -> Ym {
        let idx = self.year * 12 + self.month as i32 - 1 + months;
        Ym { year: idx.div_euclid(12), month: idx.rem_euclid(12) as u32 + 1 }
    }

    /// 그 달 1일 0시.
    pub fn start_at(self) -> String {
        format!("{self}-01 00:00:00")
    }

    /// 그 달 마지막 날 23:59:59 (세이프박스 이자 반영 시점).
    pub fn end_at(self) -> String {
        let next = self.next();
        let last = chrono::NaiveDate::from_ymd_opt(next.year, next.month, 1)
            .and_then(|d| d.pred_opt())
            .map(|d| d.format("%d").to_string())
            .unwrap_or_else(|| "28".into());
        format!("{self}-{last} 23:59:59")
    }
}

impl fmt::Display for Ym {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.year, self.month)
    }
}

/// 연월 목록 표시: 연속이면 "2026-01 ~ 2026-12 (12개월)", 아니면 쉼표로.
pub fn ym_list(months: &[Ym]) -> String {
    let consecutive = months.windows(2).all(|w| w[1] == w[0].next());
    match months {
        [first, .., last] if consecutive && months.len() > 2 => format!("{first} ~ {last} ({}개월)", months.len()),
        _ => months.iter().map(|y| y.to_string()).collect::<Vec<_>>().join(", "),
    }
}

/// 1234567 → "1,234,567"
pub fn won(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// "20,000" / "-123,456" / "  " → 숫자
pub fn parse_won(s: &str) -> Option<i64> {
    let cleaned: String = s.chars().filter(|c| c.is_ascii_digit() || *c == '-').collect();
    cleaned.parse().ok()
}

/// 일시가 기간 (from, to] 안인지. 결산 기간은 시작 시각을 빼고 끝 시각을 넣는다.
pub fn within(at: &str, from: &str, to: &str) -> bool {
    at > from && at <= to
}

/// 일시 문자열 1초 뒤.
pub fn next_second(at: &str) -> String {
    chrono::NaiveDateTime::parse_from_str(at, "%Y-%m-%d %H:%M:%S")
        .map(|d| (d + chrono::Duration::seconds(1)).format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|_| at.to_string())
}

pub fn now_at() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// 사용자가 입력한 날짜/일시를 `"yyyy-MM-dd HH:mm:ss"`로. 날짜만 있으면 `end_of_day`에 따라 0시 또는 23:59:59.
pub fn normalize_at(s: &str, end_of_day: bool) -> Option<String> {
    let s = s.trim().replace('.', "-");
    if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M:%S") {
        return Some(dt.format("%Y-%m-%d %H:%M:%S").to_string());
    }
    let d = chrono::NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok()?;
    Some(format!("{} {}", d.format("%Y-%m-%d"), if end_of_day { "23:59:59" } else { "00:00:00" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ym_arithmetic() {
        assert_eq!(Ym::new(2025, 12).next(), Ym::new(2026, 1));
        assert_eq!(Ym::new(2026, 1).prev(), Ym::new(2025, 12));
        assert_eq!(Ym::new(2026, 2).end_at(), "2026-02-28 23:59:59");
        assert_eq!(Ym::parse("2026-07-06 13:55:29"), Some(Ym::new(2026, 7)));
    }

    #[test]
    fn won_format() {
        assert_eq!(won(1234567), "1,234,567");
        assert_eq!(won(-123456), "-123,456");
        assert_eq!(won(0), "0");
        assert_eq!(parse_won("-123,456"), Some(-123456));
    }
}
