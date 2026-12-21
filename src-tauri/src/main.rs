#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Some(code) = termfaro_lib::run_askpass_helper() {
        std::process::exit(code);
    }
    termfaro_lib::run();
}
