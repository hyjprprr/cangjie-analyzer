//! `textDocument/completion`: Cangjie keywords + names from the workspace declaration
//! index. Syntactic/approximate — no type-aware member completion (no type system).

use tower_lsp::lsp_types::{CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit};
use tower_lsp::lsp_types::{Position, Range, TextEdit};

use crate::document::Document;
use crate::features::definitions::DefinitionIndex;
use crate::features::workspace_symbols::symbol_kind;

pub const KEYWORDS: &[&str] = &[
    "abstract", "as", "break", "case", "catch", "class", "const", "continue", "do", "else",
    "enum", "extend", "false", "finally", "for", "foreign", "func", "get", "if", "import",
    "in", "init", "inout", "interface", "internal", "is", "let", "macro", "main", "match",
    "mut", "not", "open", "operator", "override", "package", "private", "prop", "protected",
    "public", "quote", "redef", "return", "sealed", "set", "spawn", "static", "struct",
    "super", "synchronized", "this", "throw", "true", "try", "type", "unsafe", "var",
    "where", "while",
];

fn completion_kind(kind: tower_lsp::lsp_types::SymbolKind) -> CompletionItemKind {
    use tower_lsp::lsp_types::SymbolKind as S;
    match kind {
        S::CLASS => CompletionItemKind::CLASS,
        S::STRUCT => CompletionItemKind::STRUCT,
        S::INTERFACE => CompletionItemKind::INTERFACE,
        S::ENUM => CompletionItemKind::ENUM,
        S::ENUM_MEMBER => CompletionItemKind::ENUM_MEMBER,
        S::FUNCTION => CompletionItemKind::FUNCTION,
        S::PROPERTY => CompletionItemKind::PROPERTY,
        S::CONSTANT => CompletionItemKind::CONSTANT,
        S::VARIABLE => CompletionItemKind::VARIABLE,
        _ => CompletionItemKind::VARIABLE,
    }
}

/// Build a completion list at `pos`. `prefix_range` is the word being typed, replaced
/// by the completion so typing doesn't duplicate characters.
pub fn complete(doc: &Document, pos: Position, index: Option<&DefinitionIndex>) -> Option<CompletionResponse> {
    let starts = crate::util::line_starts(&doc.text);
    let byte = crate::util::position_to_byte(&doc.text, pos, &starts);
    // Word prefix immediately before the caret.
    let before = &doc.text[..byte];
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
        .map(|(i, _)| i)
        .last()
        .unwrap_or(byte);
    let prefix = &doc.text[start..byte];
    let range = Range::new(
        crate::util::byte_to_position(&doc.text, start, &starts),
        crate::util::byte_to_position(&doc.text, byte, &starts),
    );
    let p = prefix.to_lowercase();

    let mut items: Vec<CompletionItem> = Vec::new();
    for kw in KEYWORDS {
        if kw.starts_with(&p) {
            items.push(CompletionItem {
                label: (*kw).to_string(),
                kind: Some(CompletionItemKind::KEYWORD),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                    range,
                    new_text: (*kw).to_string(),
                })),
                ..Default::default()
            });
        }
    }
    if let Some(index) = index {
        let mut seen = std::collections::HashSet::new();
        for (name, def) in index.all() {
            if !name.to_lowercase().starts_with(&p) || !seen.insert(name.to_string()) {
                continue;
            }
            items.push(CompletionItem {
                label: name.to_string(),
                kind: Some(completion_kind(symbol_kind(&def.kind))),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                    range,
                    new_text: name.to_string(),
                })),
                ..Default::default()
            });
        }
    }
    items.sort_by(|a, b| a.label.cmp(&b.label));
    items.dedup_by(|a, b| a.label == b.label);
    Some(CompletionResponse::Array(items))
}
