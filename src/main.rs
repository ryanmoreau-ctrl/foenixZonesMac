use std::process::ExitCode;

use foenixzones::{APP_NAME, VERSION, daemon, editor, macos, settings_window};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version") {
        println!("{APP_NAME} {VERSION}");
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--editor") {
        let rest: Vec<String> = args
            .into_iter()
            .skip(1)
            .filter(|a| a != "--editor")
            .collect();
        return ExitCode::from(editor::run_editor(&rest) as u8);
    }
    if args.iter().any(|a| a == "--settings") {
        return ExitCode::from(settings_window::run_settings() as u8);
    }
    if args.iter().any(|a| a == "--restore-macos") {
        macos::EdgeTiling.restore();
        println!("Restored the macOS window tiling settings");
        return ExitCode::SUCCESS;
    }
    ExitCode::from(daemon::run_daemon() as u8)
}
