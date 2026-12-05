//! Recorder: a keyboard-first audio recorder for Omarchy.
//!
//! The GUI is the default; the commands below work without a display so an
//! agent can list what was recorded.

mod app;
mod audio;
mod i18n;
mod library;
mod theme;

use gtk::glib;

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("open") => app::run(),
        Some("list") => list(&args[1..]),
        Some("dir") => {
            println!("{}", library::recordings_dir().display());
            glib::ExitCode::SUCCESS
        }
        Some("--help" | "-h" | "help") => {
            print_help();
            glib::ExitCode::SUCCESS
        }
        Some("--version" | "-V") => {
            println!("recorder {}", env!("CARGO_PKG_VERSION"));
            glib::ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("recorder: unknown command {other}");
            eprintln!("Try `recorder --help`.");
            glib::ExitCode::FAILURE
        }
    }
}

fn list(args: &[String]) -> glib::ExitCode {
    let json = args.iter().any(|arg| arg == "--json");
    let recordings = library::scan(&library::recordings_dir());
    if json {
        let items: Vec<serde_json::Value> = recordings
            .iter()
            .map(|recording| {
                serde_json::json!({
                    "name": recording.name,
                    "path": recording.path,
                    "duration": recording.duration,
                    "size": recording.size,
                })
            })
            .collect();
        match serde_json::to_string_pretty(&items) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("recorder: {error}");
                return glib::ExitCode::FAILURE;
            }
        }
    } else {
        for recording in recordings {
            println!(
                "{}\t{}\t{}",
                library::format_duration(recording.duration.unwrap_or(0.0)),
                library::format_size(recording.size),
                recording.path.display()
            );
        }
    }
    glib::ExitCode::SUCCESS
}

fn print_help() {
    println!(
        "recorder {}\n\
         A keyboard-first audio recorder for Omarchy.\n\n\
         Usage:\n\
           recorder                 open the recorder\n\
           recorder open            open the recorder\n\
           recorder list [--json]   list recordings without a display\n\
           recorder dir             print the recordings folder\n\
           recorder --version       print the version\n\
           recorder --help          this help\n\n\
         Shortcuts in the window: Space records, P pauses, Enter plays,\n\
         Delete deletes, O opens the folder, ? shows the shortcuts, Q quits.",
        env!("CARGO_PKG_VERSION")
    );
}
