//! Workspace-wide go-to-definition from tree-sitter declarations.
//!
//! The official Cangjie LSP declares `definitionProvider` but, in an uncompiled / OHOS
//! workspace, answers `null` for every symbol. OpenIDEA tries each server that supports
//! `definition` and uses the first non-empty answer, so we index declarations from all
//! `.cj` files and answer with their locations.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use tower_lsp::lsp_types::{Location, Position, Range, Url};
use tree_sitter::{Parser, Query, QueryCursor, StreamingIterator};

use crate::document::Document;

const DEFINITIONS: &str = include_str!("../../queries/definitions.scm");

/// One declaration site: a name, the file it lives in, and its range.
#[derive(Clone, Debug)]
pub struct Definition {
    pub uri: Url,
    pub range: Range,
    pub kind: String,
}

/// name -> declaration sites (a name can be declared in several files).
#[derive(Clone, Debug, Default)]
pub struct DefinitionIndex {
    by_name: HashMap<String, Vec<Definition>>,
}

impl DefinitionIndex {
    /// Build the index by parsing every `.cj` file under each root.
    pub fn build(root: &Path) -> Self {
        Self::build_roots(&[root.to_path_buf()])
    }

    /// Build the index across multiple source roots (project + dependency caches).
    pub fn build_roots(roots: &[PathBuf]) -> Self {
        let language = crate::cangjie_language();
        let query = Query::new(&language, DEFINITIONS).expect("invalid definitions.scm");
        let names = query.capture_names();
        let (name_idx, def_idx) = (
            names.iter().position(|n| *n == "name"),
            names.iter().position(|n| *n == "def"),
        );
        let mut parser = Parser::new();
        parser.set_language(&language).expect("load cangjie grammar");
        let mut cursor = QueryCursor::new();
        let mut index = DefinitionIndex::default();
        // Dedup identical (name, uri, range) declarations across overlapping roots.
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

        for root in roots {
            for path in cangjie_files(root) {
                let Ok(text) = fs::read_to_string(&path) else { continue };
                let Some(tree) = parser.parse(&text, None) else { continue };
                let Ok(uri) = Url::from_file_path(&path) else { continue };
                let starts = crate::util::line_starts(&text);

                let mut matches = cursor.matches(&query, tree.root_node(), text.as_bytes());
                while let Some(m) = matches.next() {
                    let (Some(name_idx), Some(def_idx)) = (name_idx, def_idx) else { break };
                    let name_node = match m.captures.iter().find(|c| c.index as usize == name_idx) {
                        Some(c) => c.node,
                        None => continue,
                    };
                    let name = &text[name_node.byte_range()];
                    if name.is_empty() {
                        continue;
                    }
                    let kind = m
                        .captures
                        .iter()
                        .find(|c| c.index as usize == def_idx)
                        .map(|c| c.node.kind().to_string())
                        .unwrap_or_default();
                    let range = Range::new(
                        crate::util::point_to_position(&text, name_node.start_position(), &starts),
                        crate::util::point_to_position(&text, name_node.end_position(), &starts),
                    );
                    let key = format!(
                        "{}|{}|{}:{}-{}:{}",
                        name,
                        uri,
                        range.start.line,
                        range.start.character,
                        range.end.line,
                        range.end.character
                    );
                    if !seen.insert(key) {
                        continue;
                    }
                    index.by_name.entry(name.to_string()).or_default().push(Definition {
                        uri: uri.clone(),
                        range,
                        kind,
                    });
                }
            }
        }
        index
    }

    /// Locations for `name`, optionally preferring declarations in `prefer_uri`.
    pub fn locations(&self, name: &str, prefer_uri: Option<&Url>) -> Vec<Location> {
        let Some(defs) = self.by_name.get(name) else { return Vec::new() };
        let mut out: Vec<Definition> = defs.clone();
        if let Some(u) = prefer_uri {
            out.sort_by_key(|d| (d.uri.as_str() != u.as_str()) as u8);
        }
        out.into_iter().map(|d| Location::new(d.uri, d.range)).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }

    /// All declarations as (name, definition) pairs, for workspace symbol / completion.
    pub fn all(&self) -> impl Iterator<Item = (&str, &Definition)> {
        self.by_name.iter().flat_map(|(name, defs)| defs.iter().map(move |d| (name.as_str(), d)))
    }
}

/// All `(name, declaration_kind)` pairs in a single (possibly unsaved) document.
pub fn declarations_in(doc: &Document) -> Vec<(String, String)> {
    let language = crate::cangjie_language();
    let Ok(query) = Query::new(&language, DEFINITIONS) else { return Vec::new() };
    let names = query.capture_names();
    let (Some(name_idx), Some(def_idx)) = (
        names.iter().position(|n| *n == "name"),
        names.iter().position(|n| *n == "def"),
    ) else { return Vec::new() };
    let bytes = doc.text.as_bytes();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&query, doc.tree.root_node(), bytes);
    let mut out = Vec::new();
    while let Some(m) = matches.next() {
        let Some(name_node) = m.captures.iter().find(|c| c.index as usize == name_idx) else { continue };
        let name = &doc.text[name_node.node.byte_range()];
        let kind = m
            .captures
            .iter()
            .find(|c| c.index as usize == def_idx)
            .map(|c| c.node.kind().to_string())
            .unwrap_or_default();
        out.push((name.to_string(), kind));
    }
    out
}

/// Declaration locations for `name` in a single (possibly unsaved) document.
pub fn locations_in(doc: &Document, name: &str) -> Vec<Location> {
    let language = crate::cangjie_language();
    let Ok(query) = Query::new(&language, DEFINITIONS) else { return Vec::new() };
    let names = query.capture_names();
    let (Some(name_idx), Some(def_idx)) = (
        names.iter().position(|n| *n == "name"),
        names.iter().position(|n| *n == "def"),
    ) else { return Vec::new() };
    let bytes = doc.text.as_bytes();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&query, doc.tree.root_node(), bytes);
    let mut out = Vec::new();
    while let Some(m) = matches.next() {
        let name_node = match m.captures.iter().find(|c| c.index as usize == name_idx) {
            Some(c) => c.node,
            None => continue,
        };
        if doc.text[name_node.byte_range()] != *name {
            continue;
        }
        let _ = def_idx;
        out.push(Location::new(doc.uri.clone(), doc.node_range(name_node)));
    }
    out
}

/// The identifier under `pos` in `doc`, if the position sits on one.
pub fn identifier_at(doc: &Document, pos: Position) -> Option<String> {
    let point = tree_sitter::Point::new(pos.line as usize, pos.character as usize);
    let node = doc
        .tree
        .root_node()
        .named_descendant_for_point_range(point, point)
        .or_else(|| doc.tree.root_node().descendant_for_point_range(point, point))?;
    let text = &doc.text[node.byte_range()];
    if text.is_empty() {
        return None;
    }
    // Identifiers are word-like; skip punctuation/operators (keywords have no declaration).
    let ident = text.trim_matches(|c: char| !(c.is_alphanumeric() || c == '_'));
    if ident.is_empty() {
        return None;
    }
    Some(ident.to_string())
}

/// Recursively collect `.cj` files, skipping common non-source directories.
fn cangjie_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect(root, &mut out);
    out
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if matches!(name.as_str(), ".git" | ".idea" | "target" | "build" | "node_modules" | ".cache") {
                continue;
            }
            collect(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("cj") {
            out.push(path);
        }
    }
}

/// Widen a server root to its enclosing multi-module project, so sibling modules
/// (path dependencies in cjpm.toml) are indexed too. E.g. .../cjapp/entry -> .../cjapp.
pub fn widen_root(start: &Path) -> PathBuf {
    let mut cur = start.to_path_buf();
    while let Some(parent) = cur.parent() {
        let sibling_module = fs::read_dir(parent)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .any(|e| e.path() != cur && e.path().is_dir() && e.path().join("cjpm.toml").exists());
        if !sibling_module {
            break;
        }
        cur = parent.to_path_buf();
    }
    cur
}
