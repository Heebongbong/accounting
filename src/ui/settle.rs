//! 결산: 기간 결산 계산, 결산 확정(DB 스냅샷, 파일 없음), 버튼을 누를 때만 파일 저장.

use super::*;
use crate::export;
use crate::report::{self, Settlement};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Fee,
    Shift,
    Expense,
    Cash,
    Unpaid,
    Carry,
    Text,
}

pub struct SettleScreen {
    year: i32,
    from: String,
    to: String,
    tab: Tab,
    title: String,
    remarks: String,
    cache: Option<((i32, String, String, u64), Settlement)>,
    confirm: Option<ConfirmDialog>,
    view: Option<i64>,
    unconfirm: Option<i64>,
}

struct ConfirmDialog {
    title: String,
    kind: SettlementKind,
    remarks: String,
}

impl SettleScreen {
    pub fn new(book: &Book) -> Self {
        let year = Ym::of(&crate::util::now_at()).year;
        let mut s = SettleScreen {
            year,
            from: String::new(),
            to: String::new(),
            tab: Tab::Fee,
            title: String::new(),
            remarks: "입출금 세부내역은 엑셀파일 참고.".into(),
            cache: None,
            confirm: None,
            view: None,
            unconfirm: None,
        };
        s.set_year(book, year);
        s
    }

    /// 연간 기본 기간: 직전 연말 확정 마감 또는 이월 기준 ~ 12/31.
    fn year_start(book: &Book, year: i32) -> String {
        let jan1 = format!("{year}-01-01 00:00:00");
        let prev_cutoff = report::latest_year_end(book, year).map(|s| s.cutoff_at.clone());
        let opening = &book.settings.opening_at;
        let start = prev_cutoff.unwrap_or_else(|| if Ym::of(opening).year >= year - 1 && opening.as_str() < jan1.as_str() { opening.clone() } else { jan1.clone() });
        start[..10].to_string()
    }

    fn set_year(&mut self, book: &Book, year: i32) {
        self.year = year;
        self.from = Self::year_start(book, year);
        self.to = format!("{year}-12-31");
        self.title = format!("{year}년 결산");
    }

    fn quick(&mut self, book: &Book, label: &str) {
        let y = self.year;
        let start = Self::year_start(book, y);
        let (from, to, title) = match label {
            "연간" => (start, format!("{y}-12-31"), format!("{y}년 결산")),
            "상반기" => (start, format!("{y}-06-30"), format!("{y}년 전반기 결산")),
            "하반기" => (format!("{y}-07-01"), format!("{y}-12-31"), format!("{y}년 후반기 결산")),
            "1분기" => (start, format!("{y}-03-31"), format!("{y}년 1분기 결산")),
            "2분기" => (format!("{y}-04-01"), format!("{y}-06-30"), format!("{y}년 2분기 결산")),
            "3분기" => (format!("{y}-07-01"), format!("{y}-09-30"), format!("{y}년 3분기 결산")),
            _ => (format!("{y}-10-01"), format!("{y}-12-31"), format!("{y}년 4분기 결산")),
        };
        self.from = from;
        self.to = to;
        self.title = title;
    }

    fn settlement(&mut self, ctx: &Ctx) -> Option<Settlement> {
        // 결산 범위는 (from, to] — 시작일 0시 거래도 들어가게 1초 앞에서 시작
        let from = prev_second(&crate::util::normalize_at(&self.from, false)?);
        let to = crate::util::normalize_at(&self.to, true)?;
        let key = (self.year, from.clone(), to.clone(), ctx.version);
        if self.cache.as_ref().map(|(k, _)| k) != Some(&key) {
            self.cache = Some((key, report::settle(&ctx.book, self.year, &from, &to)));
        }
        self.cache.as_ref().map(|(_, s)| s.clone())
    }

    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        ui.heading("결산");
        let years = year_options(&ctx.book);
        ui.horizontal(|ui| {
            ui.label("결산 연도");
            let before = self.year;
            year_combo(ui, "settle_year", &mut self.year, &years);
            if self.year != before {
                let y = self.year;
                self.set_year(&ctx.book, y);
            }
            ui.label("기간");
            text_input(ui, &mut self.from, 90.0);
            ui.label("~");
            text_input(ui, &mut self.to, 90.0);
            for q in ["연간", "상반기", "하반기", "1분기", "2분기", "3분기", "4분기"] {
                if ui.small_button(q).clicked() {
                    let book = ctx.book.clone();
                    self.quick(&book, q);
                }
            }
        });
        let Some(s) = self.settlement(ctx) else {
            ui.colored_label(TEXT_ERR, "기간을 yyyy-MM-dd 형식으로 입력하세요");
            return;
        };

        ui.horizontal(|ui| {
            ui.label("제목");
            text_input(ui, &mut self.title, 180.0);
            ui.label("비고");
            text_input(ui, &mut self.remarks, 260.0);
        });
        ui.horizontal(|ui| {
            if ui.button("텍스트 복사").clicked() {
                ui.ctx().copy_text(report::settlement_text(&s, &self.title, &self.remarks));
                ctx.info("결산 텍스트를 클립보드에 복사했습니다");
            }
            if ui.button("텍스트 파일 저장…").clicked() {
                save_txt(ctx, &s, &self.title, &self.remarks);
            }
            if ui.button("엑셀 파일 저장…").clicked() {
                save_xlsx(ctx, &s, &self.title, &self.remarks);
            }
            if ui.button(RichText::new("결산 확정").strong()).clicked() {
                self.confirm = Some(ConfirmDialog {
                    title: self.title.clone(),
                    kind: if self.to.ends_with("12-31") { SettlementKind::YearEnd } else { SettlementKind::Interim },
                    remarks: self.remarks.clone(),
                });
            }
            muted(ui, "확정 = 마감 거래까지의 결과를 DB에 고정 (파일은 만들지 않음)");
        });
        warning_box(ui, &s.warnings);

        ui.horizontal(|ui| {
            card(ui, "이월금", &won(s.opening), &s.opening_note, None);
            card(ui, "총 입금", &won(s.flows.total_in()), &format!("회비 {} · 이자 {}", won(s.flows.fee), won(s.flows.bank_interest + s.flows.safebox_interest)), None);
            card(ui, "총 지출", &won(s.flows.total_out()), "이체취소·박스 이동 제외", None);
            let (sub, color) = if s.balance_ok() { ("실제 잔액과 일치 ✓".to_string(), TEXT_OK) } else { (format!("실제 {}와 {} 차이", won(s.actual.total()), won(s.actual.total() - s.closing)), TEXT_ERR) };
            card(ui, "총액 (기말 총자산)", &won(s.closing), &sub, Some(color));
            card(ui, "회비 결산 (귀속)", &won(s.fee_total), &format!("{}~{} 몫", s.months.first().map(|y| y.to_string()).unwrap_or_default(), s.months.last().map(|y| y.to_string()).unwrap_or_default()), None);
        });

        self.confirmed_list(ui, ctx);

        ui.horizontal(|ui| {
            for (t, label) in [
                (Tab::Fee, "회비 결산 (귀속)"),
                (Tab::Shift, "결측·제외 / 기간 밖"),
                (Tab::Expense, "지출 결산"),
                (Tab::Cash, "자금 결산 · 검증"),
                (Tab::Unpaid, "미납 · 선납"),
                (Tab::Carry, "전년도 미납 이월"),
                (Tab::Text, "텍스트 미리보기"),
            ] {
                ui.selectable_value(&mut self.tab, t, label);
            }
        });
        ui.separator();
        match self.tab {
            Tab::Fee => fee_table(ui, &s),
            Tab::Shift => shift_tab(ui, &s),
            Tab::Expense => expense_tab(ui, &s),
            Tab::Cash => cash_tab(ui, &s),
            Tab::Unpaid => unpaid_tab(ui, &s),
            Tab::Carry => carry_tab(ui, &s),
            Tab::Text => {
                let mut text = report::settlement_text(&s, &self.title, &self.remarks);
                ui.add(egui::TextEdit::multiline(&mut text).font(egui::TextStyle::Monospace).desired_width(640.0).desired_rows(24).interactive(false));
            }
        }

        self.confirm_dialog(ui, ctx, &s);
        self.view_dialog(ui, ctx);
        self.unconfirm_dialog(ui, ctx);
    }

    fn confirmed_list(&mut self, ui: &mut egui::Ui, ctx: &Ctx) {
        if ctx.book.settlements.is_empty() {
            return;
        }
        egui::Frame::group(ui.style()).fill(Color32::WHITE).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("확정된 결산").strong());
            egui::Grid::new("confirmed").striped(true).show(ui, |ui| {
                for h in ["제목", "종류", "기간", "마감 거래", "총액", "미납", "확정일", ""] {
                    ui.strong(h);
                }
                ui.end_row();
                for r in &ctx.book.settlements {
                    ui.label(&r.title);
                    ui.label(r.kind.label());
                    ui.label(format!("{} ~ {}", &r.date_from[..10], &r.date_to[..10]));
                    ui.label(&r.cutoff_at);
                    money(ui, r.closing);
                    money(ui, r.unpaid_total);
                    ui.label(&r.created_at[..10]);
                    ui.horizontal(|ui| {
                        if ui.small_button("보기").clicked() {
                            self.view = Some(r.id);
                        }
                        if ui.small_button("해제").clicked() {
                            self.unconfirm = Some(r.id);
                        }
                    });
                    ui.end_row();
                }
            });
        });
    }

    fn confirm_dialog(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx, s: &Settlement) {
        let Some(d) = self.confirm.as_mut() else { return };
        let mut ok = false;
        let mut cancel = false;
        let resp = egui::Modal::new(egui::Id::unique("confirm_settle")).show(ui.ctx(), |ui| {
            ui.set_width(520.0);
            ui.heading("결산 확정");
            egui::Grid::new("confirm_grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label("제목");
                text_input(ui, &mut d.title, 240.0);
                ui.end_row();
                ui.label("종류");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut d.kind, SettlementKind::YearEnd, format!("연말 확정 ({}년 이월 기준)", s.year + 1));
                    ui.radio_value(&mut d.kind, SettlementKind::Interim, "중간 기록");
                });
                ui.end_row();
                ui.label("기간");
                ui.label(format!("{} ~ {}", &s.from_at[..10], &s.to_at[..10]));
                ui.end_row();
                ui.label("마감 거래");
                ui.label(RichText::new(&s.cutoff_at).strong());
                ui.end_row();
                ui.label("총액");
                ui.label(RichText::new(won(s.closing)).strong());
                ui.end_row();
                ui.label("미납");
                ui.label(won(s.unpaid_total));
                ui.end_row();
                ui.label("비고");
                text_input(ui, &mut d.remarks, 320.0);
                ui.end_row();
            });
            muted(ui, "마감 거래까지의 결과를 DB에 고정합니다. 이후 거래는 다음 결산으로 넘어갑니다.");
            muted(ui, "확정 후 미납금이 들어와도 다시 확정할 필요 없습니다 — 다음 결산에서 '전년도 미납 수납'으로 정리됩니다.");
            muted(ui, "파일은 만들지 않습니다. 필요할 때 [텍스트 파일 저장] / [엑셀 파일 저장]을 누르세요.");
            muted(ui, "마감 거래까지의 데이터(거래 분류·회비 배분·지출·기초 납부)와 이 결산에 들어간 세이프박스 이자는 잠겨서 수정할 수 없습니다(확정 해제 시 풀림). 아직 입력하지 않은 세이프박스 이자는 다음 결산에 들어갑니다.");
            if !s.warnings.is_empty() {
                ui.colored_label(TEXT_WARN, format!("⚠ 경고 {}건이 있습니다 — 확인 후 확정하세요", s.warnings.len()));
            }
            // 같은 연도의 연말 확정은 하나만
            let duplicate = d.kind == SettlementKind::YearEnd
                && ctx.book.settlements.iter().any(|r| r.kind == SettlementKind::YearEnd && Ym::of(&r.date_to).year == s.year);
            if duplicate {
                ui.colored_label(TEXT_ERR, format!("{}년 연말 확정이 이미 있습니다 — 기존 확정을 해제한 뒤 다시 확정하세요.", s.year));
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(!duplicate, egui::Button::new(RichText::new("확정").strong())).clicked() {
                    ok = true;
                }
                if ui.button("취소").clicked() {
                    cancel = true;
                }
            });
        });
        if ok {
            let d = self.confirm.take().expect("dialog");
            let snapshot = serde_json::to_string(s).unwrap_or_default();
            let s = s.clone();
            let year = self.year;
            ctx.apply("결산 확정", |c| {
                db::insert_settlement(
                    c,
                    &db::SettlementRecord {
                        title: &d.title,
                        kind: d.kind,
                        year,
                        date_from: &s.from_at,
                        date_to: &s.to_at,
                        cutoff_at: &s.cutoff_at,
                        opening: s.opening,
                        total_in: s.flows.total_in(),
                        total_out: s.flows.total_out(),
                        closing: s.closing,
                        unpaid_total: s.unpaid_total,
                        remarks: &d.remarks,
                        snapshot: &snapshot,
                        bound_line_ids: &s.bound_line_ids,
                    },
                )
            });
        } else if cancel || resp.should_close() {
            self.confirm = None;
        }
    }

    fn view_dialog(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        let Some(id) = self.view else { return };
        let Some(row) = ctx.book.settlements.iter().find(|r| r.id == id).cloned() else {
            self.view = None;
            return;
        };
        let snap: Option<Settlement> = serde_json::from_str(&row.snapshot).ok();
        let mut close = false;
        let resp = egui::Modal::new(egui::Id::unique("view_settle")).show(ui.ctx(), |ui| {
            ui.set_width(620.0);
            ui.heading(format!("{} ({})", row.title, row.kind.label()));
            muted(ui, format!("마감 거래 {} · 확정일 {}", row.cutoff_at, row.created_at));
            match &snap {
                Some(s) => {
                    let mut text = report::settlement_text(s, &row.title, &row.remarks);
                    egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                        ui.add(egui::TextEdit::multiline(&mut text).font(egui::TextStyle::Monospace).desired_width(600.0).interactive(false));
                    });
                    ui.horizontal(|ui| {
                        if ui.button("텍스트 복사").clicked() {
                            ui.ctx().copy_text(text.clone());
                            ctx.info("복사했습니다");
                        }
                        if ui.button("텍스트 파일 저장…").clicked() {
                            save_txt(ctx, s, &row.title, &row.remarks);
                        }
                        if ui.button("엑셀 파일 저장…").clicked() {
                            save_xlsx(ctx, s, &row.title, &row.remarks);
                        }
                        if ui.button("닫기").clicked() {
                            close = true;
                        }
                    });
                }
                None => {
                    ui.colored_label(TEXT_ERR, "스냅샷을 읽을 수 없습니다");
                    if ui.button("닫기").clicked() {
                        close = true;
                    }
                }
            }
        });
        if close || resp.should_close() {
            self.view = None;
        }
    }

    fn unconfirm_dialog(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        let Some(id) = self.unconfirm else { return };
        let title = ctx.book.settlements.iter().find(|r| r.id == id).map(|r| r.title.clone()).unwrap_or_default();
        let mut ok = false;
        let mut cancel = false;
        let resp = egui::Modal::new(egui::Id::unique("unconfirm")).show(ui.ctx(), |ui| {
            ui.set_width(440.0);
            ui.heading("확정 해제");
            ui.label(format!("'{title}' 확정을 해제합니다."));
            ui.colored_label(TEXT_WARN, "연말 확정이면 다음 해 이월금이 다시 계산되어 바뀔 수 있습니다. 데이터를 고친 뒤 다시 확정하세요.");
            ui.horizontal(|ui| {
                if ui.button("해제").clicked() {
                    ok = true;
                }
                if ui.button("취소").clicked() {
                    cancel = true;
                }
            });
        });
        if ok {
            self.unconfirm = None;
            ctx.apply("확정 해제", |c| db::delete_settlement(c, id));
        } else if cancel || resp.should_close() {
            self.unconfirm = None;
        }
    }
}

/// "yyyy-MM-dd HH:mm:ss" 1초 전 — 시작일 0시 거래도 (from, to] 범위에 들어가게.
fn prev_second(at: &str) -> String {
    chrono::NaiveDateTime::parse_from_str(at, "%Y-%m-%d %H:%M:%S")
        .map(|d| (d - chrono::Duration::seconds(1)).format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|_| at.to_string())
}

fn file_dialog(name: &str, ext: &str, label: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_file_name(format!("{name}.{ext}")).add_filter(label, &[ext]).save_file()
}

fn save_txt(ctx: &mut Ctx, s: &Settlement, title: &str, remarks: &str) {
    if let Some(p) = file_dialog(title, "txt", "텍스트") {
        match export::save_txt(&p, s, title, remarks) {
            Ok(()) => ctx.info(format!("저장: {}", p.display())),
            Err(e) => ctx.error(format!("저장 실패: {e}")),
        }
    }
}

fn save_xlsx(ctx: &mut Ctx, s: &Settlement, title: &str, remarks: &str) {
    if let Some(p) = file_dialog(title, "xlsx", "엑셀") {
        match export::save_xlsx(&p, s, title, remarks) {
            Ok(()) => ctx.info(format!("저장: {}", p.display())),
            Err(e) => ctx.error(format!("저장 실패: {e}")),
        }
    }
}

fn fee_table(ui: &mut egui::Ui, s: &Settlement) {
    muted(ui, "입금일이 아니라 \"몇 월 몫인지\"로 집계합니다(종료일까지 들어온 돈만). 다른 기간 몫은 [결측·제외 / 기간 밖] 탭에 따로 표시됩니다.");
    let limit = s.unpaid.iter().flat_map(|u| u.months.iter()).max().copied();
    egui::Grid::new("fee_table").striped(true).show(ui, |ui| {
        ui.strong("회원");
        for ym in &s.months {
            ui.strong(format!("{}월", ym.month));
        }
        ui.strong("합계");
        ui.end_row();
        let mut col = vec![0i64; s.months.len()];
        for r in &s.fee_table {
            ui.label(&r.name);
            let unpaid: Vec<Ym> = s.unpaid.iter().filter(|u| u.name == r.name).flat_map(|u| u.months.clone()).collect();
            for (i, v) in r.amounts.iter().enumerate() {
                col[i] += v;
                if *v > 0 {
                    money(ui, *v);
                } else if unpaid.contains(&s.months[i]) {
                    ui.colored_label(TEXT_ERR, "미납");
                } else {
                    ui.colored_label(TEXT_MUTED, if limit.is_some_and(|l| s.months[i] <= l) { "-" } else { "" });
                }
            }
            money_strong(ui, r.total);
            ui.end_row();
        }
        ui.strong("합계");
        for v in col {
            money_strong(ui, v);
        }
        money_strong(ui, s.fee_total);
        ui.end_row();
    });
}

fn shift_grid(ui: &mut egui::Ui, id: &str, rows: &[report::Shift], empty: &str) {
    if rows.is_empty() {
        muted(ui, empty);
        return;
    }
    egui::Grid::new(id).striped(true).show(ui, |ui| {
        for h in ["회원", "입금일", "귀속월", "금액", "사유"] {
            ui.strong(h);
        }
        ui.end_row();
        for r in rows {
            ui.label(&r.name);
            ui.label(&r.paid_at[..10]);
            ui.label(ym_list(&r.months));
            money(ui, r.amount);
            ui.label(&r.why);
            ui.end_row();
        }
        ui.strong("합계");
        ui.label("");
        ui.label("");
        money_strong(ui, rows.iter().map(|r| r.amount).sum());
        ui.end_row();
    });
}

fn shift_tab(ui: &mut egui::Ui, s: &Settlement) {
    ui.label(RichText::new("결측·제외 — 기간 안에 입금됐지만 이 기간 몫이 아닌 회비 (회비 결산에서 제외, 자금 결산엔 포함)").strong());
    shift_grid(ui, "excluded", &s.excluded, "해당 없음. 예) 1월에 낸 작년 12월분, 12월에 낸 다음 해 선납분이 여기에 표시됩니다.");
    ui.add_space(8.0);
    ui.label(RichText::new("기간 밖 수납 반영 — 기간 전에 입금됐지만 이 기간 몫인 회비 (회비 결산에 포함)").strong());
    shift_grid(ui, "outside", &s.outside_in, "해당 없음");
    ui.add_space(8.0);
    ui.label(RichText::new("결산에서 빠진 거래").strong());
    if s.removed.is_empty() {
        muted(ui, "없음");
    }
    egui::Grid::new("removed").striped(true).show(ui, |ui| {
        for r in &s.removed {
            ui.label(&r.at);
            ui.label(&r.content);
            money(ui, r.amount);
            ui.label(&r.why);
            ui.end_row();
        }
    });
}

fn expense_tab(ui: &mut egui::Ui, s: &Settlement) {
    egui::Grid::new("settle_exp").striped(true).show(ui, |ui| {
        for h in ["출금일", "귀속월", "분류", "수혜자", "사유", "금액"] {
            ui.strong(h);
        }
        ui.end_row();
        for e in &s.expenses {
            ui.label(&e.at[..10]);
            ui.label(e.ym.to_string());
            ui.label(&e.kind);
            ui.label(&e.beneficiary);
            ui.label(&e.title);
            money(ui, e.amount);
            ui.end_row();
        }
        ui.strong("합계");
        for _ in 0..4 {
            ui.label("");
        }
        money_strong(ui, s.flows.expense);
        ui.end_row();
    });
}

fn cash_tab(ui: &mut egui::Ui, s: &Settlement) {
    let f = &s.flows;
    egui::Grid::new("cash").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
        let rows: Vec<(&str, i64)> = vec![
            ("이월금", s.opening),
            ("+ 회비 입금 (입금일 기준)", f.fee),
            ("+ 통장 이자", f.bank_interest),
            ("+ 세이프박스 이자", f.safebox_interest),
            ("+ 기타 입금", f.other_in),
            ("+ 미분류 입금", f.unknown_in),
            ("− 지출", f.expense),
            ("− 미분류 출금", f.unknown_out),
        ];
        for (k, v) in rows {
            if v == 0 && (k.contains("미분류") || k.contains("기타")) {
                continue;
            }
            ui.label(k);
            money(ui, v);
            ui.end_row();
        }
        ui.strong("= 기말 총자산");
        money_strong(ui, s.closing);
        ui.end_row();
    });
    ui.add_space(8.0);
    let (c1, t1) = if s.balance_ok() { (TEXT_OK, "✓ 일치") } else { (TEXT_ERR, "✗ 불일치") };
    ui.colored_label(c1, format!("[잔액 검증] 실제 = 통장 {} + 세이프박스 {} = {}   {t1}", won(s.actual.bank), won(s.actual.safebox), won(s.actual.total())));
    let (c2, t2) = if s.link_ok { (TEXT_OK, "✓") } else { (TEXT_ERR, "✗") };
    ui.colored_label(
        c2,
        format!(
            "[연결 검증] 회비 입금 {} = 회비 결산 {} − 기간 밖 수납 {} + 결측·제외 {}   {t2}",
            won(f.fee),
            won(s.fee_total),
            won(s.outside_total()),
            won(s.excluded_total())
        ),
    );
}

fn unpaid_tab(ui: &mut egui::Ui, s: &Settlement) {
    egui::Grid::new("unpaid").striped(true).show(ui, |ui| {
        for h in ["회원", "미납 월", "개월", "금액"] {
            ui.strong(h);
        }
        ui.end_row();
        for u in &s.unpaid {
            ui.label(&u.name);
            ui.label(u.months.iter().map(|y| format!("{}월", y.month)).collect::<Vec<_>>().join(", "));
            money(ui, u.months.len() as i64);
            money(ui, u.amount);
            ui.end_row();
        }
        ui.strong("합계");
        ui.label("");
        ui.label("");
        money_strong(ui, s.unpaid_total);
        ui.end_row();
    });
    if !s.unpaid_note.is_empty() {
        muted(ui, &s.unpaid_note);
    }
    ui.add_space(8.0);
    ui.label(RichText::new("선납 현황 (종료일 이후 몫을 미리 낸 회원)").strong());
    if s.prepaid.is_empty() {
        muted(ui, "없음");
    }
    for p in &s.prepaid {
        ui.label(format!("{}: {} ~ {} ({})", p.name, p.months.first().map(|y| y.to_string()).unwrap_or_default(), p.months.last().map(|y| y.to_string()).unwrap_or_default(), won(p.amount)));
    }
}

fn carry_tab(ui: &mut egui::Ui, s: &Settlement) {
    if s.carry_source.is_empty() {
        muted(ui, "직전 연말 확정 결산이 없습니다. 연말에 [결산 확정](연말 확정)을 하면 다음 해 결산에서 그때의 미납이 여기에 이월되어 해소 여부가 표시됩니다.");
        return;
    }
    muted(ui, format!("직전 연말 확정 결산 '{}'의 미납 목록과 이후 수납 여부입니다. 확정 결산은 고치지 않고 여기서 해소를 확인합니다.", s.carry_source));
    egui::Grid::new("carry").striped(true).show(ui, |ui| {
        for h in ["회원", "확정 당시 미납", "금액", "수납", "상태"] {
            ui.strong(h);
        }
        ui.end_row();
        for c in &s.carry {
            ui.label(&c.name);
            ui.label(c.months.iter().map(|y| y.to_string()).collect::<Vec<_>>().join(", "));
            money(ui, c.amount);
            ui.label(c.resolved.iter().map(|(ym, at)| format!("{ym} ← {}", at.get(..10).unwrap_or(at))).collect::<Vec<_>>().join(", "));
            if c.remaining == 0 {
                ui.colored_label(TEXT_OK, "해소");
            } else {
                ui.colored_label(TEXT_ERR, format!("남음 {}", won(c.remaining)));
            }
            ui.end_row();
        }
    });
}
