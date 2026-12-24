//! Name-based navigation features built on the tree-sitter declaration index:
//! document highlight, references, hover and selection ranges.
//!
//! These are syntactic (no type information): same-named identifiers in different
//! scopes can be conflated. Documented as a known limitation.

use tower_lsp::lsp_types::{
    DocumentHighlight, DocumentHighlightKind, Hover, HoverContents, Location, MarkupContent, MarkupKind,
    Position, SelectionRange,
};
use tree_sitter::Node;

use crate::document::Document;
use crate::features::definitions::{self, DefinitionIndex};

/// All occurrences of `name` in a single document (identifier nodes matching the text).
/// This includes the declaration itself.
fn occurrences_in<'a>(doc: &'a Document, name: &str) -> Vec<tree_sitter::Node<'a>> {
    fn collect<'a>(node: Node<'a>, doc: &Document, name: &str, out: &mut Vec<Node<'a>>) {
        if node.kind() == "identifier" && &doc.text[node.byte_range()] == name {
            out.push(node);
        }
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            collect(child, doc, name, out);
        }
    }
    let mut out = Vec::new();
    collect(doc.tree.root_node(), doc, name, &mut out);
    out
}

/// `textDocument/documentHighlight`: every same-name identifier in the current file.
pub fn document_highlight(doc: &Document, pos: Position) -> Option<Vec<DocumentHighlight>> {
    let name = definitions::identifier_at(doc, pos)?;
    let out = occurrences_in(doc, &name)
        .into_iter()
        .map(|n| DocumentHighlight {
            range: doc.node_range(n),
            kind: Some(DocumentHighlightKind::TEXT),
        })
        .collect();
    Some(out)
}

/// `textDocument/references`: same-name identifiers in the open doc plus declaration
/// sites from the workspace index, deduplicated by (uri, range).
pub fn references(doc: &Document, pos: Position, index: Option<&DefinitionIndex>) -> Option<Vec<Location>> {
    let name = definitions::identifier_at(doc, pos)?;
    let mut out: Vec<Location> = occurrences_in(doc, &name)
        .into_iter()
        .map(|n| Location::new(doc.uri.clone(), doc.node_range(n)))
        .collect();
    if let Some(index) = index {
        for loc in index.locations(&name, None) {
            if !out.iter().any(|l| l.uri == loc.uri && l.range == loc.range) {
                out.push(loc);
            }
        }
    }
    Some(out)
}

/// `textDocument/hover`: show the declaration line of the first matching declaration
/// (live document first, then workspace index) plus any doc comment directly above it.
pub fn hover(doc: &Document, pos: Position, index: Option<&DefinitionIndex>) -> Option<Hover> {
    let name = definitions::identifier_at(doc, pos)?;
    let decls = definitions::locations_in(doc, &name);
    let target = decls
        .first()
        .cloned()
        .or_else(|| index.and_then(|i| i.locations(&name, None).into_iter().next()))?;

    // Live document first; declaration sites from the workspace index come from disk.
    let (text, comments) = if target.uri == doc.uri {
        let line = target.range.start.line as usize;
        let signature = doc.text.lines().nth(line).unwrap_or("").to_string();
        let comments = leading_comments(&doc.text, doc.tree.root_node(), target.range.start);
        (signature, comments)
    } else {
        let source = target
            .uri
            .to_file_path()
            .ok()
            .and_then(|p| std::fs::read_to_string(p).ok())?;
        let line = target.range.start.line as usize;
        let signature = source.lines().nth(line).unwrap_or("").to_string();
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&crate::cangjie_language()).ok()?;
        let tree = parser.parse(&source, None)?;
        let comments = leading_comments(&source, tree.root_node(), target.range.start);
        (signature, comments)
    };
    if text.trim().is_empty() {
        return None;
    }
    let mut value = format!("```cangjie\n{}\n```", text.trim());
    if !comments.is_empty() {
        value.push_str("\n\n");
        value.push_str(&comments.join("\n"));
    }
    Some(Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value,
        }),
        range: named_at(doc, pos).map(|n| doc.node_range(n)),
    })
}

/// Extracts the contiguous comment block directly above the declaration at `at`.
fn leading_comments(text: &str, root: Node<'_>, at: Position) -> Vec<String> {
    let point = tree_sitter::Point::new(at.line as usize, at.character as usize);
    let Some(mut node) = root.named_descendant_for_point_range(point, point) else {
        return Vec::new();
    };
    // Walk up to the declaration statement (its parent is the enclosing file/body).
    while let Some(parent) = node.parent() {
        if matches!(parent.kind(), "source_file" | "block" | "class_body" | "struct_body" | "interface_body" | "enum_body") {
            break;
        }
        node = parent;
    }
    let mut blocks = Vec::new();
    let mut bottom = node.start_position().row;
    while let Some(prev) = node.prev_named_sibling() {
        if !matches!(prev.kind(), "line_comment" | "delimited_comment") {
            break;
        }
        // Require each comment to be directly adjacent to the next line; a blank
        // line or code in between ends the doc block.
        if prev.end_position().row + 1 < bottom {
            break;
        }
        let raw = &text[prev.byte_range()];
        let cleaned = clean_comment(raw, prev.kind());
        if !cleaned.is_empty() {
            blocks.push(cleaned);
        }
        bottom = prev.start_position().row;
        node = prev;
    }
    blocks.reverse();
    blocks
}

fn clean_comment(raw: &str, kind: &str) -> String {
    if kind == "line_comment" {
        let body = raw.trim_start().trim_start_matches('/');
        return body.strip_prefix(' ').unwrap_or(body).to_string();
    }
    let body = raw
        .strip_prefix("/*")
        .and_then(|s| s.strip_suffix("*/"))
        .unwrap_or(raw);
    body.lines()
        .map(|line| {
            let line = line.trim();
            let line = line.strip_prefix('*').unwrap_or(line);
            line.strip_prefix(' ').unwrap_or(line).trim_end()
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn named_at(doc: &Document, pos: Position) -> Option<Node<'_>> {
    let point = tree_sitter::Point::new(pos.line as usize, pos.character as usize);
    doc.tree.root_node().named_descendant_for_point_range(point, point)
}

/// `textDocument/selectionRange`: chain of enclosing named nodes from the caret outward.
pub fn selection_range(doc: &Document, pos: Position) -> Option<SelectionRange> {
    let point = tree_sitter::Point::new(pos.line as usize, pos.character as usize);
    let mut node = doc.tree.root_node().named_descendant_for_point_range(point, point)?;
    // A leaf identifier/token is the innermost selection; build upward.
    let mut out = SelectionRange {
        range: doc.node_range(node),
        parent: None,
    };
    while let Some(parent) = node.parent() {
        if parent == node {
            break;
        }
        out = SelectionRange {
            range: doc.node_range(parent),
            parent: Some(Box::new(out)),
        };
        node = parent;
    }
    Some(out)
}
