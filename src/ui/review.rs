//! 검토(확인필요): 회원 미매칭 · 메모 제안 · 연도 경계 · 금액 이상/미배분 · 미분류 · 이체취소.

use super::*;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    NoMember,
    Memo,
    YearBoundary,
    Amount,
    Unknown,
    Cancel,
}

#[derive(Default)]
pub struct ReviewScreen {
    tab: Option<Tab>,
    /// 거래별 입력값: (회원 선택, 공통 처리 이름으로 저장, 제외 사유)
    inputs: HashMap<i64, (Option<i64>, bool, String)>,
}

fn reasons(tab: Tab) -> &'static [Reason] {
    match tab {
        Tab::NoMember => &[Reason::NoMember],
        Tab::Memo => &[Reason::MemoSuggest],
        Tab::YearBoundary => &[Reason::YearBoundary],
        Tab::Amount => &[Reason::OddAmount, Reason::Unallocated],
        Tab::Unknown => &[Reason::Unknown],
        Tab::Cancel => &[],
    }
}

enum Action {
    AssignMember(i64, i64, bool),
    SetCategory(i64, Category, String),
    Confirm(i64),
    ApplySuggestion(i64, Vec<Ym>),
    Edit(i64),
    Unpair(i64, i64),
}

impl ReviewScreen {
    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        ui.heading("검토 (확인필요)");
        let book = &ctx.book;
        let review: Vec<&TxState> = {
            let mut v: Vec<&TxState> = book.states.values().filter(|s| s.status == Status::Review).collect();
            v.sort_by_key(|s| book.tx(s.tx_id).map(|t| t.at.clone()));
            v
        };
        let count = |tab: Tab| review.iter().filter(|s| s.reason.is_some_and(|r| reasons(tab).contains(&r))).count();
        let cancels: Vec<&RawTx> = book.txs.iter().filter(|t| book.category(t.id) == Category::CancelPair).collect();

        let tabs = [
            (Tab::NoMember, "회원 미매칭"),
            (Tab::Memo, "메모 제안"),
            (Tab::YearBoundary, "연도 경계"),
            (Tab::Amount, "금액 이상·미배분"),
            (Tab::Unknown, "미분류"),
        ];
        let default_tab = tabs.iter().map(|(t, _)| *t).find(|t| count(*t) > 0).unwrap_or(Tab::NoMember);
        let tab = self.tab.get_or_insert(default_tab);
        ui.horizontal(|ui| {
            for (t, label) in tabs {
                ui.selectable_value(tab, t, format!("{label} ({})", count(t)));
            }
            ui.selectable_value(tab, Tab::Cancel, format!("이체취소 ({}쌍)", cancels.len() / 2));
        });
        ui.separator();
        let tab = *tab;

        let mut action = None;
        match tab {
            Tab::Cancel => cancel_list(ui, book, &cancels, &mut action),
            _ => {
                let rows: Vec<&&TxState> = review.iter().filter(|s| s.reason.is_some_and(|r| reasons(tab).contains(&r))).collect();
                muted(ui, match tab {
                    Tab::NoMember => "이름·공통 처리 이름으로 회원을 찾지 못한 입금입니다. 회원을 지정하거나 기타입금/제외로 분류하세요.",
                    Tab::Memo => "메모에 월 표기가 있는 입금입니다. 메모 해석 제안과 자동 배분을 비교해 확정하세요.",
                    Tab::YearBoundary => "입금 연도와 귀속 연도가 다른 회비입니다(예: 1월에 낸 작년 미납분). 맞으면 확정, 아니면 수정하세요.",
                    Tab::Amount => "금액이 월회비 배수가 아니거나 배분할 달이 남지 않은 입금입니다.",
                    _ => "자동으로 분류할 수 없는 거래입니다.",
                });
                if rows.is_empty() {
                    muted(ui, "해당 건이 없습니다.");
                }
                for s in rows {
                    if let Some(t) = book.tx(s.tx_id) {
                        egui::Frame::group(ui.style()).fill(Color32::WHITE).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            self.row(ui, book, t, s, &mut action);
                        });
                    }
                }
            }
        }

        if let Some(a) = action {
            self.run(ctx, a);
        }
    }

    fn row(&mut self, ui: &mut egui::Ui, book: &Book, t: &RawTx, s: &TxState, action: &mut Option<Action>) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&t.at).strong());
            ui.label(if t.is_in { "입금" } else { "출금" });
            ui.label(RichText::new(won(t.amount)).strong());
            ui.label(&t.content);
            if !t.memo.is_empty() {
                ui.label(RichText::new(format!("메모 \"{}\"", t.memo)).color(TEXT_WARN));
            }
        });
        let months: Vec<Ym> = book.lines_of_tx(t.id).filter(|l| l.line_type == LineType::Fee).map(|l| l.ym).collect();
        if !months.is_empty() {
            muted(ui, format!("{} · 자동 배분: {}", book.member_name(s.member_id), ym_list(&months)));
        }

        match s.reason {
            Some(Reason::NoMember) | Some(Reason::Unknown) => {
                let (member, save_alias, note) = self.inputs.entry(t.id).or_insert((None, true, String::new()));
                ui.horizontal(|ui| {
                    if t.is_in {
                        member_combo(ui, ("rv_member", t.id), book, member, "회원 선택");
                        ui.checkbox(save_alias, format!("\"{}\"를 공통 처리 이름으로 저장", t.content));
                        if ui.add_enabled(member.is_some(), egui::Button::new("회비로 확정")).clicked() {
                            *action = Some(Action::AssignMember(t.id, member.unwrap(), *save_alias));
                        }
                        if ui.button("기타입금").clicked() {
                            *action = Some(Action::SetCategory(t.id, Category::OtherIn, String::new()));
                        }
                    } else if ui.button("지출로").clicked() {
                        *action = Some(Action::SetCategory(t.id, Category::Expense, String::new()));
                    }
                    ui.label("제외 사유");
                    text_input(ui, note, 140.0);
                    if ui.button("제외").clicked() {
                        *action = Some(Action::SetCategory(t.id, Category::Excluded, note.clone()));
                    }
                });
            }
            Some(Reason::MemoSuggest) => {
                let suggestion = process::parse_memo_months(&t.memo, &t.at);
                let same = suggestion.as_ref() == Some(&months);
                ui.horizontal_wrapped(|ui| match &suggestion {
                    Some(ms) => {
                        ui.label(format!("메모 해석 제안: {}", ym_list(ms)));
                        ui.colored_label(if same { TEXT_OK } else { TEXT_WARN }, if same { "자동 배분과 일치" } else { "자동 배분과 다름" });
                    }
                    None => {
                        ui.label("메모를 해석하지 못했습니다");
                    }
                });
                ui.horizontal(|ui| {
                    if let Some(ms) = suggestion.as_ref().filter(|_| !same)
                        && ui.button("제안대로 확정…").clicked()
                    {
                        *action = Some(Action::ApplySuggestion(t.id, ms.clone()));
                    }
                    if ui.button("자동 배분대로 확정").clicked() {
                        *action = Some(Action::Confirm(t.id));
                    }
                    if ui.button("수정…").clicked() {
                        *action = Some(Action::Edit(t.id));
                    }
                });
            }
            _ => {
                ui.horizontal(|ui| {
                    if ui.button("확정").clicked() {
                        *action = Some(Action::Confirm(t.id));
                    }
                    if t.is_in && ui.button("배분 수정…").clicked() {
                        *action = Some(Action::Edit(t.id));
                    }
                });
            }
        }
    }

    fn run(&mut self, ctx: &mut Ctx, action: Action) {
        match action {
            Action::AssignMember(tx_id, member_id, save_alias) => {
                let content = ctx.book.tx(tx_id).map(|t| t.content.clone()).unwrap_or_default();
                let member = ctx.book.member(member_id).cloned();
                ctx.apply("회원 지정", |c| {
                    db::set_tx_classification(c, tx_id, Category::Fee, Some(member_id), "")?;
                    if let Some(mut m) = member.filter(|_| save_alias) {
                        if m.alias1.trim().is_empty() {
                            m.alias1 = content;
                        } else if m.alias2.trim().is_empty() {
                            m.alias2 = content;
                        }
                        db::save_member(c, &m)?;
                    }
                    Ok(())
                });
            }
            Action::SetCategory(tx_id, category, note) => {
                ctx.apply("분류 변경", |c| db::set_tx_classification(c, tx_id, category, None, &note));
            }
            Action::Confirm(tx_id) => {
                ctx.apply("확정", |c| db::confirm_tx(c, tx_id));
            }
            Action::ApplySuggestion(tx_id, months) => ctx.alloc_editor = Some(AllocEditor::with_months(&ctx.book, tx_id, &months)),
            Action::Edit(tx_id) => ctx.alloc_editor = Some(AllocEditor::open(&ctx.book, tx_id)),
            Action::Unpair(out_id, in_id) => {
                ctx.apply("짝 해제", |c| {
                    db::set_tx_classification(c, out_id, Category::Expense, None, "")?;
                    db::set_tx_classification(c, in_id, Category::OtherIn, None, "")
                });
            }
        }
    }
}

fn cancel_list(ui: &mut egui::Ui, book: &Book, cancels: &[&RawTx], action: &mut Option<Action>) {
    muted(ui, "출금 직후 같은 금액이 취소되어 돌아온 거래입니다. 두 건 모두 결산에서 빠집니다.");
    egui::Grid::new("cancels").striped(true).show(ui, |ui| {
        for t in cancels.iter().filter(|t| !t.is_in) {
            let pair = book.state(t.id).and_then(|s| s.paired_tx_id).and_then(|id| book.tx(id));
            ui.label(&t.at);
            ui.label(format!("출금 {} {}", won(t.amount), t.content));
            if let Some(p) = pair {
                ui.label(format!("↔ {} 입금 {} {}", p.at, won(p.amount), p.content));
                if ui.button("짝 해제").clicked() {
                    *action = Some(Action::Unpair(t.id, p.id));
                }
            }
            ui.end_row();
        }
    });
}
