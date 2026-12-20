//! 화면 공통: 앱 상태(Ctx), 색상, 작은 위젯, 회비 배분 수정 창.

pub mod expense;
pub mod review;
pub mod safebox;
pub mod settings;
pub mod settle;
pub mod status;
pub mod txs;
pub mod upload;

use crate::model::*;
use crate::util::{Ym, won, ym_list};
use crate::{db, process};
use eframe::egui::{self, Color32, RichText};
use rusqlite::Connection;
use std::path::PathBuf;

pub const GREEN: Color32 = Color32::from_rgb(214, 240, 220);
pub const BLUE: Color32 = Color32::from_rgb(217, 232, 255);
pub const RED: Color32 = Color32::from_rgb(255, 214, 214);
pub const GRAY: Color32 = Color32::from_rgb(238, 239, 242);
pub const HATCH: Color32 = Color32::from_rgb(226, 226, 226);
pub const TEXT_OK: Color32 = Color32::from_rgb(29, 122, 58);
pub const TEXT_WARN: Color32 = Color32::from_rgb(178, 94, 0);
pub const TEXT_ERR: Color32 = Color32::from_rgb(194, 34, 34);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(120, 126, 134);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Status,
    Upload,
    Review,
    Txs,
    Expense,
    Safebox,
    Settle,
    Settings,
}

/// 모든 화면이 공유하는 상태: DB 연결, 메모리에 올린 장부, 알림, 공용 대화상자.
pub struct Ctx {
    pub conn: Connection,
    pub db_path: PathBuf,
    pub book: Book,
    /// 장부를 다시 읽을 때마다 증가 — 화면별 계산 캐시 무효화용.
    pub version: u64,
    pub toast: Option<(String, bool)>,
    pub goto: Option<Screen>,
    pub alloc_editor: Option<AllocEditor>,
}

impl Ctx {
    pub fn new(conn: Connection, db_path: PathBuf) -> rusqlite::Result<Self> {
        let book = db::load_book(&conn)?;
        Ok(Ctx { conn, db_path, book, version: 0, toast: None, goto: None, alloc_editor: None })
    }

    pub fn info(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), false));
    }

    pub fn error(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), true));
    }

    /// 변경 → 선처리 다시 실행 → 장부 다시 읽기.
    pub fn apply(&mut self, what: &str, change: impl FnOnce(&Connection) -> rusqlite::Result<()>) -> bool {
        let result = change(&self.conn).and_then(|_| self.reprocess());
        match result {
            Ok(()) => {
                self.info(format!("{what} 완료"));
                true
            }
            Err(e) => {
                self.error(format!("{what} 실패: {e}"));
                false
            }
        }
    }

    pub fn reprocess(&mut self) -> rusqlite::Result<()> {
        process::run(&mut self.conn)?;
        self.reload()
    }

    pub fn reload(&mut self) -> rusqlite::Result<()> {
        self.book = db::load_book(&self.conn)?;
        self.version += 1;
        Ok(())
    }

    pub fn backup_dir(&self) -> PathBuf {
        self.db_path.with_file_name("backup")
    }

    /// DB 백업(파일 1개). 업로드 전 자동 호출.
    pub fn backup(&self) -> Result<PathBuf, String> {
        let dir = self.backup_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(format!("chungwonmon_{}.db", chrono::Local::now().format("%Y%m%d_%H%M%S")));
        self.conn
            .execute("VACUUM INTO ?1", [path.to_string_lossy().as_ref()])
            .map_err(|e| e.to_string())?;
        Ok(path)
    }

    /// 확정된 결산 기간의 거래면 수정 불가 사유.
    pub fn lock_reason(&self, tx_at: &str) -> Option<String> {
        self.book.locked_by(tx_at).map(|s| format!("'{}' 결산에 확정된 거래입니다 — 수정하려면 그 결산을 확정 해제하세요", s.title))
    }
}

// ───────── 작은 위젯 ─────────

pub fn money(ui: &mut egui::Ui, n: i64) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(won(n)));
}

pub fn money_strong(ui: &mut egui::Ui, n: i64) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(won(n)).strong()));
}

pub fn muted(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).color(TEXT_MUTED).size(12.5));
}

pub fn card(ui: &mut egui::Ui, title: &str, value: &str, sub: &str, value_color: Option<Color32>) {
    egui::Frame::group(ui.style()).fill(Color32::WHITE).inner_margin(10).show(ui, |ui| {
        ui.set_min_width(170.0);
        ui.vertical(|ui| {
            ui.label(RichText::new(title).color(TEXT_MUTED).size(12.5));
            let mut v = RichText::new(value).size(20.0).strong();
            if let Some(c) = value_color {
                v = v.color(c);
            }
            ui.label(v);
            if !sub.is_empty() {
                ui.label(RichText::new(sub).color(TEXT_MUTED).size(11.5));
            }
        });
    });
}

pub fn warning_box(ui: &mut egui::Ui, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    egui::Frame::group(ui.style()).fill(Color32::from_rgb(255, 248, 225)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        for l in lines {
            ui.label(RichText::new(format!("⚠ {l}")).color(TEXT_WARN));
        }
    });
}

pub fn member_combo(ui: &mut egui::Ui, id_salt: impl egui::AsIdSalt, book: &Book, value: &mut Option<i64>, none_label: &str) {
    let text = value.and_then(|id| book.member(id)).map(|m| m.name.clone()).unwrap_or_else(|| none_label.to_string());
    egui::ComboBox::from_id_salt(id_salt).selected_text(text).width(110.0).show_ui(ui, |ui| {
        ui.selectable_value(value, None, none_label);
        for m in &book.members {
            ui.selectable_value(value, Some(m.id), &m.name);
        }
    });
}

pub fn year_combo(ui: &mut egui::Ui, id_salt: &str, year: &mut i32, years: &[i32]) {
    egui::ComboBox::from_id_salt(id_salt).selected_text(format!("{year}년")).width(80.0).show_ui(ui, |ui| {
        for y in years {
            ui.selectable_value(year, *y, format!("{y}년"));
        }
    });
}

/// 화면에서 고를 연도: 회비 관리 시작 연도 ~ 마지막 거래 연도(+1).
pub fn year_options(book: &Book) -> Vec<i32> {
    let first = book.settings.fee_start.year.min(Ym::parse(&crate::util::today()).map(|y| y.year).unwrap_or(2026));
    let last = book.txs.last().map(|t| Ym::of(&t.at).year).unwrap_or(first).max(Ym::parse(&crate::util::today()).map(|y| y.year).unwrap_or(first));
    (first..=last + 1).collect()
}

/// 폭 고정 한 줄 입력(표 안에서도 지정한 폭을 지키도록 크기를 강제).
pub fn text_input(ui: &mut egui::Ui, value: &mut String, width: f32) -> egui::Response {
    ui.add_sized([width, 24.0], egui::TextEdit::singleline(value))
}

// ───────── 회비 배분 수정 창(여러 화면 공용) ─────────

pub struct AllocEditor {
    pub tx_id: i64,
    /// (귀속월 "yyyy-MM", 금액)
    pub rows: Vec<(String, String)>,
    pub error: String,
}

impl AllocEditor {
    pub fn open(book: &Book, tx_id: i64) -> Self {
        let rows = book
            .lines_of_tx(tx_id)
            .filter(|l| l.line_type == LineType::Fee)
            .map(|l| (l.ym.to_string(), won(l.amount)))
            .collect();
        AllocEditor { tx_id, rows, error: String::new() }
    }

    /// 메모 해석 제안으로 채운 편집기.
    pub fn with_months(book: &Book, tx_id: i64, months: &[Ym]) -> Self {
        let amount = book.tx(tx_id).map(|t| t.amount).unwrap_or(0);
        let ids: Vec<i64> = (0..months.len() as i64).collect();
        let rows = process::split_evenly(amount, &ids).into_iter().map(|(i, a)| (months[i as usize].to_string(), won(a))).collect();
        AllocEditor { tx_id, rows, error: String::new() }
    }
}

/// 배분 수정 창. 저장하면 줄을 잠근 수동 배분으로 바꾼다.
pub fn show_alloc_editor(ctx: &mut Ctx, egui_ctx: &egui::Context) {
    // 편집기를 잠시 꺼내서 ctx(장부)와 따로 빌린다.
    let Some(mut ed) = ctx.alloc_editor.take() else { return };
    let Some(tx) = ctx.book.tx(ed.tx_id).cloned() else { return };
    let member_id = ctx.book.state(tx.id).and_then(|s| s.member_id);
    let locked = ctx.lock_reason(&tx.at);
    let mut close = false;
    let mut save = false;

    let resp = egui::Modal::new(egui::Id::unique("alloc_editor")).show(egui_ctx, |ui| {
        ui.set_width(460.0);
        ui.heading("회비 배분 수정");
        ui.label(format!("{} · {} · {}원", tx.at, tx.content, won(tx.amount)));
        if !tx.memo.is_empty() {
            muted(ui, format!("메모: {}", tx.memo));
        }
        if let Some(w) = &locked {
            ui.colored_label(TEXT_WARN, format!("🔒 {w}"));
        }
        ui.separator();
        let mut remove = None;
        egui::Grid::new("alloc_rows").num_columns(3).striped(true).show(ui, |ui| {
            ui.label("귀속월 (yyyy-MM)");
            ui.label("금액");
            ui.label("");
            ui.end_row();
            for (i, (ym, amt)) in ed.rows.iter_mut().enumerate() {
                text_input(ui, ym, 90.0);
                text_input(ui, amt, 90.0);
                if ui.button("－").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
        if let Some(i) = remove {
            ed.rows.remove(i);
        }
        let sum: i64 = ed.rows.iter().filter_map(|(_, a)| crate::util::parse_won(a)).sum();
        ui.horizontal(|ui| {
            if ui.button("＋ 줄 추가").clicked() {
                let next = ed.rows.last().and_then(|(y, _)| Ym::parse(y)).map(|y| y.next()).unwrap_or(Ym::of(&tx.at));
                ed.rows.push((next.to_string(), won(ctx.book.policy_amount(next))));
            }
            let (c, t) = if sum == tx.amount {
                (TEXT_OK, format!("합계 {} = 거래금액 ✓", won(sum)))
            } else {
                (TEXT_ERR, format!("합계 {} ≠ 거래금액 {}", won(sum), won(tx.amount)))
            };
            ui.colored_label(c, t);
        });
        muted(ui, "저장하면 이 배분은 잠기고(재계산해도 유지), 같은 회원의 나머지 자동 배분이 다시 계산됩니다.");
        if !ed.error.is_empty() {
            ui.colored_label(TEXT_ERR, &ed.error);
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.add_enabled(sum == tx.amount && locked.is_none(), egui::Button::new("저장 (잠금)")).clicked() {
                save = true;
            }
            if ui.button("취소").clicked() {
                close = true;
            }
        });
    });

    if save {
        let parsed: Option<Vec<Line>> = ed
            .rows
            .iter()
            .map(|(ym, amt)| {
                let (ym, amount) = (Ym::parse(ym)?, crate::util::parse_won(amt).filter(|a| *a > 0)?);
                Some(Line {
                    id: 0,
                    tx_id: Some(tx.id),
                    account_id: Some(tx.account_id),
                    line_type: LineType::Fee,
                    member_id,
                    ym,
                    amount,
                    kind: None,
                    title: "회비".into(),
                    source: Source::Manual,
                    locked: true,
                })
            })
            .collect();
        match parsed {
            Some(lines) => {
                if !ctx.apply("배분 수정", |c| db::replace_tx_lines(c, tx.id, &lines)) {
                    ctx.alloc_editor = Some(ed);
                }
            }
            None => {
                ed.error = "귀속월(yyyy-MM)과 금액을 확인하세요".into();
                ctx.alloc_editor = Some(ed);
            }
        }
    } else if !close && !resp.should_close() {
        ctx.alloc_editor = Some(ed);
    }
}
