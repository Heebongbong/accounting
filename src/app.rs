//! 창 구성: 왼쪽 메뉴 + 본문 화면 + 알림 줄.

use crate::ui::{self, Ctx, Screen};
use eframe::egui::{self, RichText};

pub struct App {
    ctx: Ctx,
    screen: Screen,
    status: ui::status::StatusScreen,
    upload: ui::upload::UploadScreen,
    review: ui::review::ReviewScreen,
    txs: ui::txs::TxScreen,
    expense: ui::expense::ExpenseScreen,
    safebox: ui::safebox::SafeboxScreen,
    settle: ui::settle::SettleScreen,
    settings: ui::settings::SettingsScreen,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, ctx: Ctx) -> Self {
        setup_style(&cc.egui_ctx);
        let first_run = ctx.book.members.is_empty();
        App {
            screen: if first_run { Screen::Settings } else { Screen::Status },
            status: Default::default(),
            upload: Default::default(),
            review: Default::default(),
            txs: Default::default(),
            expense: Default::default(),
            safebox: ui::safebox::SafeboxScreen::new(&ctx.book),
            settle: ui::settle::SettleScreen::new(&ctx.book),
            settings: ui::settings::SettingsScreen::new(&ctx.book),
            ctx,
        }
    }

    fn nav(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.label(RichText::new(if self.ctx.book.settings.group_name.is_empty() { "회계" } else { &self.ctx.book.settings.group_name }).size(18.0).strong());
        ui.add_space(10.0);
        let review = self.ctx.book.review_count();
        let items = [
            (Screen::Status, "월별 현황".to_string()),
            (Screen::Upload, "업로드".to_string()),
            (Screen::Review, if review > 0 { format!("검토 ({review})") } else { "검토".to_string() }),
            (Screen::Txs, "거래내역".to_string()),
            (Screen::Expense, "지출".to_string()),
            (Screen::Safebox, "세이프박스 이자".to_string()),
            (Screen::Settle, "결산".to_string()),
            (Screen::Settings, "설정".to_string()),
        ];
        for (screen, label) in items {
            let text = if screen == Screen::Review && review > 0 { RichText::new(label).color(ui::TEXT_WARN) } else { RichText::new(label) };
            if ui.add_sized([150.0, 30.0], egui::Button::selectable(self.screen == screen, text)).clicked() {
                self.screen = screen;
            }
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            let b = &self.ctx.book;
            ui::muted(ui, format!("마지막 거래 {}", b.txs.last().map(|t| &t.at[..10]).unwrap_or("-")));
            ui::muted(ui, format!("통합 거래 {}건", b.txs.len()));
            ui::muted(ui, self.ctx.db_path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default());
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if let Some(s) = self.ctx.goto.take() {
            self.screen = s;
        }
        egui::Panel::left("nav").resizable(false).default_size(170.0).show(ui, |ui| self.nav(ui));

        if let Some((msg, is_err)) = self.ctx.toast.clone() {
            egui::Panel::bottom("toast").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(if is_err { ui::TEXT_ERR } else { ui::TEXT_OK }, msg);
                    if ui.small_button("✕").clicked() {
                        self.ctx.toast = None;
                    }
                });
            });
        }

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| match self.screen {
                Screen::Status => self.status.show(ui, &mut self.ctx),
                Screen::Upload => self.upload.show(ui, &mut self.ctx),
                Screen::Review => self.review.show(ui, &mut self.ctx),
                Screen::Txs => self.txs.show(ui, &mut self.ctx),
                Screen::Expense => self.expense.show(ui, &mut self.ctx),
                Screen::Safebox => self.safebox.show(ui, &mut self.ctx),
                Screen::Settle => self.settle.show(ui, &mut self.ctx),
                Screen::Settings => self.settings.show(ui, &mut self.ctx),
            });
        });

        ui::show_alloc_editor(&mut self.ctx, &ui.ctx().clone());
        // 파일 끌어놓기는 어느 화면에서든 업로드로 처리
        let dropped: Vec<std::path::PathBuf> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            self.screen = Screen::Upload;
            self.upload.enqueue(dropped);
        }
    }
}

fn setup_style(ctx: &egui::Context) {
    // 한글: 윈도우 기본 '맑은 고딕'을 실행 시 불러온다(exe에 폰트를 넣지 않음).
    let mut fonts = egui::FontDefinitions::default();
    for (name, path) in [("malgun", r"C:\Windows\Fonts\malgun.ttf"), ("gulim", r"C:\Windows\Fonts\gulim.ttc")] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts.families.entry(family).or_default().insert(0, name.into());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Light);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        for (text_style, font) in style.text_styles.iter_mut() {
            font.size = match text_style {
                egui::TextStyle::Heading => 19.0,
                egui::TextStyle::Small => 11.5,
                _ => 14.0,
            };
        }
    });
}
