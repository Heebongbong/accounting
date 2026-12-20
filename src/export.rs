//! 결산 파일 내보내기. 사용자가 버튼을 눌렀을 때만 호출된다.

use crate::report::{MemberMonths, Settlement, settlement_text};
use rust_xlsxwriter::{Format, Workbook, Worksheet, XlsxError};
use std::path::Path;

pub fn save_txt(path: &Path, s: &Settlement, title: &str, remarks: &str) -> std::io::Result<()> {
    std::fs::write(path, settlement_text(s, title, remarks))
}

pub fn save_xlsx(path: &Path, s: &Settlement, title: &str, remarks: &str) -> Result<(), XlsxError> {
    let mut wb = Workbook::new();
    let bold = Format::new().set_bold();
    let money = Format::new().set_num_format("#,##0");
    let money_bold = Format::new().set_num_format("#,##0").set_bold();

    // 요약
    let ws = wb.add_worksheet().set_name("결산")?;
    ws.set_column_width(0, 22)?;
    ws.set_column_width(1, 16)?;
    ws.write_string_with_format(0, 0, title, &bold)?;
    ws.write_string(1, 0, format!("{} ~ {}", s.from_at, s.to_at))?;
    let rows: [(&str, i64); 10] = [
        ("이월금", s.opening),
        ("회비 입금", s.flows.fee),
        ("통장 이자", s.flows.bank_interest),
        ("세이프박스 이자", s.flows.safebox_interest),
        ("기타 입금", s.flows.other_in + s.flows.unknown_in),
        ("총 입금", s.flows.total_in()),
        ("총 지출", s.flows.total_out()),
        ("총액 (기말 총자산)", s.closing),
        ("실제 잔액 (통장+세이프박스)", s.actual.total()),
        ("미납 합계", s.unpaid_total),
    ];
    for (i, (k, v)) in rows.iter().enumerate() {
        let r = 3 + i as u32;
        ws.write_string(r, 0, *k)?;
        ws.write_number_with_format(r, 1, *v as f64, if k.starts_with("총") { &money_bold } else { &money })?;
    }
    ws.write_string(14, 0, "회비 결산(귀속)")?;
    ws.write_number_with_format(14, 1, s.fee_total as f64, &money)?;
    ws.write_string(16, 0, "비고")?;
    ws.write_string(16, 1, remarks)?;

    // 회원×월 입금표 / 지출표
    let month_labels: Vec<String> = s.months.iter().map(|y| format!("{}월", y.month)).collect();
    member_table(wb.add_worksheet().set_name("회비(귀속)")?, "회비", &month_labels, &s.fee_table, &bold, &money)?;
    member_table(wb.add_worksheet().set_name("지출(수혜자)")?, "지출", &month_labels, &s.expense_table, &bold, &money)?;

    // 지출 상세
    let ws = wb.add_worksheet().set_name("지출 상세")?;
    for (c, h) in ["출금일", "귀속월", "분류", "수혜자", "사유", "금액"].iter().enumerate() {
        ws.write_string_with_format(0, c as u16, *h, &bold)?;
    }
    for (i, e) in s.expenses.iter().enumerate() {
        let r = 1 + i as u32;
        ws.write_string(r, 0, &e.at[..10])?;
        ws.write_string(r, 1, e.ym.to_string())?;
        ws.write_string(r, 2, &e.kind)?;
        ws.write_string(r, 3, &e.beneficiary)?;
        ws.write_string(r, 4, &e.title)?;
        ws.write_number_with_format(r, 5, e.amount as f64, &money)?;
    }
    ws.set_column_width(4, 28)?;

    // 결측·제외 / 미납
    let ws = wb.add_worksheet().set_name("결측·제외·미납")?;
    let mut r = 0;
    ws.write_string_with_format(r, 0, "결측·제외 (기간 내 입금, 다른 기간 몫)", &bold)?;
    r += 1;
    for x in &s.excluded {
        write_shift(ws, r, x, &money)?;
        r += 1;
    }
    r += 1;
    ws.write_string_with_format(r, 0, "기간 밖 수납 반영 (기간 전 입금, 이 기간 몫)", &bold)?;
    r += 1;
    for x in &s.outside_in {
        write_shift(ws, r, x, &money)?;
        r += 1;
    }
    r += 1;
    ws.write_string_with_format(r, 0, "미납", &bold)?;
    r += 1;
    for u in &s.unpaid {
        ws.write_string(r, 0, &u.name)?;
        ws.write_string(r, 1, u.months.iter().map(|y| y.to_string()).collect::<Vec<_>>().join(", "))?;
        ws.write_number_with_format(r, 2, u.amount as f64, &money)?;
        r += 1;
    }
    ws.set_column_width(1, 30)?;

    wb.save(path)
}

fn write_shift(ws: &mut Worksheet, r: u32, x: &crate::report::Shift, money: &Format) -> Result<(), XlsxError> {
    ws.write_string(r, 0, &x.name)?;
    ws.write_string(r, 1, &x.paid_at)?;
    ws.write_string(r, 2, crate::util::ym_list(&x.months))?;
    ws.write_number_with_format(r, 3, x.amount as f64, money)?;
    ws.write_string(r, 4, &x.why)?;
    Ok(())
}

fn member_table(ws: &mut Worksheet, head: &str, months: &[String], rows: &[MemberMonths], bold: &Format, money: &Format) -> Result<(), XlsxError> {
    ws.write_string_with_format(0, 0, head, bold)?;
    for (i, m) in months.iter().enumerate() {
        ws.write_string_with_format(0, 1 + i as u16, m, bold)?;
    }
    let total_col = 1 + months.len() as u16;
    ws.write_string_with_format(0, total_col, "합계", bold)?;
    let mut col_sum = vec![0i64; months.len()];
    for (r, row) in rows.iter().enumerate() {
        let r = 1 + r as u32;
        ws.write_string(r, 0, &row.name)?;
        for (c, v) in row.amounts.iter().enumerate() {
            col_sum[c] += v;
            if *v != 0 {
                ws.write_number_with_format(r, 1 + c as u16, *v as f64, money)?;
            }
        }
        ws.write_number_with_format(r, total_col, row.total as f64, money)?;
    }
    let r = 1 + rows.len() as u32;
    ws.write_string_with_format(r, 0, "합계", bold)?;
    for (c, v) in col_sum.iter().enumerate() {
        ws.write_number_with_format(r, 1 + c as u16, *v as f64, money)?;
    }
    ws.write_number_with_format(r, total_col, col_sum.iter().sum::<i64>() as f64, money)?;
    Ok(())
}
