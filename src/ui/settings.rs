//! 설정: 기본·이월 기준 / 계좌 / 회원 / 회비 정책·면제 / 기초 납부 처리 / 백업·복원.

use super::*;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Basic,
    Accounts,
    Members,
    Fees,
    Opening,
    Backup,
}

/// 회원 편집 행(문자열 입력 그대로 보관).
#[derive(Clone)]
struct MemberRow {
    id: i64,
    name: String,
    alias1: String,
    alias2: String,
    join: String,
    leave: String,
    note: String,
}

pub struct SettingsScreen {
    tab: Tab,
    loaded_version: Option<u64>,
    group_name: String,
    opening_at: String,
    fee_start: String,
    include_current: bool,
    accounts: Vec<(i64, String, String, String)>,
    members: Vec<MemberRow>,
    bulk_names: String,
    new_policy: (String, String, String, String),
    new_exemption: (Option<i64>, String, String, String),
    new_opening: (Option<i64>, String, String, String),
}

impl SettingsScreen {
    pub fn new(book: &Book) -> Self {
        let mut s = SettingsScreen {
            tab: Tab::Basic,
            loaded_version: None,
            group_name: String::new(),
            opening_at: String::new(),
            fee_start: String::new(),
            include_current: false,
            accounts: Vec::new(),
            members: Vec::new(),
            bulk_names: String::new(),
            new_policy: (String::new(), String::new(), "20,000".into(), String::new()),
            new_exemption: (None, String::new(), String::new(), String::new()),
            new_opening: (None, String::new(), "20,000".into(), String::new()),
        };
        s.load(book);
        s
    }

    fn load(&mut self, book: &Book) {
        let st = &book.settings;
        self.group_name = st.group_name.clone();
        self.opening_at = if st.opening_at.starts_with("0000") { String::new() } else { st.opening_at.clone() };
        self.fee_start = st.fee_start.to_string();
        self.include_current = st.include_current_month_in_arrears;
        self.accounts = book.accounts.iter().map(|a| (a.id, a.label.clone(), won(a.opening_balance), won(a.opening_safebox))).collect();
        self.members = book
            .members
            .iter()
            .map(|m| MemberRow {
                id: m.id,
                name: m.name.clone(),
                alias1: m.alias1.clone(),
                alias2: m.alias2.clone(),
                join: m.join_ym.to_string(),
                leave: m.leave_ym.map(|y| y.to_string()).unwrap_or_default(),
                note: m.note.clone(),
            })
            .collect();
    }

    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        if self.loaded_version != Some(ctx.version) {
            self.load(&ctx.book);
            self.loaded_version = Some(ctx.version);
        }
        ui.heading("설정");
        if ctx.book.members.is_empty() {
            warning_box(ui, &["처음 사용: ① 기본·이월 기준 ② 회원 ③ 회비 정책을 입력한 뒤 [업로드]에서 거래내역을 올리세요.".to_string()]);
        }
        ui.horizontal(|ui| {
            for (t, label) in [
                (Tab::Basic, "기본 · 이월 기준"),
                (Tab::Accounts, "계좌"),
                (Tab::Members, "회원"),
                (Tab::Fees, "회비 정책 · 면제"),
                (Tab::Opening, "기초 납부 처리"),
                (Tab::Backup, "백업 · 복원"),
            ] {
                ui.selectable_value(&mut self.tab, t, label);
            }
        });
        ui.separator();
        match self.tab {
            Tab::Basic => self.basic(ui, ctx),
            Tab::Accounts => self.accounts_tab(ui, ctx),
            Tab::Members => self.members_tab(ui, ctx),
            Tab::Fees => self.fees_tab(ui, ctx),
            Tab::Opening => self.opening_tab(ui, ctx),
            Tab::Backup => backup_tab(ui, ctx),
        }
    }

    fn basic(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        egui::Grid::new("basic").num_columns(2).spacing([12.0, 10.0]).show(ui, |ui| {
            ui.label("모임 이름");
            text_input(ui, &mut self.group_name, 200.0);
            ui.end_row();
            ui.label("이월 기준 일시");
            ui.horizontal(|ui| {
                text_input(ui, &mut self.opening_at, 160.0);
                muted(ui, "yyyy-MM-dd HH:mm:ss · 이 시점 이하 거래는 \"이월 이전\"(지난 결산에 포함, 이번 결산 제외)");
            });
            ui.end_row();
            ui.label("회비 관리 시작월");
            ui.horizontal(|ui| {
                text_input(ui, &mut self.fee_start, 80.0);
                muted(ui, "yyyy-MM · 이 달부터 회비를 청구월로 보고 자동 배분");
            });
            ui.end_row();
            ui.label("미납 판정");
            ui.checkbox(&mut self.include_current, "진행 중인 달(당월) 회비도 미납에 포함");
            ui.end_row();
        });
        let opening = crate::report::assets_at(&ctx.book, &ctx.book.settings.opening_at);
        muted(ui, format!("현재 이월금(이월 기준 시점 자산): {} = 통장 {} + 세이프박스 {}", won(opening.total()), won(opening.bank), won(opening.safebox)));
        muted(ui, "통장 잔액은 거래내역의 거래후잔액으로 자동 계산됩니다. 세이프박스 잔액은 [계좌] 탭에서 입력하세요.");
        if ui.button("저장").clicked() {
            let Some(opening_at) = crate::util::normalize_at(&self.opening_at, true) else {
                ctx.error("이월 기준 일시 형식을 확인하세요 (예: 2025-12-31 23:59:59)");
                return;
            };
            let Some(fee_start) = Ym::parse(&self.fee_start) else {
                ctx.error("회비 관리 시작월 형식을 확인하세요 (예: 2026-01)");
                return;
            };
            let s = Settings { group_name: self.group_name.trim().to_string(), opening_at, fee_start, include_current_month_in_arrears: self.include_current };
            ctx.apply("기본 설정 저장", |c| db::save_settings(c, &s));
        }
    }

    fn accounts_tab(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        if self.accounts.is_empty() {
            muted(ui, "거래내역을 업로드하면 파일의 계좌번호로 자동 등록됩니다.");
            return;
        }
        let mut save = None;
        egui::Grid::new("accounts").striped(true).show(ui, |ui| {
            for h in ["계좌번호", "예금주(파일)", "표시명", "이월 통장잔액*", "이월 세이프박스잔액", ""] {
                ui.strong(h);
            }
            ui.end_row();
            for (id, label, bal, sb) in self.accounts.iter_mut() {
                let Some(a) = ctx.book.account(*id) else { continue };
                ui.label(&a.account_no);
                ui.label(&a.holder);
                text_input(ui, label, 140.0);
                text_input(ui, bal, 90.0);
                text_input(ui, sb, 90.0);
                if ui.button("저장").clicked() {
                    save = Some(Account {
                        label: label.trim().to_string(),
                        opening_balance: crate::util::parse_won(bal).unwrap_or(0),
                        opening_safebox: crate::util::parse_won(sb).unwrap_or(0),
                        ..a.clone()
                    });
                }
                ui.end_row();
            }
        });
        muted(ui, "* 이월 통장잔액은 그 계좌에 거래가 하나도 없을 때만 씁니다(보통은 거래후잔액으로 자동 계산).");
        if let Some(a) = save {
            ctx.apply("계좌 저장", |c| db::save_account(c, &a));
        }
    }

    fn members_tab(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        muted(ui, "공통 처리 이름: 개명·가족 명의 등 같은 사람으로 처리할 다른 이름(최대 2개). 입금자명·지출 내용 매칭에 함께 씁니다.");
        let mut save = None;
        let mut delete = None;
        egui::Grid::new("members").striped(false).show(ui, |ui| {
            for h in ["#", "이름", "공통 처리 이름 1", "공통 처리 이름 2", "가입월", "탈퇴월", "비고", ""] {
                ui.strong(h);
            }
            ui.end_row();
            for (i, r) in self.members.iter_mut().enumerate() {
                ui.label(format!("{}", i + 1));
                text_input(ui, &mut r.name, 80.0);
                text_input(ui, &mut r.alias1, 100.0);
                text_input(ui, &mut r.alias2, 100.0);
                text_input(ui, &mut r.join, 70.0);
                text_input(ui, &mut r.leave, 70.0);
                text_input(ui, &mut r.note, 140.0);
                ui.horizontal(|ui| {
                    if ui.small_button("저장").clicked() {
                        save = Some((i, r.clone()));
                    }
                    if r.id != 0 && ui.small_button("삭제").clicked() {
                        delete = Some(r.id);
                    }
                });
                ui.end_row();
            }
        });
        ui.horizontal(|ui| {
            if ui.button("＋ 회원 추가").clicked() {
                let join = ctx.book.settings.fee_start.to_string();
                self.members.push(MemberRow { id: 0, name: String::new(), alias1: String::new(), alias2: String::new(), join, leave: String::new(), note: String::new() });
            }
            ui.separator();
            ui.label("일괄 추가 (쉼표로 구분)");
            text_input(ui, &mut self.bulk_names, 360.0);
            if ui.button("추가").clicked() {
                let join = ctx.book.settings.fee_start;
                let base = ctx.book.members.len() as i64;
                let names: Vec<String> = self.bulk_names.split([',', '\n']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                let existing: Vec<String> = ctx.book.members.iter().map(|m| m.name.clone()).collect();
                if ctx.apply("회원 일괄 추가", |c| {
                    for (i, name) in names.iter().filter(|n| !existing.contains(n)).enumerate() {
                        db::save_member(c, &Member { id: 0, name: name.clone(), alias1: String::new(), alias2: String::new(), join_ym: join, leave_ym: None, sort_order: base + i as i64, note: String::new() })?;
                    }
                    Ok(())
                }) {
                    self.bulk_names.clear();
                }
            }
        });

        if let Some((i, r)) = save {
            let Some(join) = Ym::parse(&r.join) else {
                ctx.error("가입월은 yyyy-MM 형식입니다");
                return;
            };
            let leave = if r.leave.trim().is_empty() { None } else { Ym::parse(&r.leave) };
            if r.name.trim().is_empty() {
                ctx.error("이름을 입력하세요");
                return;
            }
            // 이름·공통 처리 이름은 회원 사이에 겹치면 안 된다
            let mine = [r.name.trim(), r.alias1.trim(), r.alias2.trim()];
            let clash = ctx.book.members.iter().filter(|m| m.id != r.id).find(|m| m.names().any(|n| mine.contains(&n.trim())));
            if let Some(m) = clash {
                ctx.error(format!("'{}' 회원의 이름/공통 처리 이름과 겹칩니다", m.name));
                return;
            }
            let m = Member {
                id: r.id,
                name: r.name.trim().into(),
                alias1: r.alias1.trim().into(),
                alias2: r.alias2.trim().into(),
                join_ym: join,
                leave_ym: leave,
                sort_order: i as i64,
                note: r.note.trim().into(),
            };
            ctx.apply("회원 저장", |c| db::save_member(c, &m));
        }
        if let Some(id) = delete {
            match db::delete_member(&ctx.conn, id) {
                Ok(true) => {
                    let _ = ctx.reprocess();
                    ctx.info("회원 삭제 완료");
                }
                Ok(false) => ctx.error("거래·정리 내역이 있는 회원은 삭제할 수 없습니다. 탈퇴월을 입력하세요."),
                Err(e) => ctx.error(format!("삭제 실패: {e}")),
            }
        }
    }

    fn fees_tab(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        ui.label(RichText::new("월회비 정책").strong());
        let mut delete_policy = None;
        egui::Grid::new("policies").striped(true).show(ui, |ui| {
            for h in ["시작월", "종료월", "월회비", "비고", ""] {
                ui.strong(h);
            }
            ui.end_row();
            for p in &ctx.book.policies {
                ui.label(p.start.to_string());
                ui.label(p.end.map(|e| e.to_string()).unwrap_or_else(|| "(계속)".into()));
                money(ui, p.amount);
                ui.label(&p.note);
                if ui.small_button("삭제").clicked() {
                    delete_policy = Some(p.id);
                }
                ui.end_row();
            }
            let (start, end, amount, note) = &mut self.new_policy;
            text_input(ui, start, 70.0);
            text_input(ui, end, 70.0);
            text_input(ui, amount, 80.0);
            text_input(ui, note, 140.0);
            if ui.small_button("추가").clicked() {
                match (Ym::parse(start), crate::util::parse_won(amount)) {
                    (Some(s), Some(a)) => {
                        let e = Ym::parse(end);
                        let overlap = ctx.book.policies.iter().any(|p| p.start <= e.unwrap_or(Ym::new(9999, 12)) && s <= p.end.unwrap_or(Ym::new(9999, 12)));
                        if overlap {
                            ctx.error("기존 정책 기간과 겹칩니다. 기존 정책의 종료월을 먼저 정리하세요.");
                        } else {
                            let n = note.clone();
                            if ctx.apply("정책 추가", |c| db::add_policy(c, s, e, a, &n)) {
                                self.new_policy = (String::new(), String::new(), "20,000".into(), String::new());
                            }
                        }
                    }
                    _ => ctx.error("시작월(yyyy-MM)과 금액을 확인하세요"),
                }
            }
            ui.end_row();
        });
        muted(ui, "맨 아래 줄에 입력하고 [추가]. 종료월을 비우면 계속 적용. 금액을 바꿀 땐 기존 정책을 지우고 기간을 나눠 다시 입력하세요.");
        if let Some(id) = delete_policy {
            ctx.apply("정책 삭제", |c| db::delete_policy(c, id));
        }

        ui.add_space(10.0);
        ui.label(RichText::new("회비 면제 기간").strong());
        let mut delete_ex = None;
        egui::Grid::new("exemptions").striped(true).show(ui, |ui| {
            for h in ["대상", "시작월", "종료월", "사유", ""] {
                ui.strong(h);
            }
            ui.end_row();
            for e in &ctx.book.exemptions {
                ui.label(e.member_id.map(|id| ctx.book.member_name(Some(id))).unwrap_or_else(|| "전체 회원".into()));
                ui.label(e.start.to_string());
                ui.label(e.end.to_string());
                ui.label(&e.reason);
                if ui.small_button("삭제").clicked() {
                    delete_ex = Some(e.id);
                }
                ui.end_row();
            }
            let (member, start, end, reason) = &mut self.new_exemption;
            member_combo(ui, "ex_member", &ctx.book, member, "전체 회원");
            text_input(ui, start, 70.0);
            text_input(ui, end, 70.0);
            text_input(ui, reason, 180.0);
            if ui.small_button("추가").clicked() {
                match (Ym::parse(start), Ym::parse(end)) {
                    (Some(s), Some(e)) if s <= e => {
                        let (m, r) = (*member, reason.clone());
                        if ctx.apply("면제 추가", |c| db::add_exemption(c, m, s, e, &r)) {
                            self.new_exemption = (None, String::new(), String::new(), String::new());
                        }
                    }
                    _ => ctx.error("시작월·종료월(yyyy-MM)을 확인하세요"),
                }
            }
            ui.end_row();
        });
        if let Some(id) = delete_ex {
            ctx.apply("면제 삭제", |c| db::delete_exemption(c, id));
        }
    }

    fn opening_tab(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        muted(ui, "이월 기준 이전에 이미 낸 회비(선납)를 거래 없이 \"납부완료\"로 표시합니다. 예) 이월 기준 전에 미리 낸 다음 해 1월분.");
        let mut delete = None;
        egui::Grid::new("opening_fees").striped(true).show(ui, |ui| {
            for h in ["회원", "귀속월", "금액", "근거", ""] {
                ui.strong(h);
            }
            ui.end_row();
            for l in ctx.book.lines.iter().filter(|l| l.source == Source::Opening) {
                ui.label(ctx.book.member_name(l.member_id));
                ui.label(l.ym.to_string());
                money(ui, l.amount);
                ui.label(&l.title);
                if let Some(s) = ctx.book.line_locked_by(l.id) {
                    ui.colored_label(TEXT_MUTED, "🔒").on_hover_text(format!("'{}' 결산에 확정됨", s.title));
                } else if ui.small_button("삭제").clicked() {
                    delete = Some(l.id);
                }
                ui.end_row();
            }
            let (member, ym, amount, title) = &mut self.new_opening;
            member_combo(ui, "op_member", &ctx.book, member, "회원 선택");
            text_input(ui, ym, 70.0);
            text_input(ui, amount, 80.0);
            text_input(ui, title, 220.0);
            if ui.small_button("추가").clicked() {
                match (*member, Ym::parse(ym), crate::util::parse_won(amount)) {
                    (Some(m), Some(y), Some(a)) if a > 0 => {
                        let t = title.clone();
                        if ctx.apply("기초 납부 추가", |c| db::add_opening_fee(c, m, y, a, &t)) {
                            self.new_opening = (None, String::new(), "20,000".into(), String::new());
                        }
                    }
                    _ => ctx.error("회원·귀속월(yyyy-MM)·금액을 확인하세요"),
                }
            }
            ui.end_row();
        });
        if let Some(id) = delete {
            ctx.apply("기초 납부 삭제", |c| db::delete_line(c, id));
        }
    }
}

fn backup_tab(ui: &mut egui::Ui, ctx: &mut Ctx) {
    ui.label(format!("DB 파일: {}", ctx.db_path.display()));
    muted(ui, "업로드 전에는 자동으로 백업됩니다.");
    ui.horizontal(|ui| {
        if ui.button("지금 백업").clicked() {
            match ctx.backup() {
                Ok(p) => ctx.info(format!("백업: {}", p.display())),
                Err(e) => ctx.error(format!("백업 실패: {e}")),
            }
        }
        if ui.button("백업에서 복원…").clicked()
            && let Some(path) = rfd::FileDialog::new().set_directory(ctx.backup_dir()).add_filter("DB", &["db"]).pick_file()
        {
            restore(ctx, &path);
        }
    });
    ui.add_space(6.0);
    let mut files: Vec<(String, u64)> = std::fs::read_dir(ctx.backup_dir())
        .map(|rd| rd.filter_map(|e| e.ok()).filter_map(|e| Some((e.file_name().to_string_lossy().to_string(), e.metadata().ok()?.len()))).collect())
        .unwrap_or_default();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    egui::Grid::new("backups").striped(true).show(ui, |ui| {
        ui.strong("백업 파일");
        ui.strong("크기");
        ui.end_row();
        for (name, size) in files.iter().take(30) {
            ui.label(name);
            ui.label(format!("{} KB", size / 1024));
            ui.end_row();
        }
    });
}

/// 현재 DB를 백업해 두고, 고른 백업 파일로 교체한 뒤 다시 연다.
fn restore(ctx: &mut Ctx, path: &Path) {
    if let Err(e) = ctx.backup() {
        ctx.error(format!("복원 전 백업 실패로 중단: {e}"));
        return;
    }
    let placeholder = match rusqlite::Connection::open_in_memory() {
        Ok(c) => c,
        Err(e) => return ctx.error(format!("복원 실패: {e}")),
    };
    drop(std::mem::replace(&mut ctx.conn, placeholder));
    let copied = std::fs::copy(path, &ctx.db_path).map_err(|e| e.to_string());
    match db::open(&ctx.db_path) {
        Ok(conn) => {
            ctx.conn = conn;
            let _ = ctx.reload();
            match copied {
                Ok(_) => ctx.info(format!("복원 완료: {}", path.display())),
                Err(e) => ctx.error(format!("복원 실패(기존 DB 유지): {e}")),
            }
        }
        Err(e) => ctx.error(format!("DB를 다시 열지 못했습니다: {e}")),
    }
}

