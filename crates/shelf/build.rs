// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

fn main() {
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("../../packaging/shelf.ico")
        .set("ProductName", "Shelf")
        .set("FileDescription", "Shelf")
        .set("CompanyName", "The Shelf contributors")
        .set(
            "LegalCopyright",
            "Copyright the Shelf contributors, MIT license",
        )
        .compile()
        .expect("our own icon is valid");
}
