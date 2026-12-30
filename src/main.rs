#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod articles;
mod comparison;
mod feeds;
mod library;

fn main() {
    pulse_ui::run("Reader", app::Reader::new);
}
