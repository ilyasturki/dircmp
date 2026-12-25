mod command_line;
mod comparing;
mod dialogs;
mod file_screen;
mod folder_bugs;
mod folder_screen;
mod ignoring;
mod operations;
#[cfg(unix)]
mod outside;
mod packaging;
#[cfg(unix)]
mod remote;
mod settings;
mod support;
mod terminal;
#[cfg(target_os = "linux")]
mod trash;
