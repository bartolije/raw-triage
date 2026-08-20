// Masque la console qui s'ouvrirait sous Windows en release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    raw_triage_lib::run()
}
