// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

// Without this, Windows opens a console beside the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// A shortcut with Ctrl, or with Cmd on macOS.
macro_rules! secondary {
    ($key:literal) => {
        match cfg!(target_os = "macos") {
            true => concat!("cmd-", $key),
            false => concat!("ctrl-", $key),
        }
    };
}

/// One of our icons, for `theme::icon`.
macro_rules! icon {
    ($name:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/icons/",
            $name,
            ".svg"
        ))
        .as_slice()
    };
}

mod books;
mod care;
mod catalogue;
mod command;
mod covers;
mod details;
mod devices;
mod field;
mod filters;
mod folders;
mod groups;
mod keeper;
mod library_view;
mod measure;
mod notes;
mod pages;
mod places;
mod reader;
mod recommendations;
mod review;
mod settings;
mod several;
mod sides;
mod sources;
mod statistics;
mod suggestions;
mod texts;
mod theme;

use anyhow::Result;
use folders::Folders;
use gpui::{App, TitlebarOptions, WindowOptions, prelude::*};
use library_view::{LibraryView, Start};
use measure::Measurement;
use std::{
    env,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Instant,
};

fn main() -> Result<ExitCode> {
    let started = Instant::now();
    keep_memory_small();

    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let words: Vec<_> = arguments.iter().map(|it| it.to_string_lossy()).collect();
    let words: Vec<_> = words.iter().map(|it| it.as_ref()).collect();
    if !words.is_empty() {
        command::attach_console();
    }

    match words[..] {
        ["--measure"] => measure::with_invented_books()?,
        ["--measure", _] => {
            let folders = Folders::inside(Path::new(&arguments[1]));
            show(Start::new(folders), Some(Measurement::new(started)));
        }
        ["import", ..] => return command::import(&arguments[1..]),
        ["export", _] => return command::export(Path::new(&arguments[1])),
        ["check"] => return command::check(),
        ["-h" | "--help"] => println!("{}", command::USAGE),
        ["-V" | "--version"] => println!("shelf-books {}", env!("CARGO_PKG_VERSION")),
        // A file manager gives the books to open.
        _ if arguments.iter().all(|it| Path::new(it).exists()) => {
            let mut start = Start::new(Folders::of_system()?);
            start.files = arguments.iter().map(PathBuf::from).collect();
            show(start, None);
        }
        _ => return Ok(command::refuse(&format!("Unknown: {}", words.join(" ")))),
    }
    Ok(ExitCode::SUCCESS)
}

/// Otherwise glibc keeps about 25 MB from loading books and covers for later.
fn keep_memory_small() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: no other thread runs yet.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
    }
}

fn show(start: Start, measurement: Option<Measurement>) {
    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        theme::load_fonts(cx);
        library_view::bind_keys(cx);
        reader::bind_keys(cx);
        field::bind_keys(cx);

        let bounds = start.left().bounds(cx);
        let options = WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: Some(settings::SMALLEST_WINDOW),
            titlebar: Some(TitlebarOptions {
                title: Some("Shelf".into()),
                ..Default::default()
            }),
            app_id: Some("bid.shlf.Shelf".into()),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            cx.new(|cx| LibraryView::new(start, measurement, window, cx))
        })
        .detach_and_log_err(cx);
    });
}
