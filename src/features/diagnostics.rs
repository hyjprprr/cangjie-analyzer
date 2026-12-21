//! Syntax diagnostics from tree-sitter ERROR / MISSING nodes.

use tower_lsp::lsp_types::{Diagnostic, DiagnosticSeverity};
use tree_sitter::Node;

use crate::document::Document;

pub fn compute(doc: &Document) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    walk(doc.tree.root_node(), doc, false, &mut out);
    out
}

fn walk(node: Node, doc: &Document, parent_is_error: bool, out: &mut Vec<Diagnostic>) {
    let is_error = node.kind() == "ERROR" || node.is_missing();
    // Only report the outermost error node to avoid cascading diagnostics.
    if is_error && !parent_is_error {
        let message = if node.is_missing() {
            format!("缺少 {}", node.kind())
        } else {
            "语法错误：此处无法解析".to_string()
        };
        out.push(Diagnostic {
            range: doc.node_range(node),
            severity: Some(DiagnosticSeverity::ERROR),
            source: Some("cangjie-analyzer".into()),
            message,
            ..Default::default()
        });
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk(child, doc, is_error, out);
    }
}
