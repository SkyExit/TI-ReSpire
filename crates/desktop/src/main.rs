#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod calculator;
mod device;
mod editor;
mod files;
mod highlight;
mod icon;
mod listing;
mod math;
mod mcp_bridge;
mod mcp_setup;
mod perf;
mod ui;
mod ui_calculator;
mod ui_editor;
mod updates;

fn main() -> iced::Result {
    if matches!(
        std::env::args().nth(1).as_deref(),
        Some("--version" | "-V")
    ) {
        println!("{}", updates::VERSION);
        return Ok(());
    }
    iced::application(app::App::boot, app::App::update, ui::view)
        .title("TI-ReSpire")
        .theme(ui::theme)
        .font(include_bytes!("../assets/fonts/Barlow-Regular.ttf").as_slice())
        .font(include_bytes!("../assets/fonts/Barlow-SemiBold.ttf").as_slice())
        .font(include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf").as_slice())
        .default_font(ui::SANS)
        .subscription(app::App::subscription)
        .window(iced::window::Settings {
            size: iced::Size::new(1230.0, 840.0),
            min_size: Some(iced::Size::new(920.0, 610.0)),
            position: iced::window::Position::Centered,
            icon: icon::window(),
            exit_on_close_request: false,
            ..Default::default()
        })
        .run()
}
