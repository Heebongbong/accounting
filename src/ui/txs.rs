//! 거래내역: ① 통합 거래내역(원본) / ② 정리 내역(줄 단위). 분류 변경·배분 수정.

use super::*;
use egui_extras::{Column, TableBuilder};

pub struct TxScreen {
    ledger_tab: bool,
    from: String,
    to: String,
    category: Option<Category>,
    member: Option<i64>,
    search: String,
    selected: Option<i64>,
    edit_category: Category,
    edit_member: Option<i64>,
    edit_note: String,
}

impl Default for TxScreen {
    fn default() -> Self {
        let year = Ym::of(&crate::util::now_at()).year;
        TxScreen {
            ledger_tab: false,
            from: format!("{}-12-01", year - 1),
            to: format!("{year}-12-31"),
            category: None,
            member: None,
            search: String::new(),
            selected: None,
            edit_category: Category::Fee,
            edit_member: None,
            edit_note: String::new(),
        }
    }
}

impl TxScreen {
    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        ui.heading("거래내역");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.ledger_tab, false, "① 통합 거래내역 (원본)");
            ui.selectable_value(&mut self.ledger_tab, true, "② 정리 내역 (줄 단위)");
        });
        ui.horizontal(|ui| {
            ui.label("기간");
            text_input(ui, &mut self.from, 90.0);
            ui.label("~");
            text_input(ui, &mut self.to, 90.0);
            if !self.ledger_tab {
                ui.label("분류");
                let text = self.category.map(|c| c.label()).unwrap_or("전체");
                egui::ComboBox::from_id_salt("tx_cat").selected_text(text).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.category, None, "전체");
                    for c in Category::ALL {
                        ui.selectable_value(&mut self.category, Some(*c), c.label());
                    }
                });
            }
            ui.label("회원");
            member_combo(ui, "tx_member", &ctx.book, &mut self.member, "전체");
            ui.label("검색");
            text_input(ui, &mut self.search, 110.0);
        });
        let from = crate::util::normalize_at(&self.from, false).unwrap_or_default();
        let to = crate::util::normalize_at(&self.to, true).unwrap_or_else(|| "9999".into());

        if self.ledger_tab {
            self.ledger_table(ui, &ctx.book, &from, &to);
        } else {
            self.raw_table(ui, ctx, &from, &to);
        }
    }

    fn raw_table(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx, from: &str, to: &str) {
        let book = &ctx.book;
        let rows: Vec<&RawTx> = book
            .txs
            .iter()
            .filter(|t| t.at.as_str() >= from && t.at.as_str() <= to)
            .filter(|t| self.category.is_none_or(|c| book.category(t.id) == c))
            .filter(|t| {
                self.member.is_none_or(|m| book.state(t.id).and_then(|s| s.member_id) == Some(m) || book.lines_of_tx(t.id).any(|l| l.member_id == Some(m)))
            })
            .filter(|t| self.search.is_empty() || t.content.contains(&self.search) || t.memo.contains(&self.search))
            .collect();
        muted(ui, format!("{}건 · 행을 클릭하면 아래에서 분류를 바꾸거나 배분을 수정할 수 있습니다", rows.len()));

        let mut clicked = None;
        let height = (ui.available_height() - 190.0).max(260.0);
        TableBuilder::new(ui)
            .id_salt("raw_table")
            .striped(true)
            .sense(egui::Sense::click())
            .max_scroll_height(height)
            .column(Column::exact(140.0))
            .column(Column::exact(36.0))
            .column(Column::exact(80.0))
            .column(Column::exact(80.0))
            .column(Column::exact(80.0))
            .column(Column::initial(150.0).clip(true))
            .column(Column::initial(150.0).clip(true))
            .column(Column::exact(72.0))
            .column(Column::exact(64.0))
            .column(Column::initial(120.0).clip(true))
            .column(Column::exact(60.0))
            .header(24.0, |mut h| {
                for t in ["거래일시", "구분", "금액", "거래후잔액", "거래구분", "내용", "메모", "분류", "회원", "귀속월", "상태"] {
                    h.col(|ui| {
                        ui.strong(t);
                    });
                }
            })
            .body(|body| {
                body.rows(22.0, rows.len(), |mut row| {
                    let t = rows[row.index()];
                    let s = book.state(t.id);
                    row.set_selected(self.selected == Some(t.id));
                    let dim = matches!(s.map(|s| s.category), Some(Category::BeforeOpening | Category::CancelPair | Category::Excluded));
                    let txt = |s: String| if dim { RichText::new(s).color(TEXT_MUTED) } else { RichText::new(s) };
                    row.col(|ui| {
                        ui.label(txt(t.at.clone()));
                    });
                    row.col(|ui| {
                        ui.label(txt(if t.is_in { "입금" } else { "출금" }.into()));
                    });
                    row.col(|ui| {
                        ui.label(txt(won(t.signed())));
                    });
                    row.col(|ui| {
                        ui.label(txt(won(t.balance_after)));
                    });
                    row.col(|ui| {
                        ui.label(txt(t.tx_type.clone()));
                    });
                    row.col(|ui| {
                        ui.label(txt(t.content.clone()));
                    });
                    row.col(|ui| {
                        ui.label(txt(t.memo.clone()));
                    });
                    row.col(|ui| {
                        ui.label(txt(s.map(|s| s.category.label()).unwrap_or("").into()));
                    });
                    row.col(|ui| {
                        let name = book.member_name(s.and_then(|s| s.member_id));
                        let ben: Vec<String> = book.lines_of_tx(t.id).filter_map(|l| l.member_id).map(|m| book.member_name(Some(m))).collect();
                        ui.label(txt(if !name.is_empty() { name } else if ben.len() > 1 { format!("{}명", ben.len()) } else { ben.join("") }));
                    });
                    row.col(|ui| {
                        let yms: Vec<Ym> = book.lines_of_tx(t.id).map(|l| l.ym).collect();
                        let text = match yms.as_slice() {
                            [] => String::new(),
                            [one] => one.to_string(),
                            [first, .., last] if yms.len() > 2 => format!("{first}~{} ({})", last.month, yms.len()),
                            many => many.iter().map(|y| y.to_string()).collect::<Vec<_>>().join(", "),
                        };
                        ui.label(txt(text));
                    });
                    row.col(|ui| {
                        if let Some(s) = s.filter(|s| s.category != Category::BeforeOpening) {
                            let c = match s.status {
                                Status::Review => TEXT_WARN,
                                Status::Confirmed => TEXT_OK,
                                Status::Auto => TEXT_MUTED,
                            };
                            ui.colored_label(c, s.status.label());
                        }
                    });
                    if row.response().clicked() {
                        clicked = Some(t.id);
                    }
                });
            });

        if let Some(id) = clicked {
            self.selected = Some(id);
            if let Some(s) = ctx.book.state(id) {
                self.edit_category = s.category;
                self.edit_member = s.member_id;
                self.edit_note = s.note.clone();
            }
        }
        self.detail(ui, ctx);
    }

    fn detail(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        let Some(t) = self.selected.and_then(|id| ctx.book.tx(id)).cloned() else { return };
        let state = ctx.book.state(t.id).cloned();
        ui.add_space(6.0);
        egui::Frame::group(ui.style()).fill(Color32::WHITE).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(format!("{} · {} {} · {} · 메모 \"{}\"", t.at, if t.is_in { "입금" } else { "출금" }, won(t.amount), t.content, t.memo)).strong());
            for l in ctx.book.lines_of_tx(t.id) {
                muted(ui, format!("  {} · {} · {} · {} · {}{}", l.line_type.label(), l.ym, ctx.book.member_name(l.member_id), won(l.amount), l.source.label(), if l.locked { " · 잠김" } else { "" }));
            }
            if let Some(w) = ctx.lock_reason(&t.at) {
                ui.colored_label(TEXT_WARN, format!("🔒 {w}"));
                return;
            }
            ui.horizontal(|ui| {
                ui.label("분류");
                egui::ComboBox::from_id_salt("edit_cat").selected_text(self.edit_category.label()).show_ui(ui, |ui| {
                    for c in [Category::Fee, Category::OtherIn, Category::Expense, Category::Excluded, Category::BankInterest] {
                        ui.selectable_value(&mut self.edit_category, c, c.label());
                    }
                });
                if self.edit_category == Category::Fee {
                    member_combo(ui, "edit_member", &ctx.book, &mut self.edit_member, "회원 선택");
                }
                ui.label("메모/사유");
                text_input(ui, &mut self.edit_note, 160.0);
                let valid = self.edit_category != Category::Fee || self.edit_member.is_some();
                if ui.add_enabled(valid, egui::Button::new("분류 저장 (잠금)")).clicked() {
                    let (cat, member, note) = (self.edit_category, self.edit_member.filter(|_| self.edit_category == Category::Fee), self.edit_note.clone());
                    ctx.apply("분류 변경", |c| db::set_tx_classification(c, t.id, cat, member, &note));
                }
                if state.as_ref().is_some_and(|s| s.category == Category::Fee) && ui.button("배분 수정…").clicked() {
                    ctx.alloc_editor = Some(AllocEditor::open(&ctx.book, t.id));
                }
                if state.as_ref().is_some_and(|s| s.locked) && ui.button("잠금 해제 (자동으로)").clicked() {
                    ctx.apply("잠금 해제", |c| db::unlock_tx(c, t.id));
                }
            });
        });
    }

    fn ledger_table(&self, ui: &mut egui::Ui, book: &Book, from: &str, to: &str) {
        muted(ui, "원본 거래 1건을 \"누가 / 무엇 / 몇 년 몇 월 몫 / 얼마\"로 나눈 줄입니다. 세이프박스 이동·이체취소·이월 이전 거래는 줄이 없습니다.");
        let rows: Vec<(&Line, String)> = book
            .lines
            .iter()
            .map(|l| {
                let at = match l.tx_id.and_then(|id| book.tx(id)) {
                    Some(t) => t.at.clone(),
                    None if l.line_type == LineType::SafeboxInterest => l.ym.end_at(),
                    None => book.settings.opening_at.clone(),
                };
                (l, at)
            })
            .filter(|(_, at)| at.as_str() >= from && at.as_str() <= to)
            .filter(|(l, _)| self.member.is_none_or(|m| l.member_id == Some(m)))
            .filter(|(l, _)| self.search.is_empty() || l.title.contains(&self.search))
            .collect();
        let mut rows = rows;
        rows.sort_by(|a, b| a.1.cmp(&b.1));
        let height = (ui.available_height() - 20.0).max(300.0);
        TableBuilder::new(ui)
            .id_salt("ledger_table")
            .striped(true)
            .max_scroll_height(height)
            .column(Column::exact(140.0))
            .column(Column::exact(70.0))
            .column(Column::exact(70.0))
            .column(Column::exact(70.0))
            .column(Column::exact(80.0))
            .column(Column::initial(240.0).clip(true))
            .column(Column::exact(80.0))
            .header(24.0, |mut h| {
                for t in ["원거래 일시", "종류", "회원", "귀속월", "금액", "분류/사유", "출처"] {
                    h.col(|ui| {
                        ui.strong(t);
                    });
                }
            })
            .body(|body| {
                body.rows(22.0, rows.len(), |mut row| {
                    let (l, at) = &rows[row.index()];
                    row.col(|ui| {
                        ui.label(if l.tx_id.is_none() { format!("{at} (입력)") } else { at.clone() });
                    });
                    row.col(|ui| {
                        ui.label(l.line_type.label());
                    });
                    row.col(|ui| {
                        ui.label(book.member_name(l.member_id));
                    });
                    row.col(|ui| {
                        ui.label(l.ym.to_string());
                    });
                    row.col(|ui| money(ui, l.amount));
                    row.col(|ui| {
                        ui.label(match l.kind {
                            Some(k) => format!("{} · {}", k.label(), l.title),
                            None => l.title.clone(),
                        });
                    });
                    row.col(|ui| {
                        ui.label(format!("{}{}", l.source.label(), if l.locked { " 🔒" } else { "" }));
                    });
                });
            });
    }
}
