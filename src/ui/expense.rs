//! 지출: 분류·사유·수혜자 편집, 회원별 누적 수령액.

use super::*;
use std::collections::BTreeMap;

pub struct ExpenseScreen {
    received_tab: bool,
    from: String,
    to: String,
    editor: Option<ExpenseEditor>,
}

struct ExpenseEditor {
    tx_id: i64,
    kind: ExpenseKind,
    title: String,
    ym: String,
    /// (수혜자, 금액)
    shares: Vec<(Option<i64>, String)>,
    error: String,
}

impl Default for ExpenseScreen {
    fn default() -> Self {
        let year = Ym::of(&crate::util::now_at()).year;
        ExpenseScreen { received_tab: false, from: format!("{year}-01-01"), to: format!("{year}-12-31"), editor: None }
    }
}

impl ExpenseScreen {
    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        ui.heading("지출");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.received_tab, false, "지출 목록");
            ui.selectable_value(&mut self.received_tab, true, "회원별 누적 수령액");
            ui.separator();
            ui.label("기간");
            text_input(ui, &mut self.from, 90.0);
            ui.label("~");
            text_input(ui, &mut self.to, 90.0);
        });
        let from = crate::util::normalize_at(&self.from, false).unwrap_or_default();
        let to = crate::util::normalize_at(&self.to, true).unwrap_or_else(|| "9999".into());
        if self.received_tab {
            received(ui, &ctx.book, &from, &to);
        } else {
            self.list(ui, ctx, &from, &to);
        }
    }

    fn list(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx, from: &str, to: &str) {
        let book = &ctx.book;
        let txs: Vec<&RawTx> = book
            .txs
            .iter()
            .filter(|t| t.at.as_str() >= from && t.at.as_str() <= to)
            .filter(|t| book.category(t.id) == Category::Expense)
            .collect();
        // 이체취소 쌍은 검토에서 처리되고 결산에서도 빠지므로 목록에 넣지 않는다(재송금과 겹쳐 보이지 않게)
        let cancelled = book
            .txs
            .iter()
            .filter(|t| t.at.as_str() >= from && t.at.as_str() <= to && !t.is_in && book.category(t.id) == Category::CancelPair)
            .count();
        let mut open = None;
        let mut total = 0;
        egui::Grid::new("expenses").striped(true).show(ui, |ui| {
            for h in ["출금일", "금액", "내용 / 메모", "분류", "사유", "귀속월", "수혜자", ""] {
                ui.label(RichText::new(h).strong());
            }
            ui.end_row();
            for t in txs {
                total += t.amount;
                let lines: Vec<&Line> = book.lines_of_tx(t.id).collect();
                let first = lines.first();
                let names: Vec<String> = lines.iter().filter_map(|l| l.member_id).map(|m| book.member_name(Some(m))).collect();
                ui.label(&t.at[..16]);
                money(ui, t.amount);
                ui.label(if t.memo.is_empty() { t.content.clone() } else { format!("{} / {}", t.content, t.memo) });
                ui.label(first.and_then(|l| l.kind).map(|k| k.label()).unwrap_or("-"));
                ui.label(first.map(|l| l.title.as_str()).unwrap_or(""));
                ui.label(first.map(|l| l.ym.to_string()).unwrap_or_default());
                ui.label(match names.len() {
                    0 => "-".to_string(),
                    1 => names[0].clone(),
                    n => format!("회원 {n}명 ({}씩)", won(t.amount / n as i64)),
                });
                if book.locked_by(&t.at).is_some() {
                    ui.colored_label(TEXT_MUTED, "🔒 확정");
                } else if ui.button("편집").clicked() {
                    open = Some(t.id);
                }
                ui.end_row();
            }
            ui.label(RichText::new("합계").strong());
            money_strong(ui, total);
            ui.end_row();
        });
        if cancelled > 0 {
            muted(ui, format!("이체취소 {cancelled}쌍은 결산에서 빠지므로 목록에 표시하지 않습니다 (검토 › 이체취소)."));
        }
        if let Some(id) = open {
            let lines: Vec<&Line> = book.lines_of_tx(id).collect();
            let t = book.tx(id).expect("tx");
            self.editor = Some(ExpenseEditor {
                tx_id: id,
                kind: lines.first().and_then(|l| l.kind).unwrap_or(ExpenseKind::Etc),
                title: lines.first().map(|l| l.title.clone()).unwrap_or_else(|| t.content.clone()),
                ym: lines.first().map(|l| l.ym).unwrap_or(Ym::of(&t.at)).to_string(),
                shares: lines.iter().map(|l| (l.member_id, won(l.amount))).collect(),
                error: String::new(),
            });
        }
        self.editor_ui(ui, ctx);
    }

    fn editor_ui(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        let Some(ed) = self.editor.as_mut() else { return };
        let Some(t) = ctx.book.tx(ed.tx_id).cloned() else { return };
        let mut save = false;
        let mut close = false;
        ui.add_space(8.0);
        egui::Frame::group(ui.style()).fill(Color32::WHITE).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(format!("지출 정리 — {} · {} · {}", t.at, t.content, won(t.amount))).strong());
            let locked = ctx.lock_reason(&t.at);
            if let Some(w) = &locked {
                ui.colored_label(TEXT_WARN, format!("🔒 {w}"));
            }
            ui.horizontal(|ui| {
                ui.label("분류");
                egui::ComboBox::from_id_salt("exp_kind").selected_text(ed.kind.label()).show_ui(ui, |ui| {
                    for k in ExpenseKind::ALL {
                        ui.selectable_value(&mut ed.kind, *k, k.label());
                    }
                });
                ui.label("사유");
                text_input(ui, &mut ed.title, 220.0);
                ui.label("귀속월");
                text_input(ui, &mut ed.ym, 80.0);
            });
            ui.label("수혜자");
            let mut remove = None;
            egui::Grid::new("exp_shares").show(ui, |ui| {
                for (i, (m, amt)) in ed.shares.iter_mut().enumerate() {
                    member_combo(ui, ("share", i), &ctx.book, m, "(없음)");
                    text_input(ui, amt, 90.0);
                    if ui.button("－").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
            if let Some(i) = remove {
                ed.shares.remove(i);
            }
            let sum: i64 = ed.shares.iter().filter_map(|(_, a)| crate::util::parse_won(a)).sum();
            ui.horizontal(|ui| {
                if ui.button("＋ 수혜자").clicked() {
                    ed.shares.push((None, "0".into()));
                }
                if ui.button("활동 회원 균등").clicked() {
                    let ym = Ym::parse(&ed.ym).unwrap_or(Ym::of(&t.at));
                    let ids: Vec<i64> = ctx.book.members.iter().filter(|m| m.active_in(ym)).map(|m| m.id).collect();
                    if !ids.is_empty() {
                        ed.shares = process::split_evenly(t.amount, &ids).into_iter().map(|(id, a)| (Some(id), won(a))).collect();
                    }
                }
                let ok = sum == t.amount;
                ui.colored_label(if ok { TEXT_OK } else { TEXT_ERR }, format!("배분 합계 {} {} 출금액 {}", won(sum), if ok { "=" } else { "≠" }, won(t.amount)));
            });
            if !ed.error.is_empty() {
                ui.colored_label(TEXT_ERR, &ed.error);
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(sum == t.amount && locked.is_none(), egui::Button::new("저장 (잠금)")).clicked() {
                    save = true;
                }
                if ui.button("닫기").clicked() {
                    close = true;
                }
            });
        });

        if save {
            let Some(ym) = Ym::parse(&ed.ym) else {
                ed.error = "귀속월은 yyyy-MM 형식으로 입력하세요".into();
                return;
            };
            let lines: Vec<Line> = ed
                .shares
                .iter()
                .filter_map(|(m, a)| crate::util::parse_won(a).map(|a| (*m, a)))
                .filter(|(_, a)| *a > 0)
                .map(|(member_id, amount)| Line {
                    id: 0,
                    tx_id: Some(t.id),
                    account_id: Some(t.account_id),
                    line_type: LineType::Expense,
                    member_id,
                    ym,
                    amount,
                    kind: Some(ed.kind),
                    title: ed.title.clone(),
                    source: Source::Manual,
                    locked: true,
                })
                .collect();
            if ctx.apply("지출 정리", |c| db::replace_tx_lines(c, t.id, &lines)) {
                self.editor = None;
            }
        } else if close {
            self.editor = None;
        }
    }
}

fn received(ui: &mut egui::Ui, book: &Book, from: &str, to: &str) {
    let mut sums: BTreeMap<(usize, ExpenseKind), i64> = BTreeMap::new();
    let mut kinds: Vec<ExpenseKind> = Vec::new();
    for l in book.lines.iter().filter(|l| l.line_type == LineType::Expense) {
        let Some(t) = l.tx_id.and_then(|id| book.tx(id)) else { continue };
        if t.at.as_str() < from || t.at.as_str() > to {
            continue;
        }
        let (Some(mid), Some(kind)) = (l.member_id, l.kind) else { continue };
        let Some(idx) = book.members.iter().position(|m| m.id == mid) else { continue };
        *sums.entry((idx, kind)).or_default() += l.amount;
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    kinds.sort_by_key(|k| ExpenseKind::ALL.iter().position(|x| x == k));
    egui::Grid::new("received").striped(true).show(ui, |ui| {
        ui.label(RichText::new("회원").strong());
        for k in &kinds {
            ui.label(RichText::new(k.label()).strong());
        }
        ui.label(RichText::new("합계").strong());
        ui.end_row();
        for (i, m) in book.members.iter().enumerate() {
            ui.label(&m.name);
            let mut total = 0;
            for k in &kinds {
                let v = sums.get(&(i, *k)).copied().unwrap_or(0);
                total += v;
                if v > 0 {
                    money(ui, v);
                } else {
                    ui.label("");
                }
            }
            money_strong(ui, total);
            ui.end_row();
        }
    });
}
