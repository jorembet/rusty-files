fn main() -> eframe::Result {
    if std::env::args().nth(1).as_deref() == Some("--transfer-worker") {
        rusty_files::gui::state::run_transfer_worker();
        return Ok(());
    }
    rusty_files::gui::run()
}
