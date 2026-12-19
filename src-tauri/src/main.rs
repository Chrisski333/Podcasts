// Entry point of the desktop program. The whole program lives in the library (lib.rs) so that the same code also serves as the entry point
// of the mobile apps (Android/iOS), which load the library instead of starting this binary.
// windows_subsystem = "windows": no console window next to the program on Windows (release builds only).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    mediaverse_podcasts_lib::run()
}
