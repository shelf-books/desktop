// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

// Only on Linux can variables move all folders, away from the library of the user.
#![cfg(target_os = "linux")]

use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::TempDir;

fn command(home: &TempDir, arguments: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_shelf-books"));
    command
        .args(arguments)
        .current_dir(home)
        .env("HOME", home.path());
    for name in ["XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_CONFIG_HOME"] {
        command.env(name, home.path().join(name));
    }
    command
}

/// The exit code and what was printed.
fn run(home: &TempDir, arguments: &[&str]) -> (i32, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = command(home, arguments).output().unwrap();
    let printed = [stdout, stderr].map(|it| String::from_utf8(it).unwrap());
    (status.code().unwrap(), printed.concat())
}

fn write(home: &TempDir, name: &str, content: &str) {
    let path = home.path().join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn titles(home: &TempDir) -> Vec<String> {
    let (code, json) = run(home, &["export", "-"]);
    assert_eq!(code, 0, "{json}");
    let items: Value = serde_json::from_str(&json).unwrap();
    let books = items.as_object().unwrap().values();
    let mut titles: Vec<_> = books
        .map(|book| book["title"].as_str().unwrap().to_owned())
        .collect();
    titles.sort();
    titles
}

/// The library, the index of its files and what belongs to the device.
fn databases(home: &TempDir) -> Vec<Vec<u8>> {
    let entries = fs::read_dir(home.path().join("XDG_DATA_HOME/shelf")).unwrap();
    let mut paths: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
    paths.retain(|path| {
        path.extension()
            .is_some_and(|it| it == "db" || it == "files")
    });
    paths.sort();
    paths.iter().map(|path| fs::read(path).unwrap()).collect()
}

#[test]
fn imports_books_folders_and_csv() {
    let home = TempDir::new().unwrap();
    write(&home, "One.txt", "One");
    write(&home, "folder/deep/Two.fb2", "<FictionBook/>");
    write(&home, "folder/broken.epub", "no archive");
    write(&home, "books.CSV", "Title,Author\nThree,Ada\n");

    let paths = ["One.txt", "folder", "books.CSV", "gone.txt"];
    let (code, printed) = run(&home, &[&["import", "--offline"], &paths[..]].concat());

    assert_eq!(code, 1);
    assert!(
        printed.starts_with("Added: 3, already known: 0"),
        "{printed}"
    );
    assert!(printed.contains("folder/broken.epub: "), "{printed}");
    assert!(printed.contains("gone.txt: "), "{printed}");
    assert_eq!(titles(&home).len(), 3);

    let again = run(&home, &["import", "One.txt", "--offline"]);
    assert_eq!(again, (0, "Added: 0, already known: 1\n".into()));
}

#[test]
fn export_never_replaces_a_file() {
    let home = TempDir::new().unwrap();
    write(&home, "One.txt", "One");
    run(&home, &["import", "--offline", "One.txt"]);

    assert_eq!(run(&home, &["export", "all.csv"]), (0, String::new()));
    let csv = fs::read_to_string(home.path().join("all.csv")).unwrap();
    assert!(
        csv.starts_with("Title,Author") && csv.contains("\nOne,"),
        "{csv}"
    );

    write(&home, "mine.json", "mine");
    assert_eq!(run(&home, &["export", "mine.json"]).0, 1);
    assert_eq!(
        fs::read_to_string(home.path().join("mine.json")).unwrap(),
        "mine"
    );
    assert_eq!(run(&home, &["export", "all.txt"]).0, 2);
}

#[test]
fn check_names_missing_and_changed_files() {
    let home = TempDir::new().unwrap();
    for name in ["Changed", "Gone", "Good", "Moved"] {
        write(&home, &format!("in/{name}.txt"), name);
    }
    let files = [
        "in/Changed.txt",
        "in/Gone.txt",
        "in/Good.txt",
        "in/Moved.txt",
    ];
    run(&home, &[&["import", "--offline"], &files[..]].concat());
    assert_eq!(
        run(&home, &["check"]),
        (0, "Checked: 4, with a problem: 0\n".into())
    );

    let folder = home.path().join("Shelf/Unknown");
    fs::write(folder.join("Changed.txt"), "other").unwrap();
    fs::remove_file(folder.join("Gone.txt")).unwrap();
    fs::rename(folder.join("Moved.txt"), home.path().join("Shelf/a.txt")).unwrap();
    let before = databases(&home);
    let (code, printed) = run(&home, &["check"]);

    assert_eq!(code, 1);
    assert!(printed.contains("Changed (): changed"), "{printed}");
    assert!(
        printed.contains("Gone (): the file is missing"),
        "{printed}"
    );
    assert!(
        printed.ends_with("Checked: 4, with a problem: 2\n"),
        "{printed}"
    );
    assert!(databases(&home) == before, "nothing is recorded");
}

#[test]
fn two_programs_can_use_one_library() {
    let home = TempDir::new().unwrap();
    for number in 0..40 {
        write(
            &home,
            &format!("{}/{number}.fb2", number % 2),
            &book(number),
        );
    }
    assert_eq!(titles(&home).len(), 0);

    let imports = ["0", "1"].map(|folder| {
        let mut import = command(&home, &["import", "--offline", folder]);
        import.spawn().unwrap()
    });
    for mut import in imports {
        assert!(import.wait().unwrap().success());
    }

    assert_eq!(titles(&home).len(), 40);
    assert_eq!(run(&home, &["check"]).0, 0);
}

fn book(number: usize) -> String {
    format!(
        "<FictionBook><description><title-info><book-title>Book {number}</book-title>\
         </title-info></description><body><p>{number}</p></body></FictionBook>"
    )
}

#[test]
fn refuses_what_it_does_not_know() {
    let home = TempDir::new().unwrap();
    let unknown: [&[&str]; 6] = [
        &["improt", "a.epub"],
        &["--colour"],
        &["import"],
        &["import", "--ofline", "a.epub"],
        &["export"],
        &["check", "a.epub"],
    ];
    for arguments in unknown {
        let (code, printed) = run(&home, arguments);
        assert_eq!(code, 2, "{arguments:?}");
        assert!(printed.contains("Usage: shelf-books"), "{printed}");
    }
    assert!(!Path::new(&home.path().join("XDG_DATA_HOME")).exists());

    assert_eq!(run(&home, &["--help"]).0, 0);
    let version = concat!("shelf-books ", env!("CARGO_PKG_VERSION"), "\n");
    assert_eq!(run(&home, &["--version"]), (0, version.into()));
}

#[test]
fn asks_nobody_if_the_settings_say_so() {
    let home = tempfile::tempdir().unwrap();
    // A kept answer, named by its question, so that this test needs no internet.
    let answer = r#"{"results": [{"id": 5, "language": "de", "title": "Momo",
        "authors": [{"name": "Ende"}], "year": 1973}]}"#;
    let name = "cef339a1456eb2699541dcf93eddfa917c25302bfda290a175a9abb793805322";
    write(
        &home,
        &format!("XDG_CACHE_HOME/shelf/answers/{name}.json"),
        answer,
    );
    write(&home, "books.csv", "Title,Author\nMomo,Ende");
    let settings = r#"{"is_online": false}"#;
    write(&home, "XDG_DATA_HOME/shelf/settings.json", settings);

    assert_eq!(run(&home, &["import", "books.csv"]).0, 0);

    let (_, json) = run(&home, &["export", "-"]);
    assert!(!json.contains("work:5"), "{json}");
}
