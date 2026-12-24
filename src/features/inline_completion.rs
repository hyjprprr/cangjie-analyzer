//! `textDocument/inlineCompletion`: ghost-text completion of declaration names
//! (primarily function names) as the user types a prefix. Tab accepts, Escape
//! dismisses. Syntactic/name-based only — no type-aware member completion.

use serde::Serialize;
use tower_lsp::lsp_types::{Position, Range};

use crate::document::Document;
use crate::features::definitions::{self, DefinitionIndex};
use crate::features::workspace_symbols::symbol_kind;

/// LSP 3.18 `InlineCompletionItem` (only the fields OpenIDEA consumes).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GhostItem {
    pub insert_text: String,
    pub range: Range,
}

/// Candidates for inline ghost text at `pos`. Returns at most `limit` items,
/// best first; `insert_text` replaces `[prefix_start, pos)` so the IDE shows
/// only the suffix as grey text.
pub fn suggest(
    doc: &Document,
    pos: Position,
    index: Option<&DefinitionIndex>,
    limit: usize,
) -> Option<Vec<GhostItem>> {
    let starts = crate::util::line_starts(&doc.text);
    let byte = crate::util::position_to_byte(&doc.text, pos, &starts);
    if byte > doc.text.len() {
        return None;
    }
    // Do not suggest in the middle of a word.
    if doc.text[byte..].chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    // Skip comments and string literals.
    let point = tree_sitter::Point::new(pos.line as usize, pos.character as usize);
    if let Some(node) = doc.tree.root_node().named_descendant_for_point_range(point, point) {
        let kind = node.kind();
        if kind.contains("comment") || kind.contains("string") {
            return None;
        }
    }

    let before = &doc.text[..byte];
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
        .map(|(i, _)| i)
        .last()
        .unwrap_or(byte);
    let prefix = &doc.text[start..byte];
    if prefix.is_empty() {
        return None;
    }
    let lower = prefix.to_lowercase();
    let range = Range::new(
        crate::util::byte_to_position(&doc.text, start, &starts),
        crate::util::byte_to_position(&doc.text, byte, &starts),
    );

    let mut candidates: Vec<(u8, usize, String)> = Vec::new();
    let mut push_candidate = |name: &str, kind: &str, priority: u8| {
        if !matches!(
            symbol_kind(kind),
            tower_lsp::lsp_types::SymbolKind::FUNCTION | tower_lsp::lsp_types::SymbolKind::METHOD
        ) {
            return;
        }
        let name_lower = name.to_lowercase();
        if name_lower.starts_with(&lower) && name_lower.len() > lower.len() {
            candidates.push((priority, name.len(), name.to_string()));
        }
    };
    // Unsaved declarations in the current file come first.
    for (name, kind) in definitions::declarations_in(doc) {
        push_candidate(&name, &kind, 0);
    }
    if let Some(index) = index {
        for (name, def) in index.all() {
            let priority = if def.uri == doc.uri { 1 } else { 2 };
            push_candidate(name, &def.kind, priority);
        }
    }
    candidates.sort();
    candidates.dedup_by(|a, b| a.2 == b.2);
    if candidates.is_empty() {
        return None;
    }
    Some(
        candidates
            .into_iter()
            .take(limit)
            .map(|(_, _, name)| GhostItem { insert_text: name, range })
            .collect(),
    )
}
