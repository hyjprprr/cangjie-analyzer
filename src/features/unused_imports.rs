//! IDEA-style "unused import" diagnostics: an import whose imported name is never
//! referenced in the file is tagged `UNNECESSARY`, which OpenIDEA renders grey
//! (`var(--fg-unused)`) with an "unused" hint — matching IntelliJ IDEA.
//!
//! Detection is syntactic (tree-sitter), not semantic: an imported name is "used"
//! if any identifier node outside the import preamble has the same text. Wildcard
//! imports (`pkg.*`) are never reported: their used set is unknowable and IDEA
//! leaves them alone too.

use std::collections::HashSet;

use tower_lsp::lsp_types::{Diagnostic, DiagnosticSeverity, DiagnosticTag, NumberOrString, Range};
use tree_sitter::Node;

use crate::document::Document;
use crate::util::{byte_to_position, line_starts};

/// One imported name and the byte range of its identifier token.
struct Imported {
    name: String,
    start: usize,
    end: usize,
}

pub fn compute(doc: &Document) -> Vec<Diagnostic> {
    let text = &doc.text;
    let starts = line_starts(text);
    let root = doc.tree.root_node();

    let imports = collect_imports(root, text);
    if imports.is_empty() {
        return Vec::new();
    }
    let used = collect_used_identifiers(root, text);

    let mut out = Vec::new();
    for imp in imports {
        if used.contains(&imp.name) {
            continue;
        }
        let range = Range::new(
            byte_to_position(text, imp.start, &starts),
            byte_to_position(text, imp.end, &starts),
        );
        out.push(Diagnostic {
            range,
            severity: Some(DiagnosticSeverity::HINT),
            source: Some("cangjie-analyzer".into()),
            message: format!("未使用的导入：{}", imp.name),
            tags: Some(vec![DiagnosticTag::UNNECESSARY]),
            code: Some(NumberOrString::String("unused-import".into())),
            ..Default::default()
        });
    }
    out
}

/// Walk the tree and collect imported names from every `import_part`.
fn collect_imports(root: Node, text: &str) -> Vec<Imported> {
    let mut out = Vec::new();
    walk(root, &mut |node| {
        if node.kind() != "import_part" {
            return;
        }
        let part = &text[node.byte_range()];
        // Wildcard imports expose no name to check.
        if part.contains('*') {
            return;
        }
        let mut cursor = node.walk();
        let ids: Vec<Node> = node.children(&mut cursor).filter(|c| c.kind() == "identifier").collect();
        if ids.is_empty() {
            return;
        }
        if let Some(open) = part.find('{') {
            // Grouped import `pkg.{Foo, Bar}`: every identifier after `{` is a name.
            let brace_abs = node.start_byte() + open;
            for id in ids {
                if id.start_byte() > brace_abs {
                    out.push(Imported {
                        name: text[id.byte_range()].to_string(),
                        start: id.start_byte(),
                        end: id.end_byte(),
                    });
                }
            }
        } else {
            // Plain `pkg.Foo`: the last dotted identifier is the imported name. IDEA greys
            // the whole import statement, so use the enclosing import_list as the range.
            let id = ids[ids.len() - 1];
            let (start, end) = node
                .parent()
                .filter(|p| p.kind() == "import_list")
                .map(|p| (p.start_byte(), p.end_byte()))
                .unwrap_or((id.start_byte(), id.end_byte()));
            out.push(Imported {
                name: text[id.byte_range()].to_string(),
                start,
                end,
            });
        }
    });
    out
}

/// All identifier texts outside the import preamble (package/import lines), i.e.
/// identifiers that can count as a use of an imported name.
fn collect_used_identifiers(root: Node, text: &str) -> HashSet<String> {
    let mut used = HashSet::new();
    walk(root, &mut |node| {
        if node.kind() != "identifier" {
            return;
        }
        // Skip identifiers that are part of an import or package path.
        let mut cur = node.parent();
        while let Some(p) = cur {
            match p.kind() {
                "import_part" | "import_list" | "package_header" | "package_name_identifier" => return,
                _ => {}
            }
            cur = p.parent();
        }
        used.insert(text[node.byte_range()].to_string());
    });
    used
}

fn walk<F: FnMut(Node)>(node: Node, f: &mut F) {
    f(node);
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk(child, f);
    }
}
