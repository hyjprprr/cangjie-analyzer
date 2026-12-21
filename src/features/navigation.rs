//! Name-based navigation features built on the tree-sitter declaration index:
//! document highlight, references, hover and selection ranges.
//!
//! These are syntactic (no type information): same-named identifiers in different
//! scopes can be conflated. Documented as a known limitation.

use tower_lsp::lsp_types::{
    DocumentHighlight, DocumentHighlightKind, Hover, HoverContents, Location, MarkedString, Position,
    SelectionRange,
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
/// (live document first, then workspace index) as a syntax-only hint.
pub fn hover(doc: &Document, pos: Position, index: Option<&DefinitionIndex>) -> Option<Hover> {
    let name = definitions::identifier_at(doc, pos)?;
    let decls = definitions::locations_in(doc, &name);
    let target = decls
        .first()
        .cloned()
        .or_else(|| index.and_then(|i| i.locations(&name, None).into_iter().next()))?;

    // Find the declaration text: if it is in this document, read the line; otherwise
    // read it from disk (declaration sites come from the index).
    let line = target.range.start.line as usize;
    let text = if target.uri == doc.uri {
        doc.text.lines().nth(line).unwrap_or("").to_string()
    } else {
        target
            .uri
            .to_file_path()
            .ok()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| s.lines().nth(line).map(|l| l.to_string()))
            .unwrap_or_default()
    };
    if text.trim().is_empty() {
        return None;
    }
    let contents = HoverContents::Scalar(MarkedString::LanguageString(
        tower_lsp::lsp_types::LanguageString {
            language: "cangjie".into(),
            value: text.trim().to_string(),
        },
    ));
    Some(Hover {
        contents,
        range: named_at(doc, pos).map(|n| doc.node_range(n)),
    })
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
