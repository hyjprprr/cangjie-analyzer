//! Folding ranges derived from block-like syntax nodes.

use tower_lsp::lsp_types::FoldingRange;
use tree_sitter::Node;

use crate::document::Document;

/// Node kinds that form a collapsible region in Cangjie source.
const FOLDABLE: &[&str] = &[
    "block",
    "class_body",
    "struct_body",
    "interface_body",
    "enum_body",
    "class_definition",
    "struct_definition",
    "interface_definition",
    "enum_definition",
    "main_definition",
    "function_definition",
    "operator_function_definition",
    "macro_definition",
    "if_expression",
    "for_in_expression",
    "while_expression",
    "do_while_expression",
    "try_expression",
    "match_case",
    "lambda_expression",
    "array_literal",
    "collection_literal",
    "tuple_literal",
    "parenthesized_expression",
    "value_argument",
    "type_arguments",
];

pub fn compute(doc: &Document) -> Vec<FoldingRange> {
    let mut out = Vec::new();
    walk(doc.tree.root_node(), &mut out);
    out.sort_by_key(|r| r.start_line);
    out.dedup();
    out
}

fn walk(node: Node, out: &mut Vec<FoldingRange>) {
    let sp = node.start_position();
    let ep = node.end_position();
    if FOLDABLE.contains(&node.kind()) && sp.row < ep.row {
        out.push(FoldingRange {
            start_line: sp.row as u32,
            start_character: Some(sp.column as u32),
            end_line: ep.row as u32,
            end_character: Some(ep.column as u32),
            kind: None,
            collapsed_text: None,
        });
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk(child, out);
    }
}
