//! SQLite 접근: 스키마, 전체 로드, 사용자 편집 저장.

use crate::model::*;
use crate::util::Ym;
use rusqlite::{Connection, OptionalExtension, Result, params};
use std::collections::HashMap;
use std::path::Path;

const SCHEMA_V1: &str = r#"
CREATE TABLE app_setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE account (
    id INTEGER PRIMARY KEY,
    account_no TEXT NOT NULL UNIQUE,
    holder TEXT NOT NULL DEFAULT '',
    label TEXT NOT NULL DEFAULT '',
    opening_balance INTEGER NOT NULL DEFAULT 0,
    opening_safebox_balance INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE member (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    alias1 TEXT NOT NULL DEFAULT '',
    alias2 TEXT NOT NULL DEFAULT '',
    join_ym TEXT NOT NULL,
    leave_ym TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    note TEXT NOT NULL DEFAULT ''
);
CREATE TABLE fee_policy (
    id INTEGER PRIMARY KEY,
    start_ym TEXT NOT NULL,
    end_ym TEXT,
    monthly_amount INTEGER NOT NULL,
    note TEXT NOT NULL DEFAULT ''
);
CREATE TABLE fee_exemption (
    id INTEGER PRIMARY KEY,
    member_id INTEGER REFERENCES member(id),
    start_ym TEXT NOT NULL,
    end_ym TEXT NOT NULL,
    reason TEXT NOT NULL DEFAULT ''
);
CREATE TABLE upload_batch (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES account(id),
    file_name TEXT NOT NULL,
    period_from TEXT NOT NULL,
    period_to TEXT NOT NULL,
    uploaded_at TEXT NOT NULL,
    total_rows INTEGER NOT NULL,
    new_rows INTEGER NOT NULL,
    dup_rows INTEGER NOT NULL
);
CREATE TABLE raw_tx (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES account(id),
    batch_id INTEGER NOT NULL REFERENCES upload_batch(id),
    tx_at TEXT NOT NULL,
    direction TEXT NOT NULL,
    amount INTEGER NOT NULL,
    balance_after INTEGER NOT NULL,
    tx_type TEXT NOT NULL,
    content TEXT NOT NULL,
    memo TEXT NOT NULL,
    dedupe_key TEXT NOT NULL UNIQUE
);
CREATE INDEX raw_tx_at ON raw_tx(account_id, tx_at);
CREATE TABLE tx_state (
    tx_id INTEGER PRIMARY KEY REFERENCES raw_tx(id),
    category TEXT NOT NULL,
    member_id INTEGER,
    status TEXT NOT NULL,
    review_reason TEXT,
    paired_tx_id INTEGER,
    locked INTEGER NOT NULL DEFAULT 0,
    user_note TEXT NOT NULL DEFAULT ''
);
CREATE TABLE ledger_line (
    id INTEGER PRIMARY KEY,
    tx_id INTEGER REFERENCES raw_tx(id),
    account_id INTEGER,
    line_type TEXT NOT NULL,
    member_id INTEGER,
    belong_ym TEXT NOT NULL,
    amount INTEGER NOT NULL,
    expense_kind TEXT,
    title TEXT NOT NULL DEFAULT '',
    source TEXT NOT NULL,
    locked INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX ledger_line_type_ym ON ledger_line(line_type, belong_ym);
CREATE INDEX ledger_line_tx ON ledger_line(tx_id);
CREATE TABLE settlement (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    kind TEXT NOT NULL,
    year INTEGER NOT NULL,
    date_from TEXT NOT NULL,
    date_to TEXT NOT NULL,
    cutoff_at TEXT NOT NULL,
    opening INTEGER NOT NULL,
    total_in INTEGER NOT NULL,
    total_out INTEGER NOT NULL,
    closing INTEGER NOT NULL,
    unpaid_total INTEGER NOT NULL,
    remarks TEXT NOT NULL DEFAULT '',
    snapshot TEXT NOT NULL,
    created_at TEXT NOT NULL
);
"#;

pub fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    migrate(&conn)?;
    Ok(conn)
}

#[cfg(test)]
pub fn open_memory() -> Result<Connection> {
    let conn = Connection::open_in_memory()?;
    migrate(&conn)?;
    Ok(conn)
}

fn migrate(conn: &Connection) -> Result<()> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version < 1 {
        conn.execute_batch(SCHEMA_V1)?;
        conn.pragma_update(None, "user_version", 1)?;
    }
    if version < 2 {
        // 세이프박스 이자가 어느 확정 결산에 들어갔는지(들어갔으면 수정 불가)
        conn.execute_batch("ALTER TABLE ledger_line ADD COLUMN settlement_id INTEGER REFERENCES settlement(id);")?;
        conn.pragma_update(None, "user_version", 2)?;
    }
    Ok(())
}

// ───────── 설정 ─────────

pub fn get_setting(conn: &Connection, key: &str) -> Result<Option<String>> {
    conn.query_row("SELECT value FROM app_setting WHERE key = ?1", [key], |r| r.get(0)).optional()
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO app_setting(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn save_settings(conn: &Connection, s: &Settings) -> Result<()> {
    set_setting(conn, "group_name", &s.group_name)?;
    set_setting(conn, "opening_at", &s.opening_at)?;
    set_setting(conn, "fee_start_ym", &s.fee_start.to_string())?;
    set_setting(conn, "include_current_month_in_arrears", if s.include_current_month_in_arrears { "1" } else { "0" })
}

fn load_settings(conn: &Connection) -> Result<Settings> {
    let get = |k: &str| get_setting(conn, k).map(|v| v.unwrap_or_default());
    let opening_at = get("opening_at")?;
    let fee_start = Ym::parse(&get("fee_start_ym")?)
        .or_else(|| Ym::parse(&opening_at).map(Ym::next))
        .unwrap_or(Ym::new(2026, 1));
    Ok(Settings {
        group_name: get("group_name")?,
        opening_at: if opening_at.is_empty() { "0000-00-00 00:00:00".into() } else { opening_at },
        fee_start,
        include_current_month_in_arrears: get("include_current_month_in_arrears")? == "1",
    })
}

// ───────── 전체 로드 ─────────

fn ym_opt(s: Option<String>) -> Option<Ym> {
    s.as_deref().and_then(Ym::parse)
}

pub fn load_book(conn: &Connection) -> Result<Book> {
    let settings = load_settings(conn)?;

    let members = conn
        .prepare("SELECT id, name, alias1, alias2, join_ym, leave_ym, sort_order, note FROM member ORDER BY sort_order, id")?
        .query_map([], |r| {
            Ok(Member {
                id: r.get(0)?,
                name: r.get(1)?,
                alias1: r.get(2)?,
                alias2: r.get(3)?,
                join_ym: Ym::parse(&r.get::<_, String>(4)?).unwrap_or(Ym::new(2000, 1)),
                leave_ym: ym_opt(r.get(5)?),
                sort_order: r.get(6)?,
                note: r.get(7)?,
            })
        })?
        .collect::<Result<Vec<_>>>()?;

    let accounts = conn
        .prepare("SELECT id, account_no, holder, label, opening_balance, opening_safebox_balance FROM account ORDER BY id")?
        .query_map([], |r| {
            Ok(Account {
                id: r.get(0)?,
                account_no: r.get(1)?,
                holder: r.get(2)?,
                label: r.get(3)?,
                opening_balance: r.get(4)?,
                opening_safebox: r.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>>>()?;

    let policies = conn
        .prepare("SELECT id, start_ym, end_ym, monthly_amount, note FROM fee_policy ORDER BY start_ym")?
        .query_map([], |r| {
            Ok(FeePolicy {
                id: r.get(0)?,
                start: Ym::parse(&r.get::<_, String>(1)?).unwrap_or(Ym::new(2000, 1)),
                end: ym_opt(r.get(2)?),
                amount: r.get(3)?,
                note: r.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>>>()?;

    let exemptions = conn
        .prepare("SELECT id, member_id, start_ym, end_ym, reason FROM fee_exemption ORDER BY start_ym")?
        .query_map([], |r| {
            Ok(Exemption {
                id: r.get(0)?,
                member_id: r.get(1)?,
                start: Ym::parse(&r.get::<_, String>(2)?).unwrap_or(Ym::new(2000, 1)),
                end: Ym::parse(&r.get::<_, String>(3)?).unwrap_or(Ym::new(2000, 1)),
                reason: r.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>>>()?;

    let txs = conn
        .prepare(
            "SELECT id, account_id, tx_at, direction, amount, balance_after, tx_type, content, memo
             FROM raw_tx ORDER BY tx_at, id",
        )?
        .query_map([], |r| {
            Ok(RawTx {
                id: r.get(0)?,
                account_id: r.get(1)?,
                at: r.get(2)?,
                is_in: r.get::<_, String>(3)? == "IN",
                amount: r.get(4)?,
                balance_after: r.get(5)?,
                tx_type: r.get(6)?,
                content: r.get(7)?,
                memo: r.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>>>()?;

    let states = conn
        .prepare("SELECT tx_id, category, member_id, status, review_reason, paired_tx_id, locked, user_note FROM tx_state")?
        .query_map([], |r| {
            Ok(TxState {
                tx_id: r.get(0)?,
                category: Category::from_db(&r.get::<_, String>(1)?).unwrap_or(Category::Unknown),
                member_id: r.get(2)?,
                status: Status::from_db(&r.get::<_, String>(3)?).unwrap_or(Status::Auto),
                reason: r.get::<_, Option<String>>(4)?.as_deref().and_then(Reason::from_db),
                paired_tx_id: r.get(5)?,
                locked: r.get(6)?,
                note: r.get(7)?,
            })
        })?
        .map(|s| s.map(|s| (s.tx_id, s)))
        .collect::<Result<HashMap<_, _>>>()?;

    let lines = load_lines(conn)?;
    let line_settlement = conn
        .prepare("SELECT id, settlement_id FROM ledger_line WHERE settlement_id IS NOT NULL")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<HashMap<_, _>>>()?;

    let batches = conn
        .prepare(
            "SELECT file_name, account_id, period_from, period_to, uploaded_at, total_rows, new_rows, dup_rows
             FROM upload_batch ORDER BY id DESC",
        )?
        .query_map([], |r| {
            Ok(UploadBatch {
                file_name: r.get(0)?,
                account_id: r.get(1)?,
                period_from: r.get(2)?,
                period_to: r.get(3)?,
                uploaded_at: r.get(4)?,
                total_rows: r.get(5)?,
                new_rows: r.get(6)?,
                dup_rows: r.get(7)?,
            })
        })?
        .collect::<Result<Vec<_>>>()?;

    let settlements = conn
        .prepare(
            "SELECT id, title, kind, date_from, date_to, cutoff_at, closing, unpaid_total, remarks, snapshot, created_at
             FROM settlement ORDER BY cutoff_at",
        )?
        .query_map([], |r| {
            Ok(SettlementRow {
                id: r.get(0)?,
                title: r.get(1)?,
                kind: SettlementKind::from_db(&r.get::<_, String>(2)?).unwrap_or(SettlementKind::Interim),
                date_from: r.get(3)?,
                date_to: r.get(4)?,
                cutoff_at: r.get(5)?,
                closing: r.get(6)?,
                unpaid_total: r.get(7)?,
                remarks: r.get(8)?,
                snapshot: r.get(9)?,
                created_at: r.get(10)?,
            })
        })?
        .collect::<Result<Vec<_>>>()?;

    Ok(Book::new(settings, members, accounts, policies, exemptions, txs, states, lines, line_settlement, batches, settlements))
}

pub fn load_lines(conn: &Connection) -> Result<Vec<Line>> {
    conn.prepare(
        "SELECT id, tx_id, account_id, line_type, member_id, belong_ym, amount, expense_kind, title, source, locked
         FROM ledger_line ORDER BY belong_ym, id",
    )?
    .query_map([], |r| {
        Ok(Line {
            id: r.get(0)?,
            tx_id: r.get(1)?,
            account_id: r.get(2)?,
            line_type: LineType::from_db(&r.get::<_, String>(3)?).unwrap_or(LineType::OtherIn),
            member_id: r.get(4)?,
            ym: Ym::parse(&r.get::<_, String>(5)?).unwrap_or(Ym::new(2000, 1)),
            amount: r.get(6)?,
            kind: r.get::<_, Option<String>>(7)?.as_deref().and_then(ExpenseKind::from_db),
            title: r.get(8)?,
            source: Source::from_db(&r.get::<_, String>(9)?).unwrap_or(Source::Auto),
            locked: r.get(10)?,
        })
    })?
    .collect()
}

pub fn insert_line(conn: &Connection, l: &Line) -> Result<()> {
    conn.execute(
        "INSERT INTO ledger_line(tx_id, account_id, line_type, member_id, belong_ym, amount, expense_kind, title, source, locked)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            l.tx_id,
            l.account_id,
            l.line_type.db(),
            l.member_id,
            l.ym.to_string(),
            l.amount,
            l.kind.map(|k| k.db()),
            l.title,
            l.source.db(),
            l.locked
        ],
    )?;
    Ok(())
}

pub fn upsert_state(conn: &Connection, s: &TxState) -> Result<()> {
    conn.execute(
        "INSERT INTO tx_state(tx_id, category, member_id, status, review_reason, paired_tx_id, locked, user_note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(tx_id) DO UPDATE SET category = excluded.category, member_id = excluded.member_id,
           status = excluded.status, review_reason = excluded.review_reason, paired_tx_id = excluded.paired_tx_id,
           locked = excluded.locked, user_note = excluded.user_note",
        params![
            s.tx_id,
            s.category.db(),
            s.member_id,
            s.status.db(),
            s.reason.map(|r| r.db()),
            s.paired_tx_id,
            s.locked,
            s.note
        ],
    )?;
    Ok(())
}

// ───────── 사용자 편집 ─────────

/// 거래의 분류·회원을 사용자가 정함(잠김). 분류가 바뀌면 그 거래의 잠긴 줄도 지워 새로 만들게 한다.
pub fn set_tx_classification(conn: &Connection, tx_id: i64, category: Category, member_id: Option<i64>, note: &str) -> Result<()> {
    conn.execute("DELETE FROM ledger_line WHERE tx_id = ?1", [tx_id])?;
    upsert_state(
        conn,
        &TxState {
            tx_id,
            category,
            member_id,
            status: Status::Confirmed,
            reason: None,
            paired_tx_id: None,
            locked: true,
            note: note.to_string(),
        },
    )
}

/// 거래의 정리 내역 줄을 사용자가 정한 값으로 교체(잠김) — 회비 배분 수정, 지출 수혜자 수정.
pub fn replace_tx_lines(conn: &Connection, tx_id: i64, lines: &[Line]) -> Result<()> {
    conn.execute("DELETE FROM ledger_line WHERE tx_id = ?1", [tx_id])?;
    for l in lines {
        insert_line(conn, &Line { tx_id: Some(tx_id), locked: true, ..l.clone() })?;
    }
    conn.execute("UPDATE tx_state SET status = 'CONFIRMED', review_reason = NULL, locked = 1 WHERE tx_id = ?1", [tx_id])?;
    Ok(())
}

/// 확인필요 거래를 지금 상태 그대로 확정(줄도 잠금).
pub fn confirm_tx(conn: &Connection, tx_id: i64) -> Result<()> {
    conn.execute("UPDATE ledger_line SET locked = 1 WHERE tx_id = ?1", [tx_id])?;
    conn.execute("UPDATE tx_state SET status = 'CONFIRMED', review_reason = NULL, locked = 1 WHERE tx_id = ?1", [tx_id])?;
    Ok(())
}

/// 확정 해제 — 선처리가 다시 자동으로 정하게 한다.
pub fn unlock_tx(conn: &Connection, tx_id: i64) -> Result<()> {
    conn.execute("DELETE FROM ledger_line WHERE tx_id = ?1", [tx_id])?;
    conn.execute("UPDATE tx_state SET locked = 0, status = 'AUTO' WHERE tx_id = ?1", [tx_id])?;
    Ok(())
}

pub fn save_member(conn: &Connection, m: &Member) -> Result<()> {
    let leave = m.leave_ym.map(|y| y.to_string());
    if m.id == 0 {
        conn.execute(
            "INSERT INTO member(name, alias1, alias2, join_ym, leave_ym, sort_order, note) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![m.name, m.alias1, m.alias2, m.join_ym.to_string(), leave, m.sort_order, m.note],
        )?;
    } else {
        conn.execute(
            "UPDATE member SET name = ?2, alias1 = ?3, alias2 = ?4, join_ym = ?5, leave_ym = ?6, sort_order = ?7, note = ?8 WHERE id = ?1",
            params![m.id, m.name, m.alias1, m.alias2, m.join_ym.to_string(), leave, m.sort_order, m.note],
        )?;
    }
    Ok(())
}

/// 연결된 거래·정리 내역이 없는 회원만 삭제할 수 있다(있으면 탈퇴월을 넣는다).
pub fn delete_member(conn: &Connection, id: i64) -> Result<bool> {
    let used: i64 = conn.query_row(
        "SELECT (SELECT COUNT(*) FROM ledger_line WHERE member_id = ?1) + (SELECT COUNT(*) FROM tx_state WHERE member_id = ?1)",
        [id],
        |r| r.get(0),
    )?;
    if used > 0 {
        return Ok(false);
    }
    conn.execute("DELETE FROM fee_exemption WHERE member_id = ?1", [id])?;
    conn.execute("DELETE FROM member WHERE id = ?1", [id])?;
    Ok(true)
}

pub fn add_policy(conn: &Connection, start: Ym, end: Option<Ym>, amount: i64, note: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO fee_policy(start_ym, end_ym, monthly_amount, note) VALUES (?1, ?2, ?3, ?4)",
        params![start.to_string(), end.map(|e| e.to_string()), amount, note],
    )?;
    Ok(())
}

pub fn delete_policy(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("DELETE FROM fee_policy WHERE id = ?1", [id])?;
    Ok(())
}

pub fn add_exemption(conn: &Connection, member_id: Option<i64>, start: Ym, end: Ym, reason: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO fee_exemption(member_id, start_ym, end_ym, reason) VALUES (?1, ?2, ?3, ?4)",
        params![member_id, start.to_string(), end.to_string(), reason],
    )?;
    Ok(())
}

pub fn delete_exemption(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("DELETE FROM fee_exemption WHERE id = ?1", [id])?;
    Ok(())
}

pub fn save_account(conn: &Connection, a: &Account) -> Result<()> {
    conn.execute(
        "UPDATE account SET label = ?2, opening_balance = ?3, opening_safebox_balance = ?4 WHERE id = ?1",
        params![a.id, a.label, a.opening_balance, a.opening_safebox],
    )?;
    Ok(())
}

/// 기초 납부 처리 줄(거래 없음) 추가.
pub fn add_opening_fee(conn: &Connection, member_id: i64, ym: Ym, amount: i64, title: &str) -> Result<()> {
    insert_line(
        conn,
        &Line {
            id: 0,
            tx_id: None,
            account_id: None,
            line_type: LineType::Fee,
            member_id: Some(member_id),
            ym,
            amount,
            kind: None,
            title: title.to_string(),
            source: Source::Opening,
            locked: true,
        },
    )
}

pub fn delete_line(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("DELETE FROM ledger_line WHERE id = ?1", [id])?;
    Ok(())
}

/// 세이프박스 이자: (계좌, 월)당 1줄. 0 이하면 삭제. 확정 결산에 들어간 달은 바꾸지 않고 false.
pub fn set_safebox_interest(conn: &Connection, account_id: i64, ym: Ym, amount: i64) -> Result<bool> {
    let applied: i64 = conn.query_row(
        "SELECT COUNT(*) FROM ledger_line
         WHERE line_type = 'SAFEBOX_INTEREST' AND account_id = ?1 AND belong_ym = ?2 AND settlement_id IS NOT NULL",
        params![account_id, ym.to_string()],
        |r| r.get(0),
    )?;
    if applied > 0 {
        return Ok(false);
    }
    conn.execute(
        "DELETE FROM ledger_line WHERE line_type = 'SAFEBOX_INTEREST' AND account_id = ?1 AND belong_ym = ?2",
        params![account_id, ym.to_string()],
    )?;
    if amount > 0 {
        insert_line(
            conn,
            &Line {
                id: 0,
                tx_id: None,
                account_id: Some(account_id),
                line_type: LineType::SafeboxInterest,
                member_id: None,
                ym,
                amount,
                kind: None,
                title: "세이프박스 이자".into(),
                source: Source::Manual,
                locked: true,
            },
        )?;
    }
    Ok(true)
}

/// 결산 확정 기록.
pub struct SettlementRecord<'a> {
    pub title: &'a str,
    pub kind: SettlementKind,
    pub year: i32,
    pub date_from: &'a str,
    pub date_to: &'a str,
    pub cutoff_at: &'a str,
    pub opening: i64,
    pub total_in: i64,
    pub total_out: i64,
    pub closing: i64,
    pub unpaid_total: i64,
    pub remarks: &'a str,
    pub snapshot: &'a str,
    /// 이 결산에 묶어 잠글 정리 내역 줄
    pub bound_line_ids: &'a [i64],
}

/// 결산 확정: 기록 저장 + 마감 거래까지의 거래·정리 내역을 이 결산에 묶어 잠근다.
pub fn insert_settlement(conn: &Connection, r: &SettlementRecord) -> Result<()> {
    conn.execute(
        "INSERT INTO settlement(title, kind, year, date_from, date_to, cutoff_at, opening, total_in, total_out, closing,
                                unpaid_total, remarks, snapshot, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            r.title,
            r.kind.db(),
            r.year,
            r.date_from,
            r.date_to,
            r.cutoff_at,
            r.opening,
            r.total_in,
            r.total_out,
            r.closing,
            r.unpaid_total,
            r.remarks,
            r.snapshot,
            crate::util::now_at()
        ],
    )?;
    let id = conn.last_insert_rowid();
    for line_id in r.bound_line_ids {
        conn.execute("UPDATE ledger_line SET settlement_id = ?1, locked = 1 WHERE id = ?2", [id, *line_id])?;
    }
    // 마감 거래까지의 분류는 그대로 고정(확인필요가 남아 있었다면 이 결산으로 확정한 것으로 본다)
    conn.execute(
        "UPDATE tx_state SET locked = 1, status = 'CONFIRMED', review_reason = NULL
         WHERE tx_id IN (SELECT id FROM raw_tx WHERE tx_at <= ?1)",
        [r.cutoff_at],
    )?;
    Ok(())
}

/// 확정 해제: 결산을 지우고, 그 결산에 묶였던 정리 내역을 다시 수정 가능하게(값은 유지).
pub fn delete_settlement(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("UPDATE ledger_line SET settlement_id = NULL WHERE settlement_id = ?1", [id])?;
    conn.execute("DELETE FROM settlement WHERE id = ?1", [id])?;
    Ok(())
}
