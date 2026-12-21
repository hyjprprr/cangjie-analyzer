//! `workspace/symbol` from the tree-sitter declaration index.

use tower_lsp::lsp_types::{SymbolInformation, SymbolKind};

use crate::features::definitions::{Definition, DefinitionIndex};

/// Map a `definitions.scm` capture kind to an LSP `SymbolKind`.
pub fn symbol_kind(kind: &str) -> SymbolKind {
    match kind {
        "class_definition" => SymbolKind::CLASS,
        "struct_definition" => SymbolKind::STRUCT,
        "interface_definition" => SymbolKind::INTERFACE,
        "enum_definition" => SymbolKind::ENUM,
        "case_body" => SymbolKind::ENUM_MEMBER,
        "type_alias" => SymbolKind::STRUCT,
        "function_definition" | "operator_function_definition" | "macro_definition" => SymbolKind::FUNCTION,
        "property_definition" => SymbolKind::PROPERTY,
        _ => SymbolKind::VARIABLE,
    }
}

fn to_symbol(name: &str, def: &Definition) -> SymbolInformation {
    #[allow(deprecated)]
    SymbolInformation {
        name: name.to_string(),
        kind: symbol_kind(&def.kind),
        tags: None,
        deprecated: None,
        location: tower_lsp::lsp_types::Location::new(def.uri.clone(), def.range),
        container_name: None,
    }
}

/// All indexed declarations whose name contains `query` (case-insensitive).
pub fn search(index: &DefinitionIndex, query: &str) -> Vec<SymbolInformation> {
    let q = query.to_lowercase();
    let mut out: Vec<SymbolInformation> = index
        .all()
        .filter(|(name, _)| name.to_lowercase().contains(&q))
        .map(|(name, def)| to_symbol(name, def))
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then(a.location.uri.as_str().cmp(b.location.uri.as_str())));
    out
}
