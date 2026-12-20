//! 도메인 타입. DB 문자열 값과의 변환을 함께 둔다.

use crate::util::Ym;
use std::collections::HashMap;

macro_rules! str_enum {
    ($name:ident { $($variant:ident = $db:literal / $label:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
        pub enum $name { $($variant),+ }

        #[allow(dead_code)] // 열거형마다 쓰는 메서드가 달라서 일부는 안 쓰인다
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn db(self) -> &'static str {
                match self { $($name::$variant => $db),+ }
            }

            pub fn label(self) -> &'static str {
                match self { $($name::$variant => $label),+ }
            }

            pub fn from_db(s: &str) -> Option<Self> {
                match s { $($db => Some($name::$variant),)+ _ => None }
            }
        }
    };
}

str_enum!(Category {
    BeforeOpening = "BEFORE_OPENING" / "이월 이전",
    Fee = "FEE" / "회비",
    BankInterest = "BANK_INTEREST" / "통장이자",
    SafeboxIn = "SAFEBOX_IN" / "박스→통장",
    SafeboxOut = "SAFEBOX_OUT" / "통장→박스",
    AccountTransfer = "ACCOUNT_TRANSFER" / "계좌이관",
    Expense = "EXPENSE" / "지출",
    CancelPair = "CANCEL_PAIR" / "이체취소",
    OtherIn = "OTHER_IN" / "기타입금",
    Excluded = "EXCLUDED" / "제외",
    Unknown = "UNKNOWN" / "미분류",
});

str_enum!(Status {
    Auto = "AUTO" / "자동",
    Review = "REVIEW" / "확인필요",
    Confirmed = "CONFIRMED" / "확정",
});

str_enum!(Reason {
    NoMember = "NO_MEMBER" / "회원 미매칭",
    MemoSuggest = "MEMO_SUGGEST" / "메모 제안",
    OddAmount = "ODD_AMOUNT" / "금액 이상",
    YearBoundary = "YEAR_BOUNDARY" / "연도 경계",
    Unallocated = "UNALLOCATED" / "미배분",
    Unknown = "UNKNOWN" / "미분류",
});

str_enum!(LineType {
    Fee = "FEE" / "회비",
    Expense = "EXPENSE" / "지출",
    BankInterest = "BANK_INTEREST" / "통장이자",
    SafeboxInterest = "SAFEBOX_INTEREST" / "박스이자",
    OtherIn = "OTHER_IN" / "기타입금",
});

str_enum!(Source {
    Auto = "AUTO" / "자동",
    Memo = "MEMO" / "메모",
    Manual = "MANUAL" / "수동",
    Opening = "OPENING" / "기초",
});

str_enum!(ExpenseKind {
    Birthday = "BIRTHDAY" / "생일",
    Wedding = "WEDDING" / "결혼",
    Birth = "BIRTH" / "출산",
    FirstBirthday = "FIRST_BIRTHDAY" / "돌",
    Condolence = "CONDOLENCE" / "조의",
    Gift = "GIFT" / "화환·선물",
    Distribution = "DISTRIBUTION" / "회비배분",
    Etc = "ETC" / "기타",
});

str_enum!(SettlementKind {
    YearEnd = "YEAR_END" / "연말 확정",
    Interim = "INTERIM" / "중간 기록",
});

#[derive(Clone, Debug)]
pub struct Settings {
    pub group_name: String,
    /// 이월 기준 일시. 이 시점 이하 거래는 이월 이전(결산 제외).
    pub opening_at: String,
    /// 회비 관리 시작월. 이 달부터 청구월로 본다.
    pub fee_start: Ym,
    pub include_current_month_in_arrears: bool,
}

#[derive(Clone, Debug)]
pub struct Member {
    pub id: i64,
    pub name: String,
    pub alias1: String,
    pub alias2: String,
    pub join_ym: Ym,
    pub leave_ym: Option<Ym>,
    pub sort_order: i64,
    pub note: String,
}

impl Member {
    pub fn names(&self) -> impl Iterator<Item = &str> {
        [self.name.as_str(), self.alias1.as_str(), self.alias2.as_str()]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
    }

    pub fn active_in(&self, ym: Ym) -> bool {
        self.join_ym <= ym && self.leave_ym.is_none_or(|l| ym <= l)
    }
}

#[derive(Clone, Debug)]
pub struct Account {
    pub id: i64,
    pub account_no: String,
    pub holder: String,
    pub label: String,
    pub opening_balance: i64,
    pub opening_safebox: i64,
}

impl Account {
    pub fn display(&self) -> String {
        let tail: String = self.account_no.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
        if self.label.is_empty() { format!("***{tail}") } else { format!("***{tail} ({})", self.label) }
    }
}

#[derive(Clone, Debug)]
pub struct FeePolicy {
    pub id: i64,
    pub start: Ym,
    pub end: Option<Ym>,
    pub amount: i64,
    pub note: String,
}

#[derive(Clone, Debug)]
pub struct Exemption {
    pub id: i64,
    pub member_id: Option<i64>,
    pub start: Ym,
    pub end: Ym,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub struct RawTx {
    pub id: i64,
    pub account_id: i64,
    pub at: String,
    pub is_in: bool,
    pub amount: i64,
    pub balance_after: i64,
    pub tx_type: String,
    pub content: String,
    pub memo: String,
}

impl RawTx {
    pub fn signed(&self) -> i64 {
        if self.is_in { self.amount } else { -self.amount }
    }
}

#[derive(Clone, Debug)]
pub struct TxState {
    pub tx_id: i64,
    pub category: Category,
    pub member_id: Option<i64>,
    pub status: Status,
    pub reason: Option<Reason>,
    pub paired_tx_id: Option<i64>,
    /// 사용자가 분류·회원을 고정함 → 선처리가 바꾸지 않는다.
    pub locked: bool,
    pub note: String,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub id: i64,
    pub tx_id: Option<i64>,
    pub account_id: Option<i64>,
    pub line_type: LineType,
    pub member_id: Option<i64>,
    pub ym: Ym,
    pub amount: i64,
    pub kind: Option<ExpenseKind>,
    pub title: String,
    pub source: Source,
    pub locked: bool,
}

#[derive(Clone, Debug)]
pub struct UploadBatch {
    pub file_name: String,
    pub account_id: i64,
    pub period_from: String,
    pub period_to: String,
    pub uploaded_at: String,
    pub total_rows: i64,
    pub new_rows: i64,
    pub dup_rows: i64,
}

#[derive(Clone, Debug)]
pub struct SettlementRow {
    pub id: i64,
    pub title: String,
    pub kind: SettlementKind,
    pub date_from: String,
    pub date_to: String,
    pub cutoff_at: String,
    pub closing: i64,
    pub unpaid_total: i64,
    pub remarks: String,
    pub snapshot: String,
    pub created_at: String,
}

/// DB 전체를 메모리에 올린 것. 화면과 계산은 이것만 본다.
#[derive(Clone, Debug)]
pub struct Book {
    pub settings: Settings,
    pub members: Vec<Member>,
    pub accounts: Vec<Account>,
    pub policies: Vec<FeePolicy>,
    pub exemptions: Vec<Exemption>,
    /// 거래일시 순.
    pub txs: Vec<RawTx>,
    pub states: HashMap<i64, TxState>,
    pub lines: Vec<Line>,
    /// 정리 내역 줄 id → 그 줄이 들어간 확정 결산 id (있으면 잠김)
    pub line_settlement: HashMap<i64, i64>,
    pub batches: Vec<UploadBatch>,
    pub settlements: Vec<SettlementRow>,
    /// 거래 id → txs 위치
    tx_index: HashMap<i64, usize>,
    /// 거래 id → 그 거래의 lines 위치들
    line_index: HashMap<i64, Vec<usize>>,
}

impl Book {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        settings: Settings,
        members: Vec<Member>,
        accounts: Vec<Account>,
        policies: Vec<FeePolicy>,
        exemptions: Vec<Exemption>,
        txs: Vec<RawTx>,
        states: HashMap<i64, TxState>,
        lines: Vec<Line>,
        line_settlement: HashMap<i64, i64>,
        batches: Vec<UploadBatch>,
        settlements: Vec<SettlementRow>,
    ) -> Self {
        let tx_index = txs.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        let mut line_index: HashMap<i64, Vec<usize>> = HashMap::new();
        for (i, l) in lines.iter().enumerate() {
            if let Some(tx_id) = l.tx_id {
                line_index.entry(tx_id).or_default().push(i);
            }
        }
        Book { settings, members, accounts, policies, exemptions, txs, states, lines, line_settlement, batches, settlements, tx_index, line_index }
    }

    pub fn tx(&self, id: i64) -> Option<&RawTx> {
        self.tx_index.get(&id).map(|&i| &self.txs[i])
    }

    pub fn state(&self, tx_id: i64) -> Option<&TxState> {
        self.states.get(&tx_id)
    }

    pub fn category(&self, tx_id: i64) -> Category {
        self.states.get(&tx_id).map(|s| s.category).unwrap_or(Category::Unknown)
    }

    pub fn member(&self, id: i64) -> Option<&Member> {
        self.members.iter().find(|m| m.id == id)
    }

    pub fn member_name(&self, id: Option<i64>) -> String {
        id.and_then(|id| self.member(id)).map(|m| m.name.clone()).unwrap_or_default()
    }

    pub fn account(&self, id: i64) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }

    /// 그 달 월회비(정책). 정책이 없으면 0.
    pub fn policy_amount(&self, ym: Ym) -> i64 {
        self.policies
            .iter()
            .find(|p| p.start <= ym && p.end.is_none_or(|e| ym <= e))
            .map(|p| p.amount)
            .unwrap_or(0)
    }

    pub fn is_exempt(&self, member_id: i64, ym: Ym) -> bool {
        self.exemptions
            .iter()
            .any(|e| e.member_id.is_none_or(|m| m == member_id) && e.start <= ym && ym <= e.end)
    }

    /// 회원이 그 달 내야 할 회비. 청구월이 아니면 0.
    pub fn due(&self, member: &Member, ym: Ym) -> i64 {
        if ym < self.settings.fee_start || !member.active_in(ym) || self.is_exempt(member.id, ym) {
            return 0;
        }
        self.policy_amount(ym)
    }

    pub fn lines_of_tx(&self, tx_id: i64) -> impl Iterator<Item = &Line> {
        self.line_index.get(&tx_id).into_iter().flatten().map(|&i| &self.lines[i])
    }

    /// 그 일시가 확정된 결산 기간(시작, 마감] 안이면 그 결산 — 그 기간 데이터는 수정 불가.
    pub fn locked_by(&self, at: &str) -> Option<&SettlementRow> {
        self.settlements.iter().find(|s| crate::util::within(at, &s.date_from, &s.cutoff_at))
    }

    /// 줄이 들어간 확정 결산.
    pub fn line_locked_by(&self, line_id: i64) -> Option<&SettlementRow> {
        let sid = self.line_settlement.get(&line_id)?;
        self.settlements.iter().find(|s| s.id == *sid)
    }

    /// 회비 줄이 실제로 납부된 시점(원거래 일시). 기초 납부 처리 줄은 이월 기준 일시로 본다.
    pub fn paid_at(&self, line: &Line) -> String {
        line.tx_id
            .and_then(|id| self.tx(id))
            .map(|t| t.at.clone())
            .unwrap_or_else(|| self.settings.opening_at.clone())
    }

    pub fn review_count(&self) -> usize {
        self.states.values().filter(|s| s.status == Status::Review).count()
    }
}
