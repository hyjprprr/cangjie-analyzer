//! Document symbols from the grammar's `outline.scm`, assembled into a hierarchy.

use std::collections::HashSet;

use streaming_iterator::StreamingIterator;
use tower_lsp::lsp_types::{DocumentSymbol, SymbolKind};
use tree_sitter::{Query, QueryCursor};

use crate::document::Document;

fn symbol_kind(capture: &str) -> SymbolKind {
    match capture {
        "outline" => SymbolKind::PACKAGE,
        "outline.function" | "outline.asyncFunction" | "outline.functionExpression" | "outline.arrowFunction" => {
            SymbolKind::FUNCTION
        }
        "outline.class" => SymbolKind::CLASS,
        "outline.struct" => SymbolKind::STRUCT,
        "outline.interface" => SymbolKind::INTERFACE,
        "outline.macro" => SymbolKind::FUNCTION,
        "outline.enum" => SymbolKind::ENUM,
        "outline.enumMember" => SymbolKind::ENUM_MEMBER,
        "outline.typeAlias" => SymbolKind::STRUCT,
        "outline.property" => SymbolKind::PROPERTY,
        "outline.constant" => SymbolKind::CONSTANT,
        "outline.field" | "outline.privateField" | "outline.staticField" => SymbolKind::FIELD,
        _ => SymbolKind::VARIABLE,
    }
}

pub fn compute(doc: &Document, query: &Query) -> Vec<DocumentSymbol> {
    let bytes = doc.text.as_bytes();
    let mut flat: Vec<(DocumentSymbol, usize, usize)> = Vec::new();
    let mut seen: HashSet<(usize, String)> = HashSet::new();

    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, doc.tree.root_node(), bytes);
    while let Some(m) = matches.next() {
        let mut name_node = None;
        let mut outer_node = None;
        let mut outline_capture = None;
        for capture in m.captures {
            let name = query.capture_names()[capture.index as usize];
            if name == "name" {
                name_node = Some(capture.node);
            } else if name.starts_with("outline") {
                outer_node = Some(capture.node);
                outline_capture = Some(name);
            }
        }
        let (Some(name_node), Some(outer_node), Some(outline_capture)) = (name_node, outer_node, outline_capture) else {
            continue;
        };
        let name_range = name_node.byte_range();
        if !seen.insert((name_range.start, outline_capture.to_string())) {
            continue;
        }
        let symbol = DocumentSymbol {
            name: doc.text[name_range.clone()].to_string(),
            detail: None,
            kind: symbol_kind(outline_capture),
            tags: None,
            #[allow(deprecated)]
            deprecated: None,
            range: doc.node_range(outer_node),
            selection_range: doc.node_range(name_node),
            children: None,
        };
        flat.push((symbol, outer_node.start_byte(), outer_node.end_byte()));
    }

    flat.sort_by_key(|(_, start, end)| (*start, std::cmp::Reverse(*end)));

    // A symbol is a child of the innermost earlier symbol that contains it.
    let mut parents: Vec<Option<usize>> = vec![None; flat.len()];
    let mut stack: Vec<usize> = Vec::new();
    for i in 0..flat.len() {
        let end = flat[i].2;
        while let Some(&top) = stack.last() {
            if flat[top].2 < end {
                stack.pop();
            } else {
                break;
            }
        }
        if let Some(&top) = stack.last() {
            parents[i] = Some(top);
        }
        stack.push(i);
    }

    let mut slots: Vec<Option<DocumentSymbol>> = flat.into_iter().map(|(s, _, _)| Some(s)).collect();
    let mut roots = Vec::new();
    for i in (0..slots.len()).rev() {
        let symbol = slots[i].take().unwrap();
        if let Some(parent) = parents[i] {
            slots[parent].as_mut().unwrap().children.get_or_insert_with(Vec::new).push(symbol);
        } else {
            roots.push(symbol);
        }
    }
    sort_recursive(&mut roots);
    roots
}

fn sort_recursive(symbols: &mut [DocumentSymbol]) {
    symbols.sort_by(|a, b| {
        a.range.start.line.cmp(&b.range.start.line).then(a.range.start.character.cmp(&b.range.start.character))
    });
    for symbol in symbols {
        if let Some(children) = symbol.children.as_mut() {
            sort_recursive(children);
        }
    }
}
