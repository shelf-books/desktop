// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

fn main() {
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("../../packaging/shelf.ico")
        .set("ProductName", "Shelf")
        .set("FileDescription", "Shelf")
        .compile()
        .expect("our own icon is valid");
}
