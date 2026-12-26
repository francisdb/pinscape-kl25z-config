use clap::Parser;
use pinscape_kl25z_config::{
    app::{App, WIDTH},
    cli,
};

fn main() -> std::process::ExitCode {
    env_logger::Builder::from_env(
        env_logger::Env::default()
            .default_filter_or("error,pinscape_kl25z_config=info,pinscape_kl25z_core=info"),
    )
    .init();
    let options = cli::Options::parse();
    if let Some(command) = &options.command {
        return match cli::run(command, &options, &mut std::io::stdout()) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                std::process::ExitCode::FAILURE
            }
        };
    }
    let window = iced::application(move || App::new(&options), App::update, App::view)
        .title(App::title)
        .theme(App::theme)
        .scale_factor(App::zoom)
        // Unwritten settings are asked about, and outputs switched off.
        .exit_on_close_request(false)
        .subscription(App::subscription)
        .window_size((WIDTH, 860.0));
    match window.run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("can't open a window: {e}\nWithout a screen, use the commands: see --help");
            std::process::ExitCode::FAILURE
        }
    }
}
