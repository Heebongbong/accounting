//! 카카오뱅크 거래내역 xlsx 읽기(암호 포함) → 통합 거래내역(raw_tx)에 중복 없이 추가.

use calamine::{Data, Reader, Xlsx};
use rusqlite::{Connection, params};
use std::io::Cursor;

#[derive(Debug)]
pub enum ReadError {
    /// 암호 파일인데 시도한 암호가 모두 맞지 않음(또는 암호 없음).
    NeedPassword,
    Format(String),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::NeedPassword => write!(f, "암호가 필요하거나 맞지 않습니다"),
            ReadError::Format(m) => write!(f, "{m}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParsedRow {
    pub at: String,
    pub is_in: bool,
    pub amount: i64,
    pub balance_after: i64,
    pub tx_type: String,
    pub content: String,
    pub memo: String,
}

#[derive(Debug, Clone)]
pub struct ParsedFile {
    pub account_no: String,
    pub holder: String,
    pub period_from: String,
    pub period_to: String,
    pub rows: Vec<ParsedRow>,
}

#[derive(Debug, Clone)]
pub struct StoreResult {
    pub account_no: String,
    pub period: String,
    pub total: usize,
    pub new_rows: usize,
    pub dup_rows: usize,
    pub new_account: bool,
}

/// OLE 컨테이너(D0 CF 11 E0) = 암호 걸린 OOXML.
pub fn is_encrypted(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0])
}

/// 파일 바이트를 해석. 암호 파일이면 `passwords`를 차례로 시도하고, 맞은 암호의 위치를 함께 돌려준다.
pub fn parse(bytes: &[u8], passwords: &[String]) -> Result<(ParsedFile, Option<usize>), ReadError> {
    if !is_encrypted(bytes) {
        return Ok((parse_xlsx(bytes.to_vec())?, None));
    }
    for (i, pw) in passwords.iter().enumerate() {
        if let Ok(plain) = msoffice_crypto::decrypt_ooxml(bytes, pw) {
            return Ok((parse_xlsx(plain)?, Some(i)));
        }
    }
    Err(ReadError::NeedPassword)
}

fn cell_text(c: &Data) -> String {
    match c {
        Data::Empty => String::new(),
        Data::Float(f) if f.fract() == 0.0 => format!("{}", *f as i64),
        other => other.to_string().trim().to_string(),
    }
}

fn parse_xlsx(plain: Vec<u8>) -> Result<ParsedFile, ReadError> {
    let bad = |m: &str| ReadError::Format(format!("카카오뱅크 거래내역 형식이 아닙니다: {m}"));
    let mut wb: Xlsx<_> = Xlsx::new(Cursor::new(plain)).map_err(|e| bad(&e.to_string()))?;
    let sheet = wb.sheet_names().first().cloned().ok_or_else(|| bad("시트 없음"))?;
    let range = wb.worksheet_range(&sheet).map_err(|e| bad(&e.to_string()))?;
    let rows: Vec<Vec<String>> = range.rows().map(|r| r.iter().map(cell_text).collect()).collect();

    // 머리말: "라벨" 다음 비어있지 않은 칸이 값
    let value_after = |label: &str| -> String {
        rows.iter()
            .find_map(|r| {
                let i = r.iter().position(|c| c == label)?;
                r[i + 1..].iter().find(|c| !c.is_empty()).cloned()
            })
            .unwrap_or_default()
    };
    let account_no = value_after("계좌번호");
    let holder = value_after("성명");
    let period = value_after("조회기간");
    let (period_from, period_to) = period
        .split_once('-')
        .map(|(a, b)| (a.trim().replace('.', "-"), b.trim().replace('.', "-")))
        .unwrap_or_default();
    if account_no.is_empty() {
        return Err(bad("계좌번호를 찾을 수 없음"));
    }

    let header_idx = rows.iter().position(|r| r.iter().any(|c| c == "거래일시")).ok_or_else(|| bad("'거래일시' 머리글 없음"))?;
    let header = &rows[header_idx];
    let col = |name: &str| header.iter().position(|c| c.replace(' ', "") == name.replace(' ', ""));
    let (Some(c_at), Some(c_dir), Some(c_amt), Some(c_bal), Some(c_type), Some(c_content)) =
        (col("거래일시"), col("구분"), col("거래금액"), col("거래 후 잔액"), col("거래구분"), col("내용"))
    else {
        return Err(bad("필수 열(거래일시/구분/거래금액/거래 후 잔액/거래구분/내용)이 없음"));
    };
    let c_memo = col("메모");

    let mut out = Vec::new();
    for r in &rows[header_idx + 1..] {
        let get = |i: usize| r.get(i).cloned().unwrap_or_default();
        let at_raw = get(c_at);
        if at_raw.is_empty() {
            continue;
        }
        let at = crate::util::normalize_at(&at_raw, false)
            .ok_or_else(|| ReadError::Format(format!("거래일시를 읽을 수 없음: {at_raw}")))?;
        let amount = crate::util::parse_won(&get(c_amt)).ok_or_else(|| ReadError::Format(format!("금액 오류: {}", get(c_amt))))?;
        let balance_after = crate::util::parse_won(&get(c_bal)).unwrap_or(0);
        out.push(ParsedRow {
            at,
            is_in: get(c_dir) == "입금",
            amount: amount.abs(),
            balance_after,
            tx_type: get(c_type),
            content: get(c_content),
            memo: c_memo.map(get).unwrap_or_default(),
        });
    }
    Ok(ParsedFile { account_no, holder, period_from, period_to, rows: out })
}

pub fn dedupe_key(account_no: &str, r: &ParsedRow) -> String {
    format!(
        "{account_no}|{}|{}|{}|{}|{}",
        r.at,
        if r.is_in { "IN" } else { "OUT" },
        r.amount,
        r.balance_after,
        r.content
    )
}

pub fn account_exists(conn: &Connection, account_no: &str) -> rusqlite::Result<bool> {
    conn.query_row("SELECT COUNT(*) FROM account WHERE account_no = ?1", [account_no], |r| r.get::<_, i64>(0))
        .map(|n| n > 0)
}

/// 통합 거래내역에 저장. 이미 있는 거래(중복 키 동일)는 건너뛴다.
pub fn store(conn: &mut Connection, file_name: &str, f: &ParsedFile) -> rusqlite::Result<StoreResult> {
    let tx = conn.transaction()?;
    let new_account = !account_exists(&tx, &f.account_no)?;
    if new_account {
        tx.execute("INSERT INTO account(account_no, holder) VALUES (?1, ?2)", params![f.account_no, f.holder])?;
    }
    let account_id: i64 = tx.query_row("SELECT id FROM account WHERE account_no = ?1", [&f.account_no], |r| r.get(0))?;
    tx.execute(
        "INSERT INTO upload_batch(account_id, file_name, period_from, period_to, uploaded_at, total_rows, new_rows, dup_rows)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, 0)",
        params![account_id, file_name, f.period_from, f.period_to, crate::util::now_at(), f.rows.len() as i64],
    )?;
    let batch_id = tx.last_insert_rowid();

    let mut new_rows = 0;
    {
        let mut insert = tx.prepare(
            "INSERT OR IGNORE INTO raw_tx(account_id, batch_id, tx_at, direction, amount, balance_after, tx_type, content, memo, dedupe_key)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?;
        for r in &f.rows {
            new_rows += insert.execute(params![
                account_id,
                batch_id,
                r.at,
                if r.is_in { "IN" } else { "OUT" },
                r.amount,
                r.balance_after,
                r.tx_type,
                r.content,
                r.memo,
                dedupe_key(&f.account_no, r)
            ])?;
        }
    }
    let dup_rows = f.rows.len() - new_rows;
    tx.execute(
        "UPDATE upload_batch SET new_rows = ?2, dup_rows = ?3 WHERE id = ?1",
        params![batch_id, new_rows as i64, dup_rows as i64],
    )?;
    tx.commit()?;
    Ok(StoreResult {
        account_no: f.account_no.clone(),
        period: format!("{} ~ {}", f.period_from, f.period_to),
        total: f.rows.len(),
        new_rows,
        dup_rows,
        new_account,
    })
}
