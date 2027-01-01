#![windows_subsystem = "windows"]
mod mpv;
mod ui;

/// Breadcrumbs in startup.log beside the program, to find where startup fails.
pub fn log(step: &str) {
    use std::io::Write;
    let Ok(exe) = std::env::current_exe() else { return };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(exe.with_file_name("startup.log")) {
        let _ = writeln!(f, "{step}");
    }
}

fn main() {
    log("main started");
    unsafe { ui::run() }
}
