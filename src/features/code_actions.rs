//! Quickfix code actions for diagnostics published by the analyzer.

use std::collections::HashMap;

use tower_lsp::lsp_types::{
    CodeAction, CodeActionKind, CodeActionParams, Diagnostic, NumberOrString, Range, TextEdit, WorkspaceEdit,
};

use crate::document::Document;
use crate::features::unused_imports;
use crate::util::{byte_to_position, position_to_byte};

pub fn compute(doc: &Document, params: &CodeActionParams) -> Vec<CodeAction> {
    let mut diags: Vec<Diagnostic> = params
        .context
        .diagnostics
        .iter()
        .filter(|d| d.code == Some(NumberOrString::String("unused-import".into())))
        .cloned()
        .collect();
    if diags.is_empty() {
        // Some clients do not echo context diagnostics for every request.
        diags = unused_imports::compute(doc);
    }
    diags
        .into_iter()
        .filter_map(|diag| remove_unused_import(doc, &diag))
        .collect()
}

fn remove_unused_import(doc: &Document, diag: &Diagnostic) -> Option<CodeAction> {
    let start = position_to_byte(&doc.text, diag.range.start, &doc.starts);
    let end = position_to_byte(&doc.text, diag.range.end, &doc.starts);
    let line_start = doc.starts[diag.range.start.line as usize];
    let line_end = doc
        .starts
        .get(diag.range.start.line as usize + 1)
        .map(|n| n.saturating_sub(1))
        .unwrap_or(doc.text.len());
    let line_end = {
        let raw = &doc.text[line_start..line_end];
        line_start + raw.trim_end_matches(['\r', '\n']).len()
    };

    let prefix = &doc.text[line_start..start];
    let suffix = &doc.text[end..line_end];
    let after_line = doc.starts.get(diag.range.start.line as usize + 1).copied().unwrap_or(doc.text.len());
    let (from, to) = if prefix.trim().is_empty() && suffix.trim().is_empty() {
        // Whole import statement on its own line: remove the line and its newline.
        (line_start, after_line)
    } else if prefix.trim().is_empty() {
        // Import starts the line with trailing code: cut only the import statement.
        (line_start, end)
    } else {
        // Identifier inside a grouped import `pkg.{A, B}`; drop it with one adjacent comma.
        let mut from = start;
        let mut to = end;
        let after = &doc.text[to..];
        let trimmed = after.trim_start();
        if trimmed.starts_with(',') {
            to += after.len() - trimmed.len() + 1;
            to += doc.text[to..].len() - doc.text[to..].trim_start().len();
        } else {
            let before = &doc.text[line_start..from];
            let trimmed_before = before.trim_end();
            if trimmed_before.ends_with(',') {
                from = line_start + trimmed_before.len() - 1;
                from -= doc.text[..from].len() - doc.text[..from].trim_end().len();
            }
        }
        // The only name in `pkg.{A}` was removed: drop the whole import line.
        if doc.text[line_start..from].contains('{') && doc.text[to..line_end].trim_start().starts_with('}') {
            (line_start, after_line)
        } else {
            (from, to)
        }
    };
    if from >= to {
        return None;
    }
    let range = Range::new(
        byte_to_position(&doc.text, from, &doc.starts),
        byte_to_position(&doc.text, to, &doc.starts),
    );
    let edit = TextEdit { range, new_text: String::new() };
    Some(CodeAction {
        title: "Remove unused import".into(),
        kind: Some(CodeActionKind::QUICKFIX),
        diagnostics: Some(vec![diag.clone()]),
        edit: Some(WorkspaceEdit {
            changes: Some(HashMap::from([(doc.uri.clone(), vec![edit])])),
            ..Default::default()
        }),
        is_preferred: Some(true),
        ..Default::default()
    })
}
