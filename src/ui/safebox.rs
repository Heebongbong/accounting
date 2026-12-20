//! 세이프박스 이자: 계좌·연도별 1~12월 직접 입력.

use super::*;
use crate::report;

pub struct SafeboxScreen {
    account_id: Option<i64>,
    year: i32,
    inputs: Vec<String>,
    loaded_for: Option<(i64, i32, u64)>,
}

impl SafeboxScreen {
    pub fn new(book: &Book) -> Self {
        SafeboxScreen {
            account_id: book.accounts.last().map(|a| a.id),
            year: Ym::of(&crate::util::now_at()).year,
            inputs: vec![String::new(); 12],
            loaded_for: None,
        }
    }

    fn load_inputs(&mut self, book: &Book, account_id: i64) {
        for m in 1..=12u32 {
            let ym = Ym::new(self.year, m);
            self.inputs[m as usize - 1] = book
                .lines
                .iter()
                .find(|l| l.line_type == LineType::SafeboxInterest && l.account_id == Some(account_id) && l.ym == ym)
                .map(|l| won(l.amount))
                .unwrap_or_default();
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        ui.heading("세이프박스 이자 입력");
        if ctx.book.accounts.is_empty() {
            muted(ui, "거래내역을 먼저 업로드하면 계좌가 등록됩니다.");
            return;
        }
        if self.account_id.is_none_or(|id| ctx.book.account(id).is_none()) {
            self.account_id = ctx.book.accounts.last().map(|a| a.id);
        }
        let account_id = self.account_id.expect("account");
        ui.horizontal(|ui| {
            ui.label("계좌");
            let text = ctx.book.account(account_id).map(|a| a.display()).unwrap_or_default();
            egui::ComboBox::from_id_salt("sb_account").selected_text(text).show_ui(ui, |ui| {
                for a in &ctx.book.accounts {
                    ui.selectable_value(&mut self.account_id, Some(a.id), a.display());
                }
            });
            ui.label("연도");
            year_combo(ui, "sb_year", &mut self.year, &year_options(&ctx.book));
        });
        muted(ui, "카카오뱅크 앱 > 세이프박스 > 이자 내역에서 확인한 금액을 월별로 입력하세요. 비우면 삭제됩니다.");
        muted(ui, "🔒 = 확정된 결산에 들어간 달(수정 불가). 결산 확정 뒤에 입력한 달은 다음 결산에 들어갑니다.");

        let key = (account_id, self.year, ctx.version);
        if self.loaded_for != Some(key) {
            self.load_inputs(&ctx.book, account_id);
            self.loaded_for = Some(key);
        }

        let account = ctx.book.account(account_id).cloned().expect("account");
        let now = crate::util::now_at();
        egui::Grid::new("sb_inputs").spacing([6.0, 6.0]).show(ui, |ui| {
            for m in 1..=12 {
                ui.vertical_centered(|ui| ui.strong(format!("{m}월")));
            }
            ui.strong("합계");
            ui.end_row();
            let mut total = 0;
            for m in 1..=12u32 {
                let ym = Ym::new(self.year, m);
                let input = &mut self.inputs[m as usize - 1];
                total += crate::util::parse_won(input).unwrap_or(0);
                // 확정 결산에 들어간 달은 수정 불가
                if let Some(title) = applied_settlement(&ctx.book, account_id, ym) {
                    ui.add_sized([76.0, 24.0], egui::Label::new(RichText::new(format!("🔒 {input}")).color(TEXT_MUTED)))
                        .on_hover_text(format!("'{title}' 결산에 확정됨 — 확정 해제하면 수정 가능"));
                    continue;
                }
                // 끝난 달인데 박스에 돈이 있었고 이자가 비어 있으면 강조
                let missing = input.trim().is_empty() && ym.end_at() <= now && report::safebox_at(&ctx.book, &account, &ym.end_at()) > 0;
                let mut edit = egui::TextEdit::singleline(input).desired_width(64.0).align(egui::Align2::RIGHT_CENTER);
                if missing {
                    edit = edit.background_color(Color32::from_rgb(255, 236, 200)).hint_text("미입력");
                }
                ui.add_sized([76.0, 24.0], edit);
            }
            money_strong(ui, total);
            ui.end_row();
        });
        ui.horizontal(|ui| {
            if ui.button("저장").clicked() {
                let values: Vec<(Ym, i64)> = (1..=12u32).map(|m| (Ym::new(self.year, m), crate::util::parse_won(&self.inputs[m as usize - 1]).unwrap_or(0))).collect();
                // 확정된 달은 db 쪽에서도 바꾸지 않는다(false)
                ctx.apply("세이프박스 이자 저장", |c| {
                    for (ym, v) in &values {
                        db::set_safebox_interest(c, account_id, *ym, *v)?;
                    }
                    Ok(())
                });
            }
            if ui.button("되돌리기").clicked() {
                self.loaded_for = None;
            }
        });

        ui.add_space(10.0);
        ui.label(RichText::new("참고: 통장 ↔ 세이프박스 이동 내역").strong());
        let opening_at = ctx.book.settings.opening_at.clone();
        let mut moved = account.opening_safebox;
        egui::Grid::new("sb_moves").striped(true).show(ui, |ui| {
            for h in ["일시", "방향", "금액", "이동 누계(이자 제외)"] {
                ui.strong(h);
            }
            ui.end_row();
            for t in ctx.book.txs.iter().filter(|t| t.account_id == account_id && t.at > opening_at) {
                let delta = match ctx.book.category(t.id) {
                    Category::SafeboxOut => t.amount,
                    Category::SafeboxIn => -t.amount,
                    _ => continue,
                };
                moved += delta;
                ui.label(&t.at);
                ui.label(if delta > 0 { "통장 → 박스" } else { "박스 → 통장" });
                money(ui, t.amount);
                money(ui, moved);
                ui.end_row();
            }
        });
        let now_box = report::safebox_at(&ctx.book, &account, &now);
        ui.label(format!("현재 계산 박스 잔액(입력 이자 포함): {}", won(now_box)));
    }
}

/// 그 달 세이프박스 이자가 들어간 확정 결산 제목.
fn applied_settlement(book: &Book, account_id: i64, ym: Ym) -> Option<String> {
    let line = book
        .lines
        .iter()
        .find(|l| l.line_type == LineType::SafeboxInterest && l.account_id == Some(account_id) && l.ym == ym)?;
    book.line_locked_by(line.id).map(|s| s.title.clone())
}
