// 릴리스 빌드에서는 콘솔 창을 띄우지 않는다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod db;
mod export;
mod importer;
mod model;
mod process;
mod report;
mod ui;
mod util;

// 실제 거래내역으로 하는 검증(개인 데이터라 저장소에 없음): cargo test --features private-verify -- --ignored
#[cfg(all(test, feature = "private-verify"))]
mod verify_tests;

use std::path::PathBuf;

/// DB 파일은 exe 옆에 둔다(폴더째 옮기면 그대로 사용).
fn db_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("chungwonmon.db")
}

fn main() -> eframe::Result {
    let path = db_path();
    let ctx = db::open(&path).and_then(|conn| ui::Ctx::new(conn, path.clone()));
    let ctx = match ctx {
        Ok(c) => c,
        Err(e) => {
            rfd::MessageDialog::new()
                .set_title("청운몬 회계")
                .set_description(format!("DB를 열 수 없습니다: {}\n{e}", path.display()))
                .show();
            return Ok(());
        }
    };
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_title("청운몬 회계").with_inner_size([1320.0, 860.0]).with_min_inner_size([1000.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native("청운몬 회계", options, Box::new(|cc| Ok(Box::new(app::App::new(cc, ctx)))))
}
