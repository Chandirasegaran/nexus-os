use nexus_terminal::{app, cli, config, ipc};
use std::process::ExitCode;

fn main() -> ExitCode {
    let request = match cli::parse(std::env::args().skip(1), std::env::current_dir().ok()) {
        Ok(cli::Parsed::Run(r)) => *r,
        Ok(cli::Parsed::Print(text)) => {
            println!("{text}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("nexus-terminal: {e}\n{}", cli::HELP);
            return ExitCode::from(2);
        }
    };
    let listener = match ipc::claim(&request) {
        ipc::Start::Sent => return ExitCode::SUCCESS,
        ipc::Start::Listen(l) => Some(l),
        ipc::Start::Alone => None,
    };
    // The software renderer unless the settings ask for the graphics chip.
    if std::env::var_os("ICED_BACKEND").is_none() {
        let backend = if config::load().0.needs_gpu() {
            "wgpu,tiny-skia"
        } else {
            "tiny-skia"
        };
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var("ICED_BACKEND", backend);
        }
    }
    app::prepare(request, listener);
    let result = iced::daemon(app::App::boot, app::App::update, app::App::view)
        .title(app::App::title)
        .subscription(app::App::subscription)
        .default_font(nexus_ui::ui_font())
        .style(|_: &app::App, _| iced::theme::Style {
            background_color: iced::Color::TRANSPARENT,
            text_color: iced::Color::WHITE,
        })
        .antialiasing(true)
        .run();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nexus-terminal: {e}");
            ExitCode::FAILURE
        }
    }
}
