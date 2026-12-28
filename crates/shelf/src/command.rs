// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! The command line, which does the same as the app without a window.

use crate::{folders::Folders, settings::Settings};
use anyhow::{Context, Result};
use library::{FileState, Find, Library, Order, find_books};
use std::{
    collections::HashSet,
    ffi::OsString,
    fs::{self, File},
    io::{self, Write},
    path::Path,
    process::ExitCode,
    sync::Arc,
};

pub const USAGE: &str = "\
Usage: shelf-books [COMMAND | FILE...]

Without a command, the app opens. It adds the files, and shows the book if it is only one.

Commands:
  import [--offline] PATH...  Add books, folders of books, a Calibre folder, or a CSV
                              file by Goodreads, StoryGraph or Shelf. With --offline,
                              or if the settings say so, books are not looked up
                              on shlf.bid
  export FILE                 Write all books to a new .csv or .json file, or as JSON
                              to the standard output if FILE is -
  check                       Find books whose file is missing, changed or broken

Options:
  -h, --help                  Show this help
  -V, --version               Show the version";

/// On Windows, a program with a window has no console, not even the one it runs in.
pub fn attach_console() {
    #[cfg(windows)]
    // SAFETY: the function takes no pointers. Without a console it only returns an error.
    unsafe {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

pub fn refuse(reason: &str) -> ExitCode {
    eprintln!("{reason}\n\n{USAGE}");
    ExitCode::from(2)
}

pub fn import(arguments: &[OsString]) -> Result<ExitCode> {
    let is_option = |it: &&OsString| it.to_string_lossy().starts_with('-');
    let (options, paths): (Vec<_>, Vec<_>) = arguments.iter().partition(is_option);
    if let Some(option) = options.iter().find(|it| **it != "--offline") {
        return Ok(refuse(&format!("Unknown option: {}", option.display())));
    }
    if paths.is_empty() {
        return Ok(refuse("Nothing to import"));
    }

    let folders = Folders::of_system()?;
    let is_online = options.is_empty() && Settings::read(&folders.settings()).is_online;
    let catalogue = folders.catalogue(Arc::new(is_online.into()));
    let find =
        |isbn: &str, title: &str, author: &str| catalogue.find(isbn, title, author);
    let mut library = folders.open()?;
    let books = library.shelf(Order::Added)?.books.into_iter();
    let known: HashSet<_> = books.map(|book| book.item).collect();

    let mut read = HashSet::new();
    let mut failed = Vec::new();
    for path in paths.into_iter().map(Path::new) {
        match import_path(&mut library, path, &find, &mut failed) {
            Ok(books) => read.extend(books),
            Err(error) => failed.push(format!("{}: {error:#}", path.display())),
        }
    }

    let added = read.difference(&known).count();
    println!("Added: {added}, already known: {}", read.len() - added);
    if failed.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    eprintln!("Could not be read:\n{}", failed.join("\n"));
    Ok(ExitCode::FAILURE)
}

fn import_path(
    library: &mut Library,
    path: &Path,
    find: Find,
    failed: &mut Vec<String>,
) -> Result<Vec<String>> {
    if path.join("metadata.db").is_file() {
        return library.import_calibre(path, true, find, failed);
    }
    if has_ending(path, "csv") {
        return library.import_csv(path, find);
    }

    // `find_books` leaves out what does not exist.
    fs::metadata(path)?;
    let files = find_books(&[path.into()]);
    let mut books = Vec::new();
    for (book, file) in library.add(&files, find)?.into_iter().zip(&files) {
        match book {
            Ok(book) => books.push(book),
            Err(error) => failed.push(format!("{}: {error:#}", file.display())),
        }
    }
    Ok(books)
}

pub fn export(file: &Path) -> Result<ExitCode> {
    let is_output = file == Path::new("-");
    let is_csv = has_ending(file, "csv");
    if !is_output && !is_csv && !has_ending(file, "json") {
        return Ok(refuse("The name of the file has to end with .csv or .json"));
    }

    let library = Folders::of_system()?.open()?;
    let content = match is_csv {
        true => library.export_csv()?,
        false => library.export_json()? + "\n",
    };
    if is_output {
        io::stdout().write_all(content.as_bytes())?;
        return Ok(ExitCode::SUCCESS);
    }
    File::create_new(file)
        .and_then(|mut file| file.write_all(content.as_bytes()))
        .with_context(|| format!("Cannot write {}", file.display()))?;
    Ok(ExitCode::SUCCESS)
}

pub fn check() -> Result<ExitCode> {
    let checked = Folders::of_system()?.open()?.check()?;
    let (mut problems, mut elsewhere) = (0, 0);
    for (book, state) in &checked {
        match state {
            FileState::Good => {}
            FileState::Elsewhere => elsewhere += 1,
            FileState::Bad(problem) => {
                println!("{} ({}): {problem}", book.title, book.author);
                problems += 1;
            }
        }
    }

    if elsewhere > 0 {
        println!("Only on another device: {elsewhere}");
    }
    let here = checked.len() - elsewhere;
    println!("Checked: {here}, with a problem: {problems}");
    Ok(match problems {
        0 => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    })
}

fn has_ending(path: &Path, ending: &str) -> bool {
    path.extension()
        .is_some_and(|it| it.eq_ignore_ascii_case(ending))
}
