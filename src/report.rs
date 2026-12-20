//! 조회 계산: 자산, 월별 납부 현황, 기간 결산. 모두 `Book`만 보고 계산하며 DB에 쓰지 않는다.

use crate::model::*;
use crate::util::{Ym, won};
use serde::{Deserialize, Serialize};

// ───────── 자산 ─────────

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Assets {
    pub bank: i64,
    pub safebox: i64,
}

impl Assets {
    pub fn total(&self) -> i64 {
        self.bank + self.safebox
    }
}

/// 통장 잔액: 그 시점까지 마지막 거래의 거래후잔액. 거래가 없으면 첫 거래 직전 잔액 또는 설정값.
pub fn bank_at(book: &Book, account: &Account, at: &str) -> i64 {
    let mut txs = book.txs.iter().filter(|t| t.account_id == account.id);
    let first = txs.clone().next();
    match txs.rfind(|t| t.at.as_str() <= at) {
        Some(t) => t.balance_after,
        None => first.map(|f| f.balance_after - f.signed()).unwrap_or(account.opening_balance),
    }
}

/// 세이프박스 잔액: 이월 기준 시점 잔액 + 이후 이동 + 입력한 이자(그 달 말일에 반영).
pub fn safebox_at(book: &Book, account: &Account, at: &str) -> i64 {
    let opening_at = book.settings.opening_at.as_str();
    let moves: i64 = book
        .txs
        .iter()
        .filter(|t| t.account_id == account.id && t.at.as_str() > opening_at && t.at.as_str() <= at)
        .map(|t| match book.category(t.id) {
            Category::SafeboxOut => t.amount,
            Category::SafeboxIn => -t.amount,
            _ => 0,
        })
        .sum();
    let interest: i64 = book
        .lines
        .iter()
        .filter(|l| l.line_type == LineType::SafeboxInterest && l.account_id == Some(account.id))
        .filter(|l| {
            let when = interest_at(book, l);
            when.as_str() > opening_at && when.as_str() <= at
        })
        .map(|l| l.amount)
        .sum();
    account.opening_safebox + moves + interest
}

pub fn assets_at(book: &Book, at: &str) -> Assets {
    book.accounts.iter().fold(Assets::default(), |acc, a| Assets {
        bank: acc.bank + bank_at(book, a, at),
        safebox: acc.safebox + safebox_at(book, a, at),
    })
}

/// 세이프박스 이자를 반영하는 시점. 이자는 거래 일시가 없어서 월말로 보되, 결산 확정과 어긋나지 않게 조정한다.
/// - 확정 결산에 들어간 이자: 그 결산 안(마감점 이내)으로 고정 → 다음 결산에 다시 들어가지 않음
/// - 아직 안 들어간 이자인데 월말이 이미 확정된 기간 안이면: 그 결산 마감 직후로 미룸 → 다음 결산에 들어감
pub fn interest_at(book: &Book, line: &Line) -> String {
    let end = line.ym.end_at();
    if let Some(s) = book.line_locked_by(line.id) {
        return end.min(s.cutoff_at.clone());
    }
    let mut at = end;
    let mut confirmed: Vec<&SettlementRow> = book.settlements.iter().collect();
    confirmed.sort_by(|a, b| a.cutoff_at.cmp(&b.cutoff_at));
    for s in confirmed {
        if crate::util::within(&at, &s.date_from, &s.cutoff_at) {
            at = crate::util::next_second(&s.cutoff_at);
        }
    }
    at
}

// ───────── 기간 입출금 ─────────

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Flows {
    pub fee: i64,
    pub bank_interest: i64,
    pub safebox_interest: i64,
    pub other_in: i64,
    pub unknown_in: i64,
    pub expense: i64,
    pub unknown_out: i64,
}

impl Flows {
    pub fn total_in(&self) -> i64 {
        self.fee + self.bank_interest + self.safebox_interest + self.other_in + self.unknown_in
    }
    pub fn total_out(&self) -> i64 {
        self.expense + self.unknown_out
    }
    pub fn net(&self) -> i64 {
        self.total_in() - self.total_out()
    }
}

/// (from_at, to_at] 사이 실제 입출금. 세이프박스 이동·계좌이관·이체취소·제외·이월 이전은 빠진다.
pub fn flows(book: &Book, from_at: &str, to_at: &str) -> Flows {
    let mut f = Flows::default();
    for t in book.txs.iter().filter(|t| t.at.as_str() > from_at && t.at.as_str() <= to_at) {
        match book.category(t.id) {
            Category::Fee => f.fee += t.amount,
            Category::BankInterest => f.bank_interest += t.amount,
            Category::OtherIn => f.other_in += t.amount,
            Category::Expense => f.expense += t.amount,
            Category::Unknown if t.is_in => f.unknown_in += t.amount,
            Category::Unknown => f.unknown_out += t.amount,
            _ => {}
        }
    }
    f.safebox_interest = book
        .lines
        .iter()
        .filter(|l| l.line_type == LineType::SafeboxInterest)
        .filter(|l| {
            let when = interest_at(book, l);
            when.as_str() > from_at && when.as_str() <= to_at
        })
        .map(|l| l.amount)
        .sum();
    f
}

// ───────── 회비 납부 ─────────

/// 회원·월에 as_of 시점까지 납부된 금액과 마지막 납부 일시.
fn paid_as_of(book: &Book, member_id: i64, ym: Ym, as_of: &str) -> (i64, Option<String>, bool) {
    let mut sum = 0;
    let mut last: Option<String> = None;
    let mut opening = false;
    for l in book.lines.iter().filter(|l| l.line_type == LineType::Fee && l.member_id == Some(member_id) && l.ym == ym) {
        let at = book.paid_at(l);
        if at.as_str() <= as_of {
            sum += l.amount;
            opening |= l.source == Source::Opening;
            if last.as_deref().is_none_or(|x| x < at.as_str()) {
                last = Some(at);
            }
        }
    }
    (sum, last, opening)
}

/// 미납으로 판정할 마지막 달. 진행 중인 달(그 달이 안 끝났으면)은 설정에 따라 뺀다.
pub fn arrears_limit(book: &Book, as_of: &str) -> Ym {
    let now = crate::util::now_at();
    let as_of = if as_of < now.as_str() { as_of } else { now.as_str() };
    let ym = Ym::of(as_of);
    let month_done = as_of >= ym.end_at().as_str();
    if book.settings.include_current_month_in_arrears || month_done { ym } else { ym.prev() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellState {
    Paid,
    Prepaid,
    Unpaid,
    Due,
    Exempt,
    NotMember,
}

impl CellState {
    pub fn label(self) -> &'static str {
        match self {
            CellState::Paid => "완납",
            CellState::Prepaid => "선납",
            CellState::Unpaid => "미납",
            CellState::Due => "예정",
            CellState::Exempt => "면제",
            CellState::NotMember => "",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub ym: Ym,
    pub state: CellState,
    pub paid: i64,
    pub last_paid_at: Option<String>,
    pub opening: bool,
}

#[derive(Clone, Debug)]
pub struct GridRow {
    pub member_id: i64,
    pub name: String,
    pub cells: Vec<Cell>,
    pub paid_total: i64,
    pub unpaid: Vec<Ym>,
}

fn cell(book: &Book, m: &Member, ym: Ym, as_of: &str, limit: Ym) -> Cell {
    let due = book.due(m, ym);
    let (paid, last, opening) = paid_as_of(book, m.id, ym, as_of);
    let state = if due == 0 {
        if m.active_in(ym) && ym >= book.settings.fee_start { CellState::Exempt } else { CellState::NotMember }
    } else if paid >= due {
        let early = opening || last.as_deref().is_some_and(|a| a < ym.start_at().as_str());
        if early { CellState::Prepaid } else { CellState::Paid }
    } else if ym <= limit {
        CellState::Unpaid
    } else {
        CellState::Due
    };
    Cell { ym, state, paid, last_paid_at: last, opening }
}

/// 연도별 회원 × 12개월 현황(귀속월 기준, 현재 시점).
pub fn year_grid(book: &Book, year: i32) -> Vec<GridRow> {
    let as_of = "9999-12-31 23:59:59";
    let limit = arrears_limit(book, as_of);
    book.members
        .iter()
        .filter(|m| (1..=12).any(|mo| m.active_in(Ym::new(year, mo))))
        .map(|m| {
            let cells: Vec<Cell> = (1..=12).map(|mo| cell(book, m, Ym::new(year, mo), as_of, limit)).collect();
            GridRow {
                member_id: m.id,
                name: m.name.clone(),
                paid_total: cells.iter().map(|c| c.paid).sum(),
                unpaid: cells.iter().filter(|c| c.state == CellState::Unpaid).map(|c| c.ym).collect(),
                cells,
            }
        })
        .collect()
}

// ───────── 결산 ─────────

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberMonths {
    pub name: String,
    pub amounts: Vec<i64>,
    pub total: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Shift {
    pub name: String,
    pub paid_at: String,
    /// 같은 입금 건이 채운 귀속월들
    pub months: Vec<Ym>,
    pub amount: i64,
    pub why: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemovedTx {
    pub at: String,
    pub content: String,
    pub amount: i64,
    pub why: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExpenseItem {
    pub at: String,
    /// 귀속월(지출 편집에서 바꿀 수 있음)
    #[serde(default = "default_ym")]
    pub ym: Ym,
    pub kind: String,
    pub beneficiary: String,
    pub title: String,
    pub amount: i64,
}

fn default_ym() -> Ym {
    Ym::new(1970, 1)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Unpaid {
    pub name: String,
    pub months: Vec<Ym>,
    pub amount: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Carry {
    pub name: String,
    pub months: Vec<Ym>,
    pub amount: i64,
    /// (해소된 달, 납부 일시)
    pub resolved: Vec<(Ym, String)>,
    pub remaining: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settlement {
    pub year: i32,
    pub from_at: String,
    pub to_at: String,
    /// 기간 내 마지막 거래 일시 — 확정 시 마감점.
    pub cutoff_at: String,
    pub opening: i64,
    pub opening_note: String,
    pub flows: Flows,
    pub closing: i64,
    pub actual: Assets,
    pub months: Vec<Ym>,
    pub fee_table: Vec<MemberMonths>,
    pub fee_total: i64,
    pub outside_in: Vec<Shift>,
    pub excluded: Vec<Shift>,
    pub removed: Vec<RemovedTx>,
    pub expenses: Vec<ExpenseItem>,
    pub expense_table: Vec<MemberMonths>,
    pub unpaid: Vec<Unpaid>,
    pub unpaid_total: i64,
    pub unpaid_note: String,
    pub prepaid: Vec<Unpaid>,
    pub carry: Vec<Carry>,
    pub carry_source: String,
    pub link_ok: bool,
    /// 확정하면 이 결산에 묶어 잠글 정리 내역 줄
    #[serde(default, alias = "interest_line_ids")]
    pub bound_line_ids: Vec<i64>,
    pub warnings: Vec<String>,
}

impl Settlement {
    pub fn balance_ok(&self) -> bool {
        self.closing == self.actual.total()
    }
    pub fn outside_total(&self) -> i64 {
        self.outside_in.iter().map(|s| s.amount).sum()
    }
    pub fn excluded_total(&self) -> i64 {
        self.excluded.iter().map(|s| s.amount).sum()
    }
}

/// `year`보다 앞선 연도의 연말 확정 결산 중 마감점이 가장 늦은 것 — 이월 기준.
pub fn latest_year_end(book: &Book, year: i32) -> Option<&SettlementRow> {
    book.settlements
        .iter()
        .filter(|s| s.kind == SettlementKind::YearEnd && Ym::of(&s.date_to).year < year)
        .max_by(|a, b| a.cutoff_at.cmp(&b.cutoff_at))
}

/// 결산 대상 기간과 귀속월 범위.
struct Period<'a> {
    base_at: String,
    to_at: &'a str,
    from_ym: Ym,
    to_ym: Ym,
    months: Vec<Ym>,
}

impl Period<'_> {
    fn has(&self, at: &str) -> bool {
        crate::util::within(at, &self.base_at, self.to_at)
    }

    fn has_month(&self, ym: Ym) -> bool {
        self.from_ym <= ym && ym <= self.to_ym
    }

    /// 귀속월 열. 표 범위 밖이면 가장 가까운 끝 열(예: 이월 직후 12월 지출 → 1월 열).
    fn column(&self, ym: Ym) -> Option<usize> {
        let first = self.months.first()?;
        Some(self.months.iter().position(|y| *y == ym).unwrap_or(if ym < *first { 0 } else { self.months.len() - 1 }))
    }
}

/// `year` 결산, 기간 (from_at, to_at]. 첫해 시작이 이월 기준보다 앞이면 이월 기준부터.
pub fn settle(book: &Book, year: i32, from_at: &str, to_at: &str) -> Settlement {
    let mut warnings = Vec::new();
    let prev = latest_year_end(book, year);
    let (period, opening, opening_note) = opening_of(book, prev, year, from_at, to_at, &mut warnings);

    let f = flows(book, &period.base_at, to_at);
    let closing = opening + f.net();
    let actual = assets_at(book, to_at);
    let cutoff_at = book
        .txs
        .iter()
        .filter(|t| period.has(&t.at))
        .map(|t| t.at.clone())
        .next_back()
        .unwrap_or_else(|| period.base_at.clone());

    let fee = fee_section(book, &period);
    let outside: i64 = fee.outside_in.iter().map(|s| s.amount).sum();
    let excluded: i64 = fee.excluded.iter().map(|s| s.amount).sum();
    let link_ok = f.fee == fee.total - outside + excluded;
    if !link_ok {
        warnings.push("회비 입금과 회비 결산(귀속)이 맞지 않습니다 — 배분되지 않은 회비 입금이 있는지 [검토]를 확인하세요".into());
    }
    let (expenses, expense_table) = expense_section(book, &period);
    let (unpaid, prepaid, unpaid_note) = unpaid_section(book, &period);
    let (carry, carry_source) = carry_section(book, prev, to_at);
    collect_warnings(book, &period, &f, closing, &actual, &mut warnings);

    Settlement {
        year,
        to_at: to_at.to_string(),
        bound_line_ids: bound_lines(book, &period, &cutoff_at),
        removed: removed_txs(book, from_at.min(period.base_at.as_str()), to_at),
        cutoff_at,
        opening,
        opening_note,
        flows: f,
        closing,
        actual,
        fee_total: fee.total,
        fee_table: fee.table,
        outside_in: fee.outside_in,
        excluded: fee.excluded,
        expenses,
        expense_table,
        unpaid_total: unpaid.iter().map(|u| u.amount).sum(),
        unpaid,
        unpaid_note,
        prepaid,
        carry,
        carry_source,
        link_ok,
        warnings,
        months: period.months,
        from_at: period.base_at,
    }
}

/// 이월: 직전 연말 확정 결산 총액 기준, 없으면 이월 기준 시점 자산. 실제 시작 자산과 다르면 경고.
fn opening_of<'a>(
    book: &Book,
    prev: Option<&SettlementRow>,
    year: i32,
    from_at: &str,
    to_at: &'a str,
    warnings: &mut Vec<String>,
) -> (Period<'a>, i64, String) {
    let opening_at = book.settings.opening_at.as_str();
    let base_at = match prev {
        Some(p) => from_at.max(p.cutoff_at.as_str()).to_string(),
        None => from_at.max(opening_at).to_string(),
    };
    let (opening, note) = match prev {
        Some(p) => (p.closing + flows(book, &p.cutoff_at, &base_at).net(), format!("직전 연말 확정 결산 '{}' 총액 {}", p.title, won(p.closing))),
        None => (assets_at(book, opening_at).total() + flows(book, opening_at, &base_at).net(), format!("이월 기준 ({opening_at})")),
    };
    let actual_opening = assets_at(book, &base_at).total();
    if opening != actual_opening {
        warnings.push(format!(
            "이월금 {}이 실제 시작 시점 자산 {}과 {} 다릅니다 (거래 누락·세이프박스 이자 확인)",
            won(opening),
            won(actual_opening),
            won(actual_opening - opening)
        ));
    }
    let from_ym = Ym::of(&base_at).max(Ym::new(year, 1)).max(book.settings.fee_start);
    let to_ym = Ym::of(to_at).min(Ym::new(year, 12));
    let months = std::iter::successors(Some(from_ym), |y| Some(y.next())).take_while(|y| *y <= to_ym).collect();
    (Period { base_at, to_at, from_ym, to_ym, months }, opening, note)
}

struct FeeSection {
    table: Vec<MemberMonths>,
    total: i64,
    outside_in: Vec<Shift>,
    excluded: Vec<Shift>,
}

/// 회비 결산(귀속월 기준, 종료일까지 들어온 돈) + 기간 밖 수납 + 결측·제외.
fn fee_section(book: &Book, p: &Period) -> FeeSection {
    let fee_lines: Vec<(&Line, String)> = book.lines.iter().filter(|l| l.line_type == LineType::Fee).map(|l| (l, book.paid_at(l))).collect();
    let mut table = Vec::new();
    for m in &book.members {
        let amounts: Vec<i64> = p
            .months
            .iter()
            .map(|ym| {
                fee_lines
                    .iter()
                    .filter(|(l, at)| l.member_id == Some(m.id) && l.ym == *ym && at.as_str() <= p.to_at)
                    .map(|(l, _)| l.amount)
                    .sum()
            })
            .collect();
        if p.months.iter().any(|ym| m.active_in(*ym)) || amounts.iter().any(|a| *a > 0) {
            table.push(MemberMonths { name: m.name.clone(), total: amounts.iter().sum(), amounts });
        }
    }
    let mut outside_in = Vec::new();
    let mut excluded = Vec::new();
    for (l, at) in &fee_lines {
        let name = book.member_name(l.member_id);
        if p.has_month(l.ym) && at.as_str() <= p.base_at.as_str() {
            let why = if l.source == Source::Opening { "기초 납부 처리(이월 전 선납)" } else { "기간 전 선납" };
            push_shift(&mut outside_in, name, at, l.ym, l.amount, why);
        } else if !p.has_month(l.ym) && p.has(at) {
            let why = if l.ym < p.from_ym { "이전 몫(미납분) 수납" } else { "이후 몫 선납" };
            push_shift(&mut excluded, name, at, l.ym, l.amount, why);
        }
    }
    FeeSection { total: table.iter().map(|r| r.total).sum(), table, outside_in, excluded }
}

/// 결산 합계에서 빠지는 거래(이체취소·제외·계좌이관·이월 이전).
fn removed_txs(book: &Book, from_at: &str, to_at: &str) -> Vec<RemovedTx> {
    let mut removed = Vec::new();
    for t in book.txs.iter().filter(|t| crate::util::within(&t.at, from_at, to_at)) {
        let why = match book.category(t.id) {
            Category::CancelPair => "이체취소 쌍",
            Category::Excluded => "제외 처리",
            Category::AccountTransfer => "계좌이관(내부 이동)",
            Category::BeforeOpening => "이월 이전 (전 결산 포함)",
            _ => continue,
        };
        let note = book.state(t.id).map(|s| s.note.clone()).unwrap_or_default();
        removed.push(RemovedTx {
            at: t.at.clone(),
            content: t.content.clone(),
            amount: t.signed(),
            why: if note.is_empty() { why.into() } else { format!("{why} — {note}") },
        });
    }
    removed
}

/// 지출: 합계는 실제 출금일 기준(잔액과 맞아야 하므로), 회원×월 표와 상세는 귀속월 기준.
fn expense_section(book: &Book, p: &Period) -> (Vec<ExpenseItem>, Vec<MemberMonths>) {
    let mut expenses = Vec::new();
    let mut by_member: Vec<MemberMonths> =
        book.members.iter().map(|m| MemberMonths { name: m.name.clone(), amounts: vec![0; p.months.len()], total: 0 }).collect();
    for t in book.txs.iter().filter(|t| p.has(&t.at) && book.category(t.id) == Category::Expense) {
        let lines: Vec<&Line> = book.lines_of_tx(t.id).filter(|l| l.line_type == LineType::Expense).collect();
        let names: Vec<String> = lines.iter().filter_map(|l| l.member_id).map(|id| book.member_name(Some(id))).collect();
        let first = lines.first();
        expenses.push(ExpenseItem {
            at: t.at.clone(),
            ym: first.map(|l| l.ym).unwrap_or(Ym::of(&t.at)),
            kind: first.and_then(|l| l.kind).map(|k| k.label()).unwrap_or("기타").into(),
            beneficiary: match names.len() {
                0 => String::new(),
                1 => names[0].clone(),
                n => format!("회원 {n}명"),
            },
            title: first.map(|l| l.title.clone()).unwrap_or_else(|| t.content.clone()),
            amount: t.amount,
        });
        for l in &lines {
            let (Some(mid), Some(col)) = (l.member_id, p.column(l.ym)) else { continue };
            if let Some(i) = book.members.iter().position(|m| m.id == mid) {
                by_member[i].amounts[col] += l.amount;
                by_member[i].total += l.amount;
            }
        }
    }
    (expenses, by_member.into_iter().filter(|r| r.total > 0).collect())
}

/// 미납(마감 시점까지 들어온 돈 기준) · 선납.
fn unpaid_section(book: &Book, p: &Period) -> (Vec<Unpaid>, Vec<Unpaid>, String) {
    let limit = arrears_limit(book, p.to_at).min(p.to_ym);
    let mut unpaid = Vec::new();
    let mut prepaid = Vec::new();
    for m in &book.members {
        let short: Vec<(Ym, i64)> = p
            .months
            .iter()
            .copied()
            .filter(|ym| *ym <= limit)
            .map(|ym| (ym, book.due(m, ym) - paid_as_of(book, m.id, ym, p.to_at).0))
            .filter(|(_, left)| *left > 0)
            .collect();
        if !short.is_empty() {
            unpaid.push(Unpaid { name: m.name.clone(), months: short.iter().map(|x| x.0).collect(), amount: short.iter().map(|x| x.1).sum() });
        }
        let ahead: Vec<&Line> = book
            .lines
            .iter()
            .filter(|l| l.line_type == LineType::Fee && l.member_id == Some(m.id) && l.ym > p.to_ym && book.paid_at(l).as_str() <= p.to_at)
            .collect();
        if !ahead.is_empty() {
            let mut months: Vec<Ym> = ahead.iter().map(|l| l.ym).collect();
            months.sort();
            months.dedup();
            prepaid.push(Unpaid { name: m.name.clone(), months, amount: ahead.iter().map(|l| l.amount).sum() });
        }
    }
    let note = if limit < p.to_ym { format!("* 미납금에는 진행 중인 {}월분을 포함하지 않았음.", p.to_ym.month) } else { String::new() };
    (unpaid, prepaid, note)
}

/// 전년도 미납 이월: 직전 연말 확정 결산의 미납이 지금 해소됐는지.
fn carry_section(book: &Book, prev: Option<&SettlementRow>, to_at: &str) -> (Vec<Carry>, String) {
    let Some(p) = prev else { return (Vec::new(), String::new()) };
    let Ok(snap) = serde_json::from_str::<Settlement>(&p.snapshot) else { return (Vec::new(), String::new()) };
    let mut carry = Vec::new();
    for u in &snap.unpaid {
        let Some(m) = book.members.iter().find(|m| m.name == u.name) else { continue };
        let mut resolved = Vec::new();
        let mut remaining = 0;
        for ym in &u.months {
            let due = book.due(m, *ym);
            let (paid, last, _) = paid_as_of(book, m.id, *ym, to_at);
            if paid >= due {
                resolved.push((*ym, last.unwrap_or_default()));
            } else {
                remaining += due - paid;
            }
        }
        carry.push(Carry { name: u.name.clone(), months: u.months.clone(), amount: u.amount, resolved, remaining });
    }
    (carry, p.title.clone())
}

/// 확정하면 이 결산에 묶어 잠글 줄: 마감 거래까지의 거래 줄·기초 납부 + 이 결산에 들어간 세이프박스 이자.
fn bound_lines(book: &Book, p: &Period, cutoff_at: &str) -> Vec<i64> {
    book.lines
        .iter()
        .filter(|l| !book.line_settlement.contains_key(&l.id))
        .filter(|l| match l.line_type {
            LineType::SafeboxInterest => p.has(&interest_at(book, l)),
            _ => book.paid_at(l).as_str() <= cutoff_at,
        })
        .map(|l| l.id)
        .collect()
}

fn collect_warnings(book: &Book, p: &Period, f: &Flows, closing: i64, actual: &Assets, warnings: &mut Vec<String>) {
    let review = book.review_count();
    if review > 0 {
        warnings.push(format!("확인필요 거래 {review}건이 남아 있습니다"));
    }
    if f.unknown_in + f.unknown_out > 0 {
        warnings.push(format!("미분류 거래(입금 {} / 출금 {})가 결산에 포함되어 있습니다", won(f.unknown_in), won(f.unknown_out)));
    }
    let missing = missing_safebox_interest(book, &p.months, p.to_at);
    if !missing.is_empty() {
        let list: Vec<String> = missing.iter().map(|y| format!("{}월", y.month)).collect();
        warnings.push(format!("세이프박스 이자 미입력: {}", list.join(", ")));
    }
    // 확정은 마감 거래까지를 모두 잠그므로, 잠기지 않은 거래 = 확정 뒤에 올린 그 기간 거래
    let late = book.txs.iter().filter(|t| book.locked_by(&t.at).is_some() && !book.state(t.id).is_some_and(|s| s.locked)).count();
    if late > 0 {
        warnings.push(format!("확정된 결산 기간에 나중에 올린 거래 {late}건이 있습니다 — 그 결산을 확정 해제 후 다시 확정하세요"));
    }
    if closing != actual.total() {
        warnings.push(format!("계산 총액 {}과 실제 잔액 {}이 {} 다릅니다", won(closing), won(actual.total()), won(actual.total() - closing)));
    }
}

/// 같은 회원·같은 입금 건·같은 사유면 한 줄로 묶는다.
fn push_shift(list: &mut Vec<Shift>, name: String, paid_at: &str, ym: Ym, amount: i64, why: &str) {
    match list.iter_mut().find(|s| s.name == name && s.paid_at == paid_at && s.why == why) {
        Some(s) => {
            s.months.push(ym);
            s.amount += amount;
        }
        None => list.push(Shift { name, paid_at: paid_at.to_string(), months: vec![ym], amount, why: why.into() }),
    }
}

/// 세이프박스에 돈이 있었는데(월말 기준) 이자가 입력되지 않은 달. 이미 끝난 달만 본다.
pub fn missing_safebox_interest(book: &Book, months: &[Ym], to_at: &str) -> Vec<Ym> {
    let now = crate::util::now_at();
    months
        .iter()
        .copied()
        .filter(|ym| ym.end_at().as_str() <= to_at.min(now.as_str()))
        .filter(|ym| {
            book.accounts.iter().any(|a| {
                let has_interest = book
                    .lines
                    .iter()
                    .any(|l| l.line_type == LineType::SafeboxInterest && l.account_id == Some(a.id) && l.ym == *ym);
                !has_interest && safebox_at(book, a, &ym.end_at()) > 0
            })
        })
        .collect()
}

/// 계좌별 잔액이 이어지지 않는 구간(거래 누락 의심).
pub fn balance_gaps(book: &Book) -> Vec<String> {
    let mut gaps = Vec::new();
    for a in &book.accounts {
        let txs: Vec<&RawTx> = book.txs.iter().filter(|t| t.account_id == a.id).collect();
        for (from, to) in chain_gaps(&txs) {
            gaps.push(format!("{} {from} ~ {to} 사이 잔액이 이어지지 않습니다 — 이 기간 거래내역 파일을 추가로 올려주세요", a.display()));
        }
    }
    gaps
}

/// 시간순 거래에서 잔액이 끊기는 구간. 같은 초의 거래는 저장 순서가 실제 순서와 다를 수 있어서,
/// 그 안에서는 직전 잔액에 이어지는 거래를 먼저 고른다.
fn chain_gaps(txs: &[&RawTx]) -> Vec<(String, String)> {
    let mut gaps = Vec::new();
    let mut prev: Option<&RawTx> = None;
    let mut i = 0;
    while i < txs.len() {
        let end = txs[i..].iter().position(|t| t.at != txs[i].at).map_or(txs.len(), |k| i + k);
        let mut same_second: Vec<&RawTx> = txs[i..end].to_vec();
        while !same_second.is_empty() {
            let next = prev.and_then(|p| same_second.iter().position(|t| p.balance_after + t.signed() == t.balance_after));
            let picked = same_second.remove(next.unwrap_or(0));
            if let (Some(p), None) = (prev, next) {
                gaps.push((p.at.clone(), picked.at.clone()));
            }
            prev = Some(picked);
        }
        i = end;
    }
    gaps
}

// ───────── 텍스트 ─────────

/// 기존 결산 txt 양식.
pub fn settlement_text(s: &Settlement, title: &str, remarks: &str) -> String {
    let mut out = String::new();
    let from_day = s.from_at.get(..10).unwrap_or(&s.from_at);
    let to_day = s.to_at.get(..10).unwrap_or(&s.to_at);
    out.push_str(&format!("{title} ({from_day} ~ {to_day})\n\n"));
    out.push_str(&format!("이월금:\n\t\\ {}\n\n", won(s.opening)));
    out.push_str(&format!(
        "총 입금:\n\t\\ {}\n\t(회비 {} / 통장 이자 {} / 세이프박스 이자 {}",
        won(s.flows.total_in()),
        won(s.flows.fee),
        won(s.flows.bank_interest),
        won(s.flows.safebox_interest)
    ));
    if s.flows.other_in > 0 {
        out.push_str(&format!(" / 기타 {}", won(s.flows.other_in)));
    }
    out.push_str(")\n\n");
    out.push_str(&format!("총 지출:\n\t\\ {}\n", won(s.flows.total_out())));
    for e in &s.expenses {
        out.push_str(&format!("\t- {} {}\t\\ {}\n", &e.at[..10], e.title, won(e.amount)));
    }
    out.push_str("\n미납금:\n");
    if s.unpaid.is_empty() {
        out.push_str("\t없음\n");
    }
    for u in &s.unpaid {
        out.push_str(&format!("\t{}: \\ {}({}개월)\n", u.name, won(u.amount), u.months.len()));
    }
    if !s.unpaid_note.is_empty() {
        out.push_str(&format!("\n\t{}\n", s.unpaid_note));
    }
    out.push_str(&format!("\n총 액:\n\t\\ {}\n", won(s.closing)));
    if !remarks.trim().is_empty() {
        out.push_str("\n비고:\n");
        for line in remarks.lines() {
            out.push_str(&format!("\t{line}\n"));
        }
    }
    out
}
