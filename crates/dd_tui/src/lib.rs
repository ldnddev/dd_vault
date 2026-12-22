//! Family chrome (header / body / footer / F1 settings / toasts) for `dd_vault`.

mod ai;
mod app;
mod busy;
mod draw;
mod events;
mod first;
mod git;
mod help;
mod highlight;
mod images;
mod local_graph;
mod move_ui;
mod nav;
mod open_ext;
mod palette;
mod settings;
mod theme;
mod toast_chrome;
mod toasts;
mod tree;
mod watch;

pub use app::run;
pub use theme::{AppTheme, ThemeLoad};

#[cfg(test)]
mod tests;
