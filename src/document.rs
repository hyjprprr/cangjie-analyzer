//! Open documents, stored with their tree-sitter syntax trees.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use tower_lsp::lsp_types::{Range, TextDocumentContentChangeEvent, Url};
use tree_sitter::{Node, Parser, Tree};

use crate::util::{line_starts, point_to_position, position_to_byte};

pub struct Document {
    pub uri: Url,
    pub version: i32,
    pub text: String,
    pub tree: Tree,
    pub starts: Vec<usize>,
}

impl Document {
    pub fn new(uri: Url, version: i32, text: String, parser: &mut Parser) -> Self {
        let tree = parser.parse(&text, None).expect("tree-sitter parse must succeed");
        let starts = line_starts(&text);
        Self { uri, version, text, tree, starts }
    }

    /// Apply an LSP incremental change to both the text and the syntax tree.
    pub fn apply_change(&mut self, change: &TextDocumentContentChangeEvent, parser: &mut Parser) {
        let Some(range) = change.range else {
            // Full document sync.
            self.text = change.text.clone();
            self.starts = line_starts(&self.text);
            self.tree = parser.parse(&self.text, None).expect("tree-sitter parse must succeed");
            return;
        };

        let start_byte = position_to_byte(&self.text, range.start, &self.starts);
        let old_end_byte = position_to_byte(&self.text, range.end, &self.starts);

        self.text.replace_range(start_byte..old_end_byte, &change.text);
        // The grammar uses an external scanner whose state is not reliably
        // preserved by tree-sitter's incremental edit path, so reparse fully.
        self.starts = line_starts(&self.text);
        self.tree = parser.parse(&self.text, None).expect("tree-sitter parse must succeed");
    }

    pub fn node_range(&self, node: Node) -> Range {
        Range::new(
            point_to_position(&self.text, node.start_position(), &self.starts),
            point_to_position(&self.text, node.end_position(), &self.starts),
        )
    }
}

/// Thread-safe store of open documents.
#[derive(Clone, Default)]
pub struct Documents {
    inner: Arc<RwLock<HashMap<Url, Document>>>,
}

impl Documents {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&self, doc: Document) {
        self.inner.write().unwrap().insert(doc.uri.clone(), doc);
    }

    pub fn remove(&self, uri: &Url) {
        self.inner.write().unwrap().remove(uri);
    }

    pub fn with<F, R>(&self, uri: &Url, f: F) -> Option<R>
    where
        F: FnOnce(&Document) -> R,
    {
        self.inner.read().unwrap().get(uri).map(f)
    }

    pub fn with_mut<F, R>(&self, uri: &Url, f: F) -> Option<R>
    where
        F: FnOnce(&mut Document) -> R,
    {
        self.inner.write().unwrap().get_mut(uri).map(f)
    }

    /// Snapshot of all open documents' texts (for overlaying unsaved edits on the index).
    pub fn all_texts(&self) -> Vec<(Url, String)> {
        self.inner.read().unwrap().iter().map(|(uri, doc)| (uri.clone(), doc.text.clone())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower_lsp::lsp_types::{Position, Range};

    fn parser() -> Parser {
        let mut p = Parser::new();
        p.set_language(&crate::cangjie_language()).expect("load cangjie grammar");
        p
    }

    #[test]
    fn incremental_change_matches_full_reparse() {
        let mut p = parser();
        let uri = Url::parse("file:///a.cj").unwrap();
        let mut doc = Document::new(uri, 1, "main() {\n    println(\"hi\")\n}\n".into(), &mut p);
        let change = TextDocumentContentChangeEvent {
            range: Some(Range::new(Position::new(1, 13), Position::new(1, 15))),
            range_length: None,
            text: "你好".into(),
        };
        doc.apply_change(&change, &mut p);
        assert!(doc.text.contains("你好"));

        let expected = parser().parse("main() {\n    println(\"你好\")\n}\n", None).unwrap();
        assert_eq!(doc.tree.root_node().to_sexp(), expected.root_node().to_sexp());
    }
}
