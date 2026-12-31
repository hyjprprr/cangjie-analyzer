//! Syntax-based inlay hints: inferred types for unannotated `let`/`var`
//! declarations and parameter names at call sites.
//!
//! No type checker is involved: types come from literals and declared function
//! return types, parameter names from function signatures in the declaration
//! index. Hints are omitted whenever inference is ambiguous.

use tower_lsp::lsp_types::{InlayHint, InlayHintKind, InlayHintLabel, InlayHintTooltip, Position, Range};

fn hint(position: Position, label: String, kind: InlayHintKind, tooltip: &str) -> InlayHint {
    InlayHint {
        position,
        label: InlayHintLabel::String(label),
        kind: Some(kind),
        tooltip: Some(InlayHintTooltip::String(tooltip.into())),
        padding_left: None,
        padding_right: None,
        text_edits: None,
        data: None,
    }
}
use tree_sitter::Node;

use crate::document::Document;
use crate::features::definitions::DefinitionIndex;
use crate::features::semantic_tokens::call_callee;
use crate::util::point_to_position;

pub fn compute(doc: &Document, range: Option<Range>, index: Option<&DefinitionIndex>) -> Vec<InlayHint> {
    let mut out = Vec::new();
    walk(doc.tree.root_node(), doc, index, &mut out);
    if let Some(range) = range {
        out.retain(|h| h.position >= range.start && h.position <= range.end);
    }
    out.sort_by_key(|h| (h.position.line, h.position.character));
    out.dedup_by(|a, b| a.position == b.position && a.kind == b.kind);
    out
}

fn walk(node: Node, doc: &Document, index: Option<&DefinitionIndex>, out: &mut Vec<InlayHint>) {
    match node.kind() {
        "variable_declaration" => {
            if node.child_by_field_name("type").is_none() {
                if let (Some(name), Some(value)) = (
                    node.child_by_field_name("name"),
                    node.child_by_field_name("value"),
                ) {
                    if let Some(ident) = first_identifier(name) {
                        if let Some(ty) = infer_type(value, doc, index) {
                            out.push(hint(
                                point_to_position(&doc.text, ident.end_position(), &doc.starts),
                                format!(": {ty}"),
                                InlayHintKind::TYPE,
                                "语法推断的类型",
                            ));
                        }
                    }
                }
            }
        }
        "call_suffix" => {
            if let Some(index) = index {
                if let Some(callee) = call_callee(node) {
                    let name = &doc.text[callee.byte_range()];
                    let signatures = index.parameter_names(name);
                    if !signatures.is_empty() && signatures.iter().all(|p| *p == signatures[0]) {
                        let params = signatures[0];
                        let args: Vec<Node> = node
                            .children(&mut node.walk())
                            .filter(|c| c.kind() == "value_argument")
                            .collect();
                        if !args.is_empty() && args.len() <= params.len() {
                            for (i, arg) in args.iter().enumerate() {
                                // Skip `name:` arguments and `inout` transfers.
                                let named = arg.child(0).is_some_and(|c| c.kind() == "identifier")
                                    && arg.child(1).is_some_and(|c| c.kind() == ":");
                                if named || arg.child(0).is_some_and(|c| c.kind() == "inout") {
                                    continue;
                                }
                                let param = &params[i];
                                if param == "_" {
                                    continue;
                                }
                                out.push(hint(
                                    point_to_position(&doc.text, arg.start_position(), &doc.starts),
                                    format!("{param}: "),
                                    InlayHintKind::PARAMETER,
                                    "形参名（语法推断）",
                                ));
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk(child, doc, index, out);
    }
}

fn first_identifier(node: Node) -> Option<Node> {
    if node.kind() == "identifier" {
        return Some(node);
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if let Some(ident) = first_identifier(child) {
            return Some(ident);
        }
    }
    None
}

fn infer_type(expr: Node, doc: &Document, index: Option<&DefinitionIndex>) -> Option<String> {
    let text = &doc.text[expr.byte_range()];
    match expr.kind() {
        "integer_literal" => {
            let suffix = text.rsplit(|c: char| !(c.is_ascii_alphabetic() || c == '_')).next().unwrap_or("");
            Some(
                match suffix {
                    "i8" => "Int8",
                    "i16" => "Int16",
                    "i32" => "Int32",
                    "i64" => "Int64",
                    "u8" => "Uint8",
                    "u16" => "Uint16",
                    "u32" => "Uint32",
                    "u64" => "Uint64",
                    _ => "Int64",
                }
                .to_string(),
            )
        }
        "float_literal" => Some(
            match text
                .rsplit(|c: char| !(c.is_ascii_alphabetic() || c == '_'))
                .next()
                .unwrap_or("")
            {
                "f16" => "Float16",
                "f32" => "Float32",
                "f64" => "Float64",
                _ => "Float64",
            }
            .to_string(),
        ),
        "string_literal" => Some("String".into()),
        "boolean_literal" => Some("Bool".into()),
        "rune_literal" => Some("Rune".into()),
        "byte_literal" => Some("Uint8".into()),
        "unit_literal" => Some("Unit".into()),
        "collection_literal" => expr.named_child(0).and_then(|inner| infer_type(inner, doc, index)),
        "array_literal" => {
            fn first_element(node: Node) -> Option<Node> {
                if node.kind() == "expression_element" {
                    return node.named_child(0);
                }
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if let Some(found) = first_element(child) {
                        return Some(found);
                    }
                }
                None
            }
            let first = first_element(expr);
            match first.and_then(|e| infer_type(e, doc, index)) {
                Some(t) => Some(format!("Array<{t}>")),
                None => Some("Array".into()),
            }
        }
        "postfix_expression" => {
            let callee = expr.children(&mut expr.walk()).find(|c| c.kind() == "call_suffix")?;
            let name = call_callee(callee)?;
            index?.return_type(&doc.text[name.byte_range()]).map(str::to_string)
        }
        _ => None,
    }
}
