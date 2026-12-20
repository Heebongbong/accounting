//! 업로드: xlsx 여러 개 → 암호 처리 → 통합 거래내역에 중복 없이 추가 → 선처리.

use super::*;
use crate::importer::{self, ReadError};
use std::collections::VecDeque;
use std::path::Path;

#[derive(Default)]
pub struct UploadScreen {
    queue: VecDeque<PathBuf>,
    /// 이번 업로드 묶음에서 입력한 암호(저장하지 않음). 다음 파일에 먼저 시도하고, 묶음이 끝나면 지운다.
    passwords: Vec<String>,
    /// 잔액 연속성 검사 결과 (장부 버전별 캐시)
    gaps: Option<(u64, Vec<String>)>,
    prompt: Option<PasswordPrompt>,
    results: Vec<FileResult>,
    backed_up: bool,
    changed: bool,
}

struct PasswordPrompt {
    path: PathBuf,
    bytes: Vec<u8>,
    input: String,
    error: String,
}

struct FileResult {
    file: String,
    ok: bool,
    detail: String,
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()
}

impl UploadScreen {
    pub fn enqueue(&mut self, files: Vec<PathBuf>) {
        if self.queue.is_empty() && self.prompt.is_none() {
            self.results.clear();
            self.backed_up = false;
            self.changed = false;
        }
        self.queue.extend(files.into_iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsx"))));
    }

    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        ui.heading("거래내역 업로드");
        egui::Frame::group(ui.style()).fill(Color32::from_rgb(245, 248, 254)).inner_margin(20).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("카카오뱅크 거래내역 xlsx 파일을 창에 끌어다 놓거나 [파일 선택]을 누르세요").size(15.0).strong());
                muted(ui, "여러 파일 한 번에 가능 · 기간이 겹쳐도 같은 거래는 한 번만 저장 · 암호 파일은 올릴 때 암호를 묻습니다(저장 안 함)");
                ui.add_space(6.0);
                if ui.button("  파일 선택…  ").clicked()
                    && let Some(files) = rfd::FileDialog::new().add_filter("엑셀", &["xlsx"]).pick_files()
                {
                    self.enqueue(files);
                }
            });
        });

        self.process_queue(ctx);
        self.password_dialog(ui, ctx);

        if !self.results.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new("이번 업로드 결과").strong());
            egui::Grid::new("upload_results").striped(true).show(ui, |ui| {
                for r in &self.results {
                    ui.label(&r.file);
                    ui.colored_label(if r.ok { TEXT_OK } else { TEXT_ERR }, &r.detail);
                    ui.end_row();
                }
            });
        }

        ui.add_space(8.0);
        let book = &ctx.book;
        let before = book.txs.iter().filter(|t| book.category(t.id) == Category::BeforeOpening).count();
        if self.gaps.as_ref().is_none_or(|(v, _)| *v != ctx.version) {
            self.gaps = Some((ctx.version, crate::report::balance_gaps(book)));
        }
        let gaps = self.gaps.as_ref().map(|(_, g)| g.clone()).unwrap_or_default();
        ui.horizontal(|ui| {
            let range = match (book.txs.first(), book.txs.last()) {
                (Some(a), Some(b)) => format!("{} ~ {}", &a.at[..10], &b.at[..10]),
                _ => "-".into(),
            };
            card(ui, "통합 거래내역", &format!("{}건", book.txs.len()), &range, None);
            card(ui, "이월 이전 거래 (결산 제외)", &format!("{before}건"), &format!("이월 기준 {} 이전", book.settings.opening_at), None);
            card(ui, "잔액 연속성", if gaps.is_empty() { "정상" } else { "확인 필요" }, &format!("빠진 구간 {}곳", gaps.len()), Some(if gaps.is_empty() { TEXT_OK } else { TEXT_ERR }));
            let review = book.review_count();
            card(ui, "확인필요", &format!("{review}건"), "검토 화면에서 처리", (review > 0).then_some(TEXT_WARN));
        });
        warning_box(ui, &gaps);
        if book.review_count() > 0 && ui.button("검토 화면으로 →").clicked() {
            ctx.goto = Some(Screen::Review);
        }

        ui.add_space(8.0);
        ui.label(RichText::new("업로드 이력").strong());
        egui::Grid::new("batches").striped(true).show(ui, |ui| {
            for h in ["일시", "파일", "계좌", "파일 조회기간", "행 수", "신규", "중복"] {
                ui.label(RichText::new(h).strong());
            }
            ui.end_row();
            for b in &book.batches {
                ui.label(&b.uploaded_at);
                ui.label(&b.file_name);
                ui.label(book.account(b.account_id).map(|a| a.display()).unwrap_or_default());
                ui.label(format!("{} ~ {}", b.period_from, b.period_to));
                money(ui, b.total_rows);
                money(ui, b.new_rows);
                money(ui, b.dup_rows);
                ui.end_row();
            }
        });
    }

    /// 대기 파일을 하나씩 처리. 암호가 필요하면 멈추고 입력을 기다린다.
    fn process_queue(&mut self, ctx: &mut Ctx) {
        while self.prompt.is_none() {
            let Some(path) = self.queue.pop_front() else { break };
            match std::fs::read(&path) {
                Ok(bytes) => self.try_store(ctx, path, bytes),
                Err(e) => self.results.push(FileResult { file: file_name(&path), ok: false, detail: format!("읽기 실패: {e}") }),
            }
        }
        if self.queue.is_empty() && self.prompt.is_none() {
            self.passwords.clear();
        }
        if self.queue.is_empty() && self.prompt.is_none() && self.changed {
            self.changed = false;
            match ctx.reprocess() {
                Ok(()) => ctx.info("업로드 및 선처리 완료"),
                Err(e) => ctx.error(format!("선처리 실패: {e}")),
            }
        }
    }

    fn try_store(&mut self, ctx: &mut Ctx, path: PathBuf, bytes: Vec<u8>) {
        match importer::parse(&bytes, &self.passwords) {
            Ok((parsed, _)) => {
                if !self.backed_up {
                    match ctx.backup() {
                        Ok(_) => self.backed_up = true,
                        Err(e) => {
                            self.results.push(FileResult { file: file_name(&path), ok: false, detail: format!("자동 백업 실패로 중단: {e}") });
                            return;
                        }
                    }
                }
                match importer::store(&mut ctx.conn, &file_name(&path), &parsed) {
                    Ok(r) => {
                        self.changed = true;
                        let new_acc = if r.new_account { " · 새 계좌 등록" } else { "" };
                        self.results.push(FileResult {
                            file: file_name(&path),
                            ok: true,
                            detail: format!("계좌 {} · {} · {}행 → 신규 {} / 중복 {}{new_acc}", r.account_no, r.period, r.total, r.new_rows, r.dup_rows),
                        });
                    }
                    Err(e) => self.results.push(FileResult { file: file_name(&path), ok: false, detail: format!("저장 실패: {e}") }),
                }
            }
            Err(ReadError::NeedPassword) => self.prompt = Some(PasswordPrompt { path, bytes, input: String::new(), error: String::new() }),
            Err(e) => self.results.push(FileResult { file: file_name(&path), ok: false, detail: e.to_string() }),
        }
    }

    fn password_dialog(&mut self, ui: &mut egui::Ui, ctx: &mut Ctx) {
        let Some(p) = self.prompt.as_mut() else { return };
        let mut submit = false;
        let mut skip = false;
        egui::Modal::new(egui::Id::unique("pw_prompt")).show(ui.ctx(), |ui| {
            ui.set_width(420.0);
            ui.heading("암호가 걸린 파일");
            ui.label(RichText::new(file_name(&p.path)).strong());
            ui.horizontal(|ui| {
                ui.label("암호");
                let r = ui.add(egui::TextEdit::singleline(&mut p.input).password(true).desired_width(220.0));
                r.request_focus();
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
            });
            if !p.error.is_empty() {
                ui.colored_label(TEXT_ERR, &p.error);
            }
            muted(ui, "암호는 저장하지 않습니다. 이번 업로드에서 입력한 암호는 다음 파일에 먼저 자동으로 시도합니다.");
            ui.horizontal(|ui| {
                if ui.button("열기").clicked() {
                    submit = true;
                }
                if ui.button("이 파일 건너뛰기").clicked() {
                    skip = true;
                }
            });
        });

        if skip {
            let p = self.prompt.take().expect("prompt");
            self.results.push(FileResult { file: file_name(&p.path), ok: false, detail: "건너뜀 (암호 미입력)".into() });
        } else if submit {
            let pw = p.input.clone();
            if matches!(importer::parse(&p.bytes, std::slice::from_ref(&pw)), Err(ReadError::NeedPassword)) {
                p.error = "암호가 맞지 않습니다.".into();
                p.input.clear();
            } else {
                self.passwords.insert(0, pw);
                let p = self.prompt.take().expect("prompt");
                self.try_store(ctx, p.path, p.bytes);
            }
        }
    }
}
