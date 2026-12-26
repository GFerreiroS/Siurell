mod api;
mod app;
mod dress;
mod icons;
mod look;
mod menu;
mod motion;
mod pages;
mod palette;
mod passkey;
mod reach;
mod siurell;
mod store;
mod studio;
mod ui;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
