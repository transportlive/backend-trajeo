//! The rules of `docs/architecture.md` that a program can check.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_LINES: usize = 500;
const LAYERS: [&str; 5] = ["model.rs", "dto.rs", "response.rs", "service.rs", "controller.rs"];

fn root(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(rust_files(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
    found
}

fn folders(of: &str) -> Vec<PathBuf> {
    let entries = fs::read_dir(root(of)).unwrap().map(|e| e.unwrap().path());
    entries.filter(|p| p.is_dir()).collect()
}

/// What the carriers share, next to their own folders.
const SHARED: [&str; 4] = ["estimate", "gtfs_rt", "merge", "polling"];

fn carriers() -> Vec<PathBuf> {
    folders("src/carriers").into_iter().filter(|p| !SHARED.contains(&name(p))).collect()
}

fn name(path: &Path) -> &str {
    path.file_name().unwrap().to_str().unwrap()
}

#[test]
fn no_file_is_longer_than_the_limit() {
    for dir in ["src", "tests", "examples"] {
        for path in rust_files(&root(dir)) {
            let lines = fs::read_to_string(&path).unwrap().lines().count();
            assert!(lines <= MAX_LINES, "{} has {lines} lines", path.display());
        }
    }
}

#[test]
fn every_module_and_carrier_has_its_five_files() {
    let (modules, carriers) = (folders("src/modules"), carriers());
    assert!(modules.len() >= 20 && !carriers.is_empty());
    for folder in modules.iter().chain(&carriers) {
        for file in LAYERS {
            assert!(folder.join(file).is_file(), "{} has no {file}", folder.display());
        }
    }
}

#[test]
fn layers_keep_to_their_role() {
    for path in rust_files(&root("src/modules")) {
        let text = fs::read_to_string(&path).unwrap();
        if ["model.rs", "service.rs", "repository.rs"].contains(&name(&path)) {
            assert!(!text.contains("axum"), "{} knows about HTTP", path.display());
        }
        if name(&path) == "service.rs" {
            assert!(!code(&path).contains("json!("), "{} writes JSON", path.display());
        }
        if name(&path) == "response.rs" {
            let reads = text.contains("Timetable") || text.contains("Database");
            assert!(!reads, "{} reads data", path.display());
        }
        if name(&path) != "repository.rs" {
            let has_sql = ["SELECT ", "INSERT ", "DELETE FROM ", "UPDATE "];
            assert!(!has_sql.iter().any(|s| text.contains(s)), "{} has SQL", path.display());
        }
    }
}

/// What a module offers to the others, besides its `service` and its `model`.
const SHARED_PARTS: [(&str, &str); 11] = [
    ("accounts", "extract"),
    ("accounts", "response"),
    ("history", "film"),
    ("reports", "bodies"),
    ("reports", "crowding"),
    ("statistics", "area"),
    ("statistics", "commute"),
    ("statistics", "report"),
    ("statistics", "response"),
    ("vehicles", "eta"),
    ("vehicles", "frame"),
];

/// The live state shows what riders say, and a report is about a live vehicle.
const KNOWN_CYCLE: (&str, &str) = ("vehicles", "reports");

/// Code of a file without its unit tests, which may use anything.
fn code(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap();
    text.split("#[cfg(test)]\nmod ").next().unwrap().to_owned()
}

/// The modules used by a module, each with the part that is used.
fn uses(folder: &Path) -> BTreeSet<(String, String)> {
    let mut found = BTreeSet::new();
    let is_test = |p: &PathBuf| p.components().any(|c| c.as_os_str() == "tests");
    let files = rust_files(folder).into_iter();
    for path in files.filter(|p| name(p) != "tests.rs" && !is_test(p)) {
        for after in code(&path).split("modules::").skip(1) {
            if let Some((group, _)) = after.strip_prefix('{').and_then(|g| g.split_once('}')) {
                let names = group.split(',').map(str::trim).filter(|n| !n.is_empty());
                found.extend(names.map(|n| (n.to_owned(), "service".to_owned())));
                continue;
            }
            let mut words = after.split(|c: char| !c.is_alphanumeric() && c != '_');
            let module = words.next().unwrap().to_owned();
            // Between the two words, `::` is an empty one.
            let part = words.find(|w| !w.is_empty()).unwrap_or_default().to_owned();
            found.insert((module, part));
        }
    }
    found.retain(|(module, _)| module != name(folder));
    found
}

/// A module talks to another through its service and its model, or a part that is
/// meant for the others.
#[test]
fn modules_do_not_reach_into_each_other() {
    let mut shared = BTreeSet::new();
    for folder in folders("src/modules") {
        for (module, part) in uses(&folder) {
            if ["service", "model"].contains(&part.as_str()) {
                continue;
            }
            let known = SHARED_PARTS.iter().find(|p| **p == (module.as_str(), part.as_str()));
            assert!(known.is_some(), "{} uses {module}::{part}", folder.display());
            shared.insert(known);
        }
    }
    assert_eq!(shared.len(), SHARED_PARTS.len(), "a part is not shared any more");
}

/// Otherwise none of them can be understood, or changed, alone.
#[test]
fn modules_do_not_depend_on_each_other_in_a_circle() {
    let mut left: BTreeMap<String, BTreeSet<String>> = folders("src/modules")
        .iter()
        .map(|f| (name(f).to_owned(), uses(f).into_iter().map(|(module, _)| module).collect()))
        .collect();
    let (from, to) = KNOWN_CYCLE;
    assert!(left.get_mut(from).unwrap().remove(to), "the exception is of no use any more");
    // Takes away those that need nobody, until none is left.
    while !left.is_empty() {
        let free: Vec<String> =
            left.iter().filter(|(_, needs)| needs.is_empty()).map(|(m, _)| m.clone()).collect();
        assert!(!free.is_empty(), "a circle among {left:#?}");
        left.retain(|module, _| !free.contains(module));
        left.values_mut().for_each(|needs| needs.retain(|module| !free.contains(module)));
    }
}

#[test]
fn the_core_and_the_carriers_know_no_module() {
    // The tests of the schema go through the repositories of every module.
    let files = rust_files(&root("src/core"));
    for path in files.iter().filter(|p| name(p) != "tests.rs") {
        let text = fs::read_to_string(path).unwrap();
        for foreign in ["crate::modules", "crate::app", "crate::carriers"] {
            assert!(!text.contains(foreign), "{} uses {foreign}", path.display());
        }
    }
    let carriers = carriers();
    for folder in &carriers {
        for path in rust_files(folder) {
            let text = fs::read_to_string(&path).unwrap();
            for other in carriers.iter().filter(|o| *o != folder) {
                let foreign = format!("carriers::{}", name(other));
                assert!(!text.contains(&foreign), "{} uses {foreign}", path.display());
            }
        }
    }
    // Those that keep the live state up to date know it, and nothing else.
    let files = rust_files(&root("src/carriers")).into_iter();
    for path in files.filter(|p| !name(p).contains("tests")) {
        for after in code(&path).split("crate::modules::").skip(1) {
            assert!(after.starts_with("vehicles::engine"), "{}", path.display());
        }
    }
}
