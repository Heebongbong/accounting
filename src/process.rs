//! 선처리: 통합 거래내역 → 거래 분류(tx_state) + 정리 내역(ledger_line).
//!
//! 사용자가 고정한 값(잠김)은 건드리지 않고, 나머지는 매번 처음부터 다시 만든다.

use crate::db;
use crate::model::*;
use crate::util::Ym;
use regex::Regex;
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// 회비 자동 배분이 미래로 이어 채울 수 있는 최대 개월 수.
const MAX_PREPAY_MONTHS: i32 = 240;
/// 이체 취소로 보는 출금~취소입금 최대 간격(초).
const CANCEL_WINDOW_SECS: i64 = 30 * 60;
/// 계좌 이관으로 보는 출금~입금 최대 간격(초).
const TRANSFER_WINDOW_SECS: i64 = 3 * 24 * 3600;

pub fn run(conn: &mut Connection) -> rusqlite::Result<()> {
    let book = db::load_book(conn)?;
    let mut states = classify(&book);
    pair_cancels(&book, &mut states);
    pair_transfers(&book, &mut states);
    let lines = build_lines(&book, &mut states);

    let tx = conn.transaction()?;
    tx.execute("DELETE FROM tx_state", [])?;
    for s in states.values() {
        db::upsert_state(&tx, s)?;
    }
    tx.execute("DELETE FROM ledger_line WHERE locked = 0", [])?;
    for l in &lines {
        db::insert_line(&tx, l)?;
    }
    tx.commit()
}

// ───────── 회원 매칭 ─────────

/// 입금자명/지출 내용에서 회원 찾기. ① 이름·공통 처리 이름 일치 ② 그 이름으로 시작 ③ 포함. 후보가 둘 이상이면 None.
pub fn match_member(members: &[Member], text: &str) -> Option<i64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let pick = |pred: &dyn Fn(&str) -> bool| -> Option<Option<i64>> {
        let ids: HashSet<i64> = members.iter().filter(|m| m.names().any(pred)).map(|m| m.id).collect();
        match ids.len() {
            0 => None,
            1 => Some(ids.into_iter().next()),
            _ => Some(None), // 애매함 → 매칭 안 함
        }
    };
    pick(&|n| n == text)
        .or_else(|| pick(&|n| text.starts_with(n)))
        .or_else(|| pick(&|n| text.contains(n)))
        .flatten()
}

// ───────── 분류 ─────────

fn classify(book: &Book) -> HashMap<i64, TxState> {
    let mut out = HashMap::new();
    for t in &book.txs {
        if let Some(prev) = book.states.get(&t.id).filter(|s| s.locked) {
            out.insert(t.id, prev.clone());
            continue;
        }
        let mut s = TxState {
            tx_id: t.id,
            category: Category::Unknown,
            member_id: None,
            status: Status::Auto,
            reason: None,
            paired_tx_id: None,
            locked: false,
            note: String::new(),
        };
        s.category = if t.at <= book.settings.opening_at {
            Category::BeforeOpening
        } else if t.tx_type == "예금이자" {
            Category::BankInterest
        } else if t.content == "세이프박스" {
            if t.is_in { Category::SafeboxIn } else { Category::SafeboxOut }
        } else if t.is_in && t.content.contains("취소") {
            // 이체 취소로 돌아온 돈: 원래 출금과 짝지어지면 이체취소(pair_cancels), 짝이 없으면 확인필요로 남긴다
            s.reason = Some(Reason::Unknown);
            Category::Unknown
        } else if t.is_in {
            match match_member(&book.members, &t.content) {
                Some(id) => {
                    s.member_id = Some(id);
                    Category::Fee
                }
                None => {
                    s.reason = Some(Reason::NoMember);
                    Category::Unknown
                }
            }
        } else {
            Category::Expense
        };
        if s.category == Category::Unknown {
            s.status = Status::Review;
        }
        out.insert(t.id, s);
    }
    out
}

fn secs_between(a: &str, b: &str) -> i64 {
    let p = |s: &str| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok();
    match (p(a), p(b)) {
        (Some(a), Some(b)) => (b - a).num_seconds().abs(),
        _ => i64::MAX,
    }
}

fn set_pair(states: &mut HashMap<i64, TxState>, a: i64, b: i64, category: Category) {
    for (id, other) in [(a, b), (b, a)] {
        if let Some(s) = states.get_mut(&id) {
            s.category = category;
            s.member_id = None;
            s.paired_tx_id = Some(other);
            s.status = Status::Auto;
            s.reason = None;
        }
    }
}

fn is_free(states: &HashMap<i64, TxState>, id: i64) -> bool {
    states.get(&id).is_some_and(|s| !s.locked && s.paired_tx_id.is_none() && s.category != Category::BeforeOpening)
}

/// 출금 직후 같은 금액의 "…취소" 입금 → 둘 다 이체취소(결산 제외).
fn pair_cancels(book: &Book, states: &mut HashMap<i64, TxState>) {
    for refund in book.txs.iter().filter(|t| t.is_in && t.content.contains("취소")) {
        if !is_free(states, refund.id) {
            continue;
        }
        let original = book.txs.iter().rev().find(|o| {
            !o.is_in
                && o.account_id == refund.account_id
                && o.amount == refund.amount
                && o.at <= refund.at
                && secs_between(&o.at, &refund.at) <= CANCEL_WINDOW_SECS
                && is_free(states, o.id)
        });
        if let Some(o) = original {
            set_pair(states, o.id, refund.id, Category::CancelPair);
        }
    }
}

/// 다른 계좌 예금주 이름으로 들어온 입금 ↔ 그 계좌의 같은 금액 출금 → 계좌이관(내부 이동).
fn pair_transfers(book: &Book, states: &mut HashMap<i64, TxState>) {
    if book.accounts.len() < 2 {
        return;
    }
    for inflow in book.txs.iter().filter(|t| t.is_in) {
        let from_account = book.accounts.iter().find(|a| a.id != inflow.account_id && !a.holder.is_empty() && inflow.content == a.holder);
        let Some(from_account) = from_account else { continue };
        if !is_free(states, inflow.id) {
            continue;
        }
        let outflow = book.txs.iter().find(|o| {
            !o.is_in
                && o.account_id == from_account.id
                && o.amount == inflow.amount
                && secs_between(&o.at, &inflow.at) <= TRANSFER_WINDOW_SECS
                && is_free(states, o.id)
        });
        if let Some(o) = outflow {
            set_pair(states, o.id, inflow.id, Category::AccountTransfer);
        }
    }
}

// ───────── 정리 내역 만들기 ─────────

fn build_lines(book: &Book, states: &mut HashMap<i64, TxState>) -> Vec<Line> {
    // 잠긴 줄이 있는 거래는 줄을 새로 만들지 않는다.
    let locked_txs: HashSet<i64> = book.lines.iter().filter(|l| l.locked).filter_map(|l| l.tx_id).collect();
    let mut lines = Vec::new();

    allocate_fees(book, states, &locked_txs, &mut lines);

    for t in &book.txs {
        if locked_txs.contains(&t.id) {
            continue;
        }
        let Some(s) = states.get(&t.id) else { continue };
        let base = Line {
            id: 0,
            tx_id: Some(t.id),
            account_id: Some(t.account_id),
            line_type: LineType::OtherIn,
            member_id: None,
            ym: Ym::of(&t.at),
            amount: t.amount,
            kind: None,
            title: String::new(),
            source: Source::Auto,
            locked: false,
        };
        match s.category {
            Category::BankInterest => lines.push(Line { line_type: LineType::BankInterest, title: "통장 이자".into(), ..base }),
            Category::OtherIn => lines.push(Line { title: t.content.clone(), ..base }),
            Category::Expense => lines.extend(expense_lines(book, t, base)),
            _ => {}
        }
    }
    lines
}

/// 지출 기본값: 키워드로 분류, 메모(없으면 내용)를 사유로, 생일은 활동 회원 균등, 그 외는 이름이 보이는 회원 1명.
fn expense_lines(book: &Book, t: &RawTx, base: Line) -> Vec<Line> {
    let text = format!("{} {}", t.content, t.memo);
    let kind = guess_expense_kind(&text);
    let title = if t.memo.trim().is_empty() { t.content.clone() } else { t.memo.clone() };
    let base = Line { line_type: LineType::Expense, kind: Some(kind), title, ..base };

    let ym = Ym::of(&t.at);
    if kind == ExpenseKind::Birthday {
        let active: Vec<i64> = book.members.iter().filter(|m| m.active_in(ym)).map(|m| m.id).collect();
        if !active.is_empty() {
            return split_evenly(t.amount, &active)
                .into_iter()
                .map(|(member_id, amount)| Line { member_id: Some(member_id), amount, ..base.clone() })
                .collect();
        }
    }
    let member_id = match_member(&book.members, &t.content).or_else(|| match_member(&book.members, &t.memo));
    vec![Line { member_id, ..base }]
}

/// 금액을 균등 분배(나머지는 앞사람부터 1원씩).
pub fn split_evenly(amount: i64, ids: &[i64]) -> Vec<(i64, i64)> {
    let n = ids.len() as i64;
    let (each, rest) = (amount / n, amount % n);
    ids.iter().enumerate().map(|(i, &id)| (id, each + i64::from((i as i64) < rest))).collect()
}

pub fn guess_expense_kind(text: &str) -> ExpenseKind {
    const RULES: &[(&str, ExpenseKind)] = &[
        ("화환", ExpenseKind::Gift),
        ("선물", ExpenseKind::Gift),
        ("생일", ExpenseKind::Birthday),
        ("결혼", ExpenseKind::Wedding),
        ("돌", ExpenseKind::FirstBirthday),
        ("출산", ExpenseKind::Birth),
        ("조의", ExpenseKind::Condolence),
        ("부친상", ExpenseKind::Condolence),
        ("모친상", ExpenseKind::Condolence),
        ("경조사", ExpenseKind::Condolence),
        ("분배", ExpenseKind::Distribution),
        ("배분", ExpenseKind::Distribution),
    ];
    // "생일선물"은 생일로 본다.
    if text.contains("생일") {
        return ExpenseKind::Birthday;
    }
    // "돌려줌·돌려받음"은 돌(첫돌)이 아니다.
    let text = text.replace("돌려", "");
    RULES.iter().find(|(k, _)| text.contains(k)).map(|(_, v)| *v).unwrap_or(ExpenseKind::Etc)
}

/// 회비 자동 배분: 회원별로 가장 오래된 미납 달부터 월회비만큼 채우고, 남으면 다음 달(선납)로.
fn allocate_fees(book: &Book, states: &mut HashMap<i64, TxState>, locked_txs: &HashSet<i64>, lines: &mut Vec<Line>) {
    // 잠긴 회비 줄(수동·기초·확정)이 먼저 채운 금액
    let mut paid: HashMap<(i64, Ym), i64> = HashMap::new();
    for l in book.lines.iter().filter(|l| l.locked && l.line_type == LineType::Fee) {
        if let Some(m) = l.member_id {
            *paid.entry((m, l.ym)).or_default() += l.amount;
        }
    }

    for t in &book.txs {
        let Some(s) = states.get(&t.id) else { continue };
        if s.category != Category::Fee || locked_txs.contains(&t.id) {
            continue;
        }
        let Some(member) = s.member_id.and_then(|id| book.member(id)) else { continue };

        let mut remain = t.amount;
        let mut ym = book.settings.fee_start.max(member.join_ym);
        let last = book.settings.fee_start.add(MAX_PREPAY_MONTHS);
        let mut allocated = Vec::new();
        while remain > 0 && ym <= last {
            let left = book.due(member, ym) - paid.get(&(member.id, ym)).copied().unwrap_or(0);
            if left > 0 {
                let take = left.min(remain);
                *paid.entry((member.id, ym)).or_default() += take;
                remain -= take;
                allocated.push(ym);
                lines.push(Line {
                    id: 0,
                    tx_id: Some(t.id),
                    account_id: Some(t.account_id),
                    line_type: LineType::Fee,
                    member_id: Some(member.id),
                    ym,
                    amount: take,
                    kind: None,
                    title: "회비".into(),
                    source: Source::Auto,
                    locked: false,
                });
            }
            ym = ym.next();
        }

        let s = states.get_mut(&t.id).expect("state exists");
        if s.locked {
            continue;
        }
        let tx_year = Ym::of(&t.at).year;
        let fee = book.policy_amount(Ym::of(&t.at)).max(book.policy_amount(book.settings.fee_start));
        s.reason = if remain > 0 {
            Some(Reason::Unallocated)
        } else if parse_memo_months(&t.memo, &t.at).is_some() {
            Some(Reason::MemoSuggest)
        } else if fee > 0 && t.amount % fee != 0 {
            Some(Reason::OddAmount)
        } else if allocated.iter().any(|y| y.year != tx_year) {
            Some(Reason::YearBoundary)
        } else {
            None
        };
        s.status = if s.reason.is_some() { Status::Review } else { Status::Auto };
    }
}

// ───────── 메모 해석 ─────────

static RANGE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{1,2})\s*[-~]\s*(\d{1,2})\s*월").unwrap());
static YEAR_ALL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{2})년\s*(1년치|전체|일년)").unwrap());
static YEAR_MONTH_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{2})년\s*(\d{1,2})월").unwrap());
static LIST_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{1,2}(?:\s*,\s*\d{1,2})+)").unwrap());
static ONE_MONTH_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{1,2})\s*월\s*분").unwrap());

/// 메모의 월 표기 → 귀속월 제안. 연도가 없으면 거래연도, 단 1~2월 거래의 거래월 이후 달은 전년도로 본다.
pub fn parse_memo_months(memo: &str, tx_at: &str) -> Option<Vec<Ym>> {
    let tx = Ym::of(tx_at);
    let year_for = |m: u32| if tx.month <= 2 && m > tx.month { tx.year - 1 } else { tx.year };
    let valid = |m: u32| (1..=12).contains(&m);

    if let Some(c) = YEAR_ALL_RE.captures(memo) {
        let y = 2000 + c[1].parse::<i32>().ok()?;
        return Some((1..=12).map(|m| Ym::new(y, m)).collect());
    }
    if let Some(c) = YEAR_MONTH_RE.captures(memo) {
        let (y, m) = (2000 + c[1].parse::<i32>().ok()?, c[2].parse::<u32>().ok()?);
        return valid(m).then(|| vec![Ym::new(y, m)]);
    }
    if let Some(c) = RANGE_RE.captures(memo) {
        let (a, b) = (c[1].parse::<u32>().ok()?, c[2].parse::<u32>().ok()?);
        return (valid(a) && valid(b) && a <= b).then(|| (a..=b).map(|m| Ym::new(tx.year, m)).collect());
    }
    if let Some(c) = LIST_RE.captures(memo) {
        let months: Vec<u32> = c[1].split(',').filter_map(|s| s.trim().parse().ok()).collect();
        return months.iter().all(|&m| valid(m)).then(|| months.iter().map(|&m| Ym::new(year_for(m), m)).collect());
    }
    if let Some(c) = ONE_MONTH_RE.captures(memo) {
        let m = c[1].parse::<u32>().ok()?;
        return valid(m).then(|| vec![Ym::new(year_for(m), m)]);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(id: i64, name: &str, alias: &str) -> Member {
        Member {
            id,
            name: name.into(),
            alias1: alias.into(),
            alias2: String::new(),
            join_ym: Ym::new(2019, 1),
            leave_ym: None,
            sort_order: 0,
            note: String::new(),
        }
    }

    #[test]
    fn member_matching() {
        let ms = vec![member(1, "홍길동", ""), member(2, "김영희", "김옥순"), member(3, "이철수", "")];
        assert_eq!(match_member(&ms, "홍길동"), Some(1));
        assert_eq!(match_member(&ms, "홍길동3개월분"), Some(1));
        assert_eq!(match_member(&ms, "김옥순"), Some(2));
        assert_eq!(match_member(&ms, "간편이체취소(홍길동)"), Some(1));
        assert_eq!(match_member(&ms, "세이프박스"), None);
    }

    #[test]
    fn memo_months() {
        let ym = |y, m| Ym::new(y, m);
        assert_eq!(parse_memo_months("미납 3개월분 9,11,12", "2025-12-18 09:35:42"), Some(vec![ym(2025, 9), ym(2025, 11), ym(2025, 12)]));
        assert_eq!(parse_memo_months("1-7월분 납부", "2026-07-06 16:04:15"), Some((1..=7).map(|m| ym(2026, m)).collect()));
        assert_eq!(parse_memo_months("박민지 26년 1년치회비", "2026-01-22 12:38:11").map(|v| v.len()), Some(12));
        assert_eq!(parse_memo_months("26년1월분", "2025-11-17 10:00:51"), Some(vec![ym(2026, 1)]));
        assert_eq!(parse_memo_months("12월분", "2026-01-05 10:00:00"), Some(vec![ym(2025, 12)]));
        assert_eq!(parse_memo_months("10,11월분", "2025-10-08 20:02:56"), Some(vec![ym(2025, 10), ym(2025, 11)]));
        assert_eq!(parse_memo_months("길동 둘째돌 재송금", "2026-01-12 12:59:41"), None);
    }

    #[test]
    fn expense_kinds() {
        assert_eq!(guess_expense_kind("2026 생일선물 10인"), ExpenseKind::Birthday);
        assert_eq!(guess_expense_kind("최성호결혼화환"), ExpenseKind::Gift);
        assert_eq!(guess_expense_kind("최성호결혼"), ExpenseKind::Wedding);
        assert_eq!(guess_expense_kind("홍길동 길동 둘째돌 재송금"), ExpenseKind::FirstBirthday);
        assert_eq!(guess_expense_kind("회비 돌려줌"), ExpenseKind::Etc);
    }

    /// 원래 출금이 없는 "…취소" 입금은 회비로 배분하지 않고 확인필요로 남긴다.
    #[test]
    fn unpaired_cancel_refund_needs_review() {
        let mut conn = crate::db::open_memory().unwrap();
        crate::db::save_member(&conn, &member(0, "홍길동", "")).unwrap();
        crate::db::add_policy(&conn, Ym::new(2026, 1), None, 20_000, "").unwrap();
        let row = |at: &str, is_in: bool, amount: i64, balance: i64, content: &str| crate::importer::ParsedRow {
            at: at.into(),
            is_in,
            amount,
            balance_after: balance,
            tx_type: "간편이체".into(),
            content: content.into(),
            memo: String::new(),
        };
        let file = crate::importer::ParsedFile {
            account_no: "****-**-***0001".into(),
            holder: String::new(),
            period_from: String::new(),
            period_to: String::new(),
            rows: vec![row("2026-01-12 12:58:27", true, 100_000, 140_000, "간편이체취소(홍길동)")],
        };
        crate::importer::store(&mut conn, "t.xlsx", &file).unwrap();
        run(&mut conn).unwrap();
        let book = crate::db::load_book(&conn).unwrap();
        let s = book.states.values().next().unwrap();
        assert_eq!((s.category, s.status), (Category::Unknown, Status::Review));
        assert!(book.lines.is_empty(), "회비로 배분하지 않음");

        // 원래 출금이 있으면 이체취소 쌍
        let file = crate::importer::ParsedFile {
            rows: vec![row("2026-01-12 12:58:19", false, 100_000, 40_000, "간편이체(홍길동)")],
            ..file
        };
        crate::importer::store(&mut conn, "t2.xlsx", &file).unwrap();
        run(&mut conn).unwrap();
        let book = crate::db::load_book(&conn).unwrap();
        assert!(book.states.values().all(|s| s.category == Category::CancelPair));
    }

    #[test]
    fn even_split() {
        assert_eq!(split_evenly(550_000, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]).iter().map(|x| x.1).sum::<i64>(), 550_000);
        assert_eq!(split_evenly(10, &[1, 2, 3]), vec![(1, 4), (2, 3), (3, 3)]);
    }
}

