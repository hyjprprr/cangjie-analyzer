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
    /// Declarations owned by each file, so edits/deletes can replace them incrementally.
    by_uri: HashMap<Url, Vec<(String, Range)>>,
    /// Function name -> (file -> positional/named parameter names), for inlay parameter hints.
    signatures: HashMap<String, HashMap<Url, Vec<String>>>,
    /// Function name -> (file -> declared return type), for inlay type hints.
    return_types: HashMap<String, HashMap<Url, String>>,
}

impl DefinitionIndex {
    /// Build the index by parsing every `.cj` file under each root.
    pub fn build(root: &Path, parser: &mut Parser) -> Self {
        Self::build_roots(&[root.to_path_buf()], parser)
    }

    /// Build the index across multiple source roots (project + dependency caches).
    pub fn build_roots(roots: &[PathBuf], parser: &mut Parser) -> Self {
        let mut index = DefinitionIndex::default();
        // Dedup files across overlapping roots.
        let mut seen: std::collections::HashSet<Url> = std::collections::HashSet::new();
        for root in roots {
            for path in cangjie_files(root) {
                let Ok(text) = fs::read_to_string(&path) else { continue };
                let Ok(uri) = Url::from_file_path(&path) else { continue };
                if !seen.insert(uri.clone()) {
                    continue;
                }
                index.insert_file(uri, &text, parser);
            }
        }
        index
    }

    /// Replace all declarations contributed by `uri` with those parsed from `text`.
    pub fn insert_file(&mut self, uri: Url, text: &str, parser: &mut Parser) {
        self.remove_file(&uri);
        let Some(tree) = parser.parse(text, None) else { return };
        let mut entries = Vec::new();
        for (name, range, kind) in declaration_matches(text, &tree) {
            self.by_name.entry(name.clone()).or_default().push(Definition {
                uri: uri.clone(),
                range,
                kind,
            });
            entries.push((name, range));
        }
        self.by_uri.insert(uri.clone(), entries);
        for (name, params, ret) in function_info(text, &tree) {
            self.signatures.entry(name.clone()).or_default().insert(uri.clone(), params);
            if let Some(ret) = ret {
                self.return_types.entry(name).or_default().insert(uri.clone(), ret);
            }
        }
    }

    /// Drop all declarations contributed by `uri` (file deleted or closed).
    pub fn remove_file(&mut self, uri: &Url) {
        if let Some(entries) = self.by_uri.remove(uri) {
            for (name, range) in entries {
                if let Some(defs) = self.by_name.get_mut(&name) {
                    defs.retain(|d| d.uri != *uri || d.range != range);
                    if defs.is_empty() {
                        self.by_name.remove(&name);
                    }
                }
            }
        }
        for map in self.signatures.values_mut() {
            map.remove(uri);
        }
        self.signatures.retain(|_, map| !map.is_empty());
        for map in self.return_types.values_mut() {
            map.remove(uri);
        }
        self.return_types.retain(|_, map| !map.is_empty());
    }

    /// Parameter-name lists for declarations of `name`, one per file.
    pub fn parameter_names(&self, name: &str) -> Vec<&[String]> {
        self.signatures
            .get(name)
            .map(|m| m.values().map(Vec::as_slice).collect())
            .unwrap_or_default()
    }

    /// Declared return type of `name`, only when all declarations agree.
    pub fn return_type(&self, name: &str) -> Option<&str> {
        let map = self.return_types.get(name)?;
        let mut types = map.values().map(String::as_str);
        let first = types.next()?;
        types.all(|t| t == first).then_some(first)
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

/// `(name, range, declaration_kind)` for every declaration in a parsed document.
fn declaration_matches(text: &str, tree: &tree_sitter::Tree) -> Vec<(String, Range, String)> {
    let language = crate::cangjie_language();
    let Ok(query) = Query::new(&language, DEFINITIONS) else { return Vec::new() };
    let names = query.capture_names();
    let (Some(name_idx), Some(def_idx)) = (
        names.iter().position(|n| *n == "name"),
        names.iter().position(|n| *n == "def"),
    ) else { return Vec::new() };
    let starts = crate::util::line_starts(text);
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&query, tree.root_node(), text.as_bytes());
    let mut out = Vec::new();
    while let Some(m) = matches.next() {
        let Some(name_node) = m.captures.iter().find(|c| c.index as usize == name_idx).map(|c| c.node) else {
            continue;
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
        out.push((name.to_string(), range, kind));
    }
    out
}

/// `(function_name, parameter_names, return_type)` for every `function_definition` in a tree.
fn function_info(text: &str, tree: &tree_sitter::Tree) -> Vec<(String, Vec<String>, Option<String>)> {
    fn param_names(node: tree_sitter::Node, text: &str, out: &mut Vec<String>) {
        if matches!(node.kind(), "unnamed_parameter" | "named_parameter" | "default_parameter") {
            if let Some(ident) = node
                .children(&mut node.walk())
                .find(|c| c.kind() == "identifier")
            {
                out.push(text[ident.byte_range()].to_string());
            }
            return;
        }
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            param_names(child, text, out);
        }
    }
    fn collect(node: tree_sitter::Node, text: &str, out: &mut Vec<(String, Vec<String>, Option<String>)>) {
        if node.kind() == "function_definition" {
            if let (Some(name), Some(params)) = (
                node.child_by_field_name("name"),
                node.child_by_field_name("parameters"),
            ) {
                let mut names = Vec::new();
                param_names(params, text, &mut names);
                let ret = node
                    .child_by_field_name("return_type")
                    .map(|n| text[n.byte_range()].trim().to_string());
                out.push((text[name.byte_range()].to_string(), names, ret));
            }
        }
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            collect(child, text, out);
        }
    }
    let mut out = Vec::new();
    collect(tree.root_node(), text, &mut out);
    out
}

/// All `(name, declaration_kind)` pairs in a single (possibly unsaved) document.
pub fn declarations_in(doc: &Document) -> Vec<(String, String)> {
    declaration_matches(&doc.text, &doc.tree)
        .into_iter()
        .map(|(name, _, kind)| (name, kind))
        .collect()
}

/// Declaration locations for `name` in a single (possibly unsaved) document.
pub fn locations_in(doc: &Document, name: &str) -> Vec<Location> {
    declaration_matches(&doc.text, &doc.tree)
        .into_iter()
        .filter(|(n, _, _)| n == name)
        .map(|(_, range, _)| Location::new(doc.uri.clone(), range))
        .collect()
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
