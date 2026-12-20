//! 월별 현황: 회원 × 12개월(귀속월 기준) 납부 상태.

use super::*;
use crate::report::{self, CellState};

#[derive(Default)]
pub struct StatusScreen {
    year: Option<i32>,
    selected: Option<(i64, Ym)>,
    /// (연도, 장부 버전) → 현황표. 데이터가 바뀔 때만 다시 계산한다.
    grid: Option<((i32, u64), Vec<report::GridRow>)>,
}

fn cell_color(state: CellState) -> Color32 {
    match state {
        CellState::Paid => GREEN,
        CellState::Prepaid => BLUE,
        CellState::Unpaid => RED,
        CellState::Due => GRAY,
        CellState::Exempt => HATCH,
        CellState::NotMember => Color32::WHITE,
    }
}

impl StatusScreen {
    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        let book = &ctx.book;
        if book.members.is_empty() || book.policies.is_empty() {
            warning_box(ui, &["[설정]에서 회원·월회비 정책·이월 기준을 먼저 입력하세요.".to_string()]);
        }
        let years = year_options(book);
        let year = self.year.get_or_insert_with(|| Ym::parse(&crate::util::today()).map(|y| y.year).unwrap_or(2026));

        ui.horizontal(|ui| {
            ui.heading("월별 납부 현황");
            year_combo(ui, "status_year", year, &years);
            muted(ui, "칸 = 귀속월 기준(몇 년 몇 월 몫인지) · 칸 글자 = 입금일");
        });
        let year = *year;
        if self.grid.as_ref().is_none_or(|(key, _)| *key != (year, ctx.version)) {
            self.grid = Some(((year, ctx.version), report::year_grid(book, year)));
        }
        let grid = self.grid.as_ref().expect("grid computed").1.clone();

        // 요약 카드
        let now = report::assets_at(book, &crate::util::now_at());
        let unpaid_total: i64 = grid.iter().map(|r| r.unpaid.iter().map(|ym| book.due(book.member(r.member_id).unwrap(), *ym)).sum::<i64>()).sum();
        let unpaid_who: Vec<String> = grid.iter().filter(|r| !r.unpaid.is_empty()).map(|r| format!("{} {}개월", r.name, r.unpaid.len())).collect();
        let fee_total: i64 = grid.iter().map(|r| r.paid_total).sum();
        ui.horizontal(|ui| {
            card(ui, "현재 총자산", &won(now.total()), &format!("통장 {} + 세이프박스 {}", won(now.bank), won(now.safebox)), None);
            let review = book.review_count();
            card(ui, "확인필요", &format!("{review}건"), "검토 화면에서 처리", (review > 0).then_some(TEXT_WARN));
            card(ui, "미납 총액", &won(unpaid_total), &unpaid_who.join(" · "), (unpaid_total > 0).then_some(TEXT_ERR));
            card(ui, &format!("{year} 회비 귀속 합계"), &won(fee_total), "", None);
        });

        ui.horizontal(|ui| {
            for (state, label) in [
                (CellState::Paid, "완납"),
                (CellState::Prepaid, "선납"),
                (CellState::Unpaid, "미납"),
                (CellState::Due, "예정/당월"),
                (CellState::Exempt, "면제"),
            ] {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 2.0, cell_color(state));
                ui.label(RichText::new(label).size(12.5));
            }
        });
        ui.add_space(4.0);

        egui::Grid::new("status_grid").striped(false).spacing([3.0, 3.0]).show(ui, |ui| {
            ui.label(RichText::new("회원").strong());
            for m in 1..=12 {
                ui.vertical_centered(|ui| ui.label(RichText::new(format!("{m}월")).strong()));
            }
            ui.label(RichText::new("납부액").strong());
            ui.label(RichText::new("미납").strong());
            ui.end_row();

            let mut col_sum = [0i64; 12];
            for row in &grid {
                ui.label(RichText::new(&row.name).strong());
                for (i, c) in row.cells.iter().enumerate() {
                    col_sum[i] += c.paid;
                    let text = match c.state {
                        CellState::Paid | CellState::Prepaid if c.opening => "기초 선납".to_string(),
                        CellState::Paid | CellState::Prepaid => c.last_paid_at.as_deref().map(|a| a[5..10].replace('-', ".")).unwrap_or_default(),
                        CellState::Due if c.ym == Ym::of(&crate::util::now_at()) => "당월".into(),
                        s => s.label().to_string(),
                    };
                    let selected = self.selected == Some((row.member_id, c.ym));
                    let btn = egui::Button::new(RichText::new(text).size(12.0)).fill(cell_color(c.state)).min_size(egui::vec2(62.0, 24.0));
                    let btn = if selected { btn.stroke(egui::Stroke::new(2.0, Color32::from_rgb(47, 111, 222))) } else { btn };
                    if ui.add(btn).clicked() {
                        self.selected = Some((row.member_id, c.ym));
                    }
                }
                money(ui, row.paid_total);
                let unpaid: i64 = row.unpaid.iter().map(|ym| book.due(book.member(row.member_id).unwrap(), *ym)).sum();
                if unpaid > 0 {
                    ui.colored_label(TEXT_ERR, won(unpaid));
                } else {
                    ui.label("-");
                }
                ui.end_row();
            }
            ui.label(RichText::new("월 합계").strong());
            for s in col_sum {
                money(ui, s);
            }
            money_strong(ui, col_sum.iter().sum());
            money_strong(ui, unpaid_total);
            ui.end_row();
        });

        ui.add_space(10.0);
        self.detail(ui, ctx);
    }

    fn detail(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        egui::Frame::group(ui.style()).fill(Color32::WHITE).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let Some((member_id, ym)) = self.selected else {
                muted(ui, "칸을 클릭하면 그 달을 채운 입금 거래가 여기에 표시됩니다.");
                return;
            };
            let book = &ctx.book;
            let Some(member) = book.member(member_id) else { return };
            ui.label(RichText::new(format!("{} · {}년 {}월 · 청구액 {}", member.name, ym.year, ym.month, won(book.due(member, ym)))).strong());
            let lines: Vec<&Line> = book.lines.iter().filter(|l| l.line_type == LineType::Fee && l.member_id == Some(member_id) && l.ym == ym).collect();
            if lines.is_empty() {
                muted(ui, "이 달을 채운 입금이 없습니다.");
                return;
            }
            let mut open = None;
            for l in lines {
                ui.horizontal(|ui| match l.tx_id.and_then(|id| book.tx(id)) {
                    Some(t) => {
                        ui.label(format!("입금 {} · {} · 거래금액 {} → 이 달 {}", t.at, t.content, won(t.amount), won(l.amount)));
                        let months: Vec<Ym> = book.lines_of_tx(t.id).map(|x| x.ym).collect();
                        muted(ui, format!("배분: {}{}", ym_list(&months), if t.memo.is_empty() { String::new() } else { format!(" · 메모 \"{}\"", t.memo) }));
                        if ui.button("배분 수정…").clicked() {
                            open = Some(t.id);
                        }
                    }
                    None => {
                        ui.label(format!("기초 납부 처리 {} — {}", won(l.amount), l.title));
                    }
                });
            }
            if let Some(id) = open {
                ctx.alloc_editor = Some(AllocEditor::open(&ctx.book, id));
            }
        });
    }
}
