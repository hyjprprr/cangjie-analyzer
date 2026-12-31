//! Document-scoped, syntax-level rename.
//!
//! Renames every exact identifier match in the current file only. Cross-file
//! semantic rename would require scope/type resolution; changing declarations in
//! other files while leaving their callers behind would corrupt the project.

use std::collections::HashMap;

use tower_lsp::lsp_types::{Position, Range, TextEdit, WorkspaceEdit};
use tree_sitter::Node;

use crate::document::Document;
use crate::features::completion::KEYWORDS;

fn identifier_node_at<'a>(doc: &'a Document, pos: Position) -> Option<Node<'a>> {
    let point = tree_sitter::Point::new(pos.line as usize, pos.character as usize);
    let mut node = doc.tree.root_node().named_descendant_for_point_range(point, point)?;
    if node.kind() != "identifier" {
        node = doc.tree.root_node().descendant_for_point_range(point, point)?;
    }
    (node.kind() == "identifier").then_some(node)
}

pub struct PreparedRename {
    pub range: Range,
    pub placeholder: String,
}

pub fn prepare(doc: &Document, pos: Position) -> Option<PreparedRename> {
    let node = identifier_node_at(doc, pos)?;
    Some(PreparedRename {
        range: doc.node_range(node),
        placeholder: doc.text[node.byte_range()].to_string(),
    })
}

pub fn is_valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else { return false };
    if !(first.is_alphabetic() || first == '_') || KEYWORDS.contains(&name) {
        return false;
    }
    chars.all(|c| c.is_alphanumeric() || c == '_')
}

pub fn rename(doc: &Document, pos: Position, new_name: &str) -> Option<WorkspaceEdit> {
    if !is_valid_identifier(new_name) {
        return None;
    }
    let name = doc.text[identifier_node_at(doc, pos)?.byte_range()].to_string();
    let mut edits = Vec::new();
    fn collect<'a>(node: Node<'a>, doc: &Document, name: &str, new_name: &str, edits: &mut Vec<TextEdit>) {
        if node.kind() == "identifier" && &doc.text[node.byte_range()] == name {
            edits.push(TextEdit {
                range: doc.node_range(node),
                new_text: new_name.to_string(),
            });
        }
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            collect(child, doc, name, new_name, edits);
        }
    }
    collect(doc.tree.root_node(), doc, &name, new_name, &mut edits);
    if edits.is_empty() {
        return None;
    }
    edits.sort_by_key(|e| (e.range.start.line, e.range.start.character));
    Some(WorkspaceEdit {
        changes: Some(HashMap::from([(doc.uri.clone(), edits)])),
        ..Default::default()
    })
}
