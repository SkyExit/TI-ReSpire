#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod calculator;
mod device;
mod editor;
mod files;
mod highlight;
mod i18n;
mod icon;
mod listing;
mod live;
mod math;
mod mcp_bridge;
mod numbers;
mod perf;
mod ui;
mod ui_calculator;
mod ui_editor;
mod updates;

const DEFAULT_WINDOW_SIZE: iced::Size = iced::Size::new(1230.0, 960.0);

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
            size: DEFAULT_WINDOW_SIZE,
            min_size: Some(iced::Size::new(920.0, 610.0)),
            position: iced::window::Position::Centered,
            icon: icon::window(),
            #[cfg(target_os = "linux")]
            platform_specific: iced::window::settings::PlatformSpecific {
                application_id: "ti-respire".into(),
                ..Default::default()
            },
            exit_on_close_request: false,
            ..Default::default()
        })
        .run()
}
