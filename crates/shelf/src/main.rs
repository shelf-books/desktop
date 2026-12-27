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
mod covers;
mod details;
mod field;
mod folders;
mod library_view;
mod measure;
mod pages;
mod reader;
mod texts;
mod theme;

use anyhow::Result;
use folders::Folders;
use gpui::{
    App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size,
};
use library_view::LibraryView;
use measure::Measurement;
use std::{env, path::Path, time::Instant};

fn main() -> Result<()> {
    let started = Instant::now();
    keep_memory_small();

    let arguments: Vec<_> = env::args().skip(1).collect();
    let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
    match arguments[..] {
        ["--measure"] => measure::with_invented_books(),
        ["--measure", folder] => {
            let folders = Folders::inside(Path::new(folder));
            show(folders, Some(Measurement::new(started)));
            Ok(())
        }
        _ => {
            show(Folders::of_system()?, None);
            Ok(())
        }
    }
}

/// Otherwise glibc keeps about 25 MB from loading books and covers for later.
fn keep_memory_small() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: no other thread runs yet.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
    }
}

fn show(folders: Folders, measurement: Option<Measurement>) {
    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        theme::load_fonts(cx);
        library_view::bind_keys(cx);
        reader::bind_keys(cx);
        field::bind_keys(cx);

        let bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(960.0), px(560.0))),
            titlebar: Some(TitlebarOptions {
                title: Some("Shelf".into()),
                ..Default::default()
            }),
            app_id: Some("bid.shlf.Shelf".into()),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            cx.new(|cx| LibraryView::new(folders, measurement, window, cx))
        })
        .detach_and_log_err(cx);
    });
}
