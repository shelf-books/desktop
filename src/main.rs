// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

mod books;
mod measure;
mod window;

use books::Library;
use gpui::{
    App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size,
};
use measure::Measurement;
use std::{env, thread, time::Instant};
use window::Shelf;

fn main() {
    let started = Instant::now();
    let measured = env::args().any(|argument| argument == "--measure");

    // Opening the window takes longer than loading, so do both at once.
    let library = thread::spawn(Library::invented);

    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| cx.quit()).detach();

        let bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Shelf".into()),
                ..Default::default()
            }),
            app_id: Some("bid.shlf.Shelf".into()),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let measurement = measured.then(|| Measurement::new(started));
            let library = library.join().expect("the library loads");
            let shelf = cx.new(|cx| Shelf::new(library, measurement, cx));
            shelf.update(cx, |shelf, cx| {
                window.focus(&shelf.focus, cx);
                cx.on_next_frame(window, Shelf::measure);
            });
            shelf
        })
        .detach_and_log_err(cx);
    });
}
