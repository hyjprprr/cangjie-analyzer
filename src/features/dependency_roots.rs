//! Discover source roots of Cangjie dependencies that are NOT already covered by
//! the (widened) project tree.
//!
//! The project tree is indexed as a whole, so path dependencies inside it are already
//! covered. What is missing are git/registry dependencies cached under `~/.cjpm`, whose
//! sources OpenIDEA will open read-only (they are outside the project root). We scan
//! `cjpm.toml` manifests for `[package].name` + `src-dir`, and only add a cache root
//! when no package of that name exists in the project (avoids duplicate jump targets).

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Directories that are never dependency source roots (samples / tests / build output).
const SKIP_DIRS: &[&str] = &[
    ".git", ".idea", "target", "build", "node_modules", ".cache", "samples", "sample", "test", "tests",
    "benchmark", "benchmarks", "examples",
];

/// A manifest's identity: package name and its resolved source dir.
struct Manifest {
    name: String,
    src_dir: PathBuf,
}

/// Extra source roots outside `project_root` that should be added to the index.
pub fn extra_roots(project_root: &Path) -> Vec<PathBuf> {
    extra_roots_from(project_root, &cjpm_home())
}

/// Same as `extra_roots` but with an explicit cache base list (testable).
pub fn extra_roots_from(project_root: &Path, cache: &[PathBuf]) -> Vec<PathBuf> {
    let project_packages = package_names(project_root);

    let mut cache_manifests: Vec<Manifest> = Vec::new();
    for base in cache.iter() {
        for path in find_manifests(base) {
            if let Some(m) = parse_manifest(&path) {
                // Only add roots that actually contain sources.
                if !has_cj_files(&m.src_dir) {
                    continue;
                }
                // Skip packages already provided by the project tree.
                if project_packages.contains(&m.name) {
                    continue;
                }
                cache_manifests.push(m);
            }
        }
    }

    // Dedup by package name: one cache root per package. Sort paths so the choice is
    // deterministic when several cached commits exist.
    cache_manifests.sort_by(|a, b| a.name.cmp(&b.name).then(a.src_dir.cmp(&b.src_dir)));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for m in cache_manifests {
        if seen.insert(m.name.clone()) {
            out.push(m.src_dir);
        }
    }
    out
}

/// Package names declared by any `cjpm.toml` under `root`.
fn package_names(root: &Path) -> HashSet<String> {
    find_manifests(root)
        .into_iter()
        .filter_map(|p| parse_manifest(&p))
        .map(|m| m.name)
        .collect()
}

/// Recursively find `cjpm.toml` files, skipping non-source directories.
fn find_manifests(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if SKIP_DIRS.contains(&name.as_str()) {
                    continue;
                }
                walk(&path, out);
            } else if name == "cjpm.toml" {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

/// Minimal `[package]` parser: reads `name` and `src-dir` (quoted string values).
fn parse_manifest(path: &Path) -> Option<Manifest> {
    let text = fs::read_to_string(path).ok()?;
    let mut in_package = false;
    let mut name = None;
    let mut src_dir = "src".to_string();
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_package = line == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            let value = value.trim().trim_matches('"').trim();
            match key {
                "name" => name = Some(value.to_string()),
                "src-dir" => src_dir = value.to_string(),
                _ => {}
            }
        }
    }
    let name = name?;
    let dir = path.parent()?;
    let src = dir.join(&src_dir);
    Some(Manifest { name, src_dir: src })
}

fn has_cj_files(root: &Path) -> bool {
    fn walk(dir: &Path) -> bool {
        let Ok(entries) = fs::read_dir(dir) else { return false };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let name = entry.file_name().to_string_lossy().to_string();
                if SKIP_DIRS.contains(&name.as_str()) {
                    continue;
                }
                if walk(&path) {
                    return true;
                }
            } else if path.extension().and_then(|e| e.to_str()) == Some("cj") {
                return true;
            }
        }
        false
    }
    walk(root)
}

/// `~/.cjpm` on this machine: USERPROFILE on Windows, HOME elsewhere.
fn cjpm_home() -> Vec<PathBuf> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let mut out = Vec::new();
    if let Some(home) = home {
        for sub in ["git", "repository"] {
            let p = home.join(".cjpm").join(sub);
            if p.is_dir() {
                out.push(p);
            }
        }
    }
    out
}
