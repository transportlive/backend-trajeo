//! The rules of `docs/architecture.md` that a program can check.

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

/// A module talks to another through its service and its model only.
#[test]
fn modules_do_not_reach_into_each_other() {
    for folder in folders("src/modules") {
        for path in rust_files(&folder) {
            for line in fs::read_to_string(&path).unwrap().lines() {
                for other in folders("src/modules").iter().filter(|o| **o != folder) {
                    for layer in ["controller", "dto", "repository"] {
                        let inside = format!("modules::{}::{layer}", name(other));
                        assert!(!line.contains(&inside), "{}: {line}", path.display());
                    }
                }
            }
        }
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
}
