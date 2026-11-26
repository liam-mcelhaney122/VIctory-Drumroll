#[cfg(not(windows))]
fn main() {
    eprintln!("DexNom Runtime warm-up requires Windows.");
}

#[cfg(windows)]
#[path = "../play_launcher.rs"]
mod windows_launcher;

#[cfg(windows)]
fn main() {
    if let Err(error) = windows_launcher::run(true) {
        eprintln!("Warm-up failed\n{error:#}");
        std::process::exit(1);
    }
}
