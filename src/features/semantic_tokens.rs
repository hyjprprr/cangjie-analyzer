//! Semantic tokens from the grammar's `highlights.scm`, with DEFINITION modifiers
//! derived from `outline.scm`.

use streaming_iterator::StreamingIterator;
use tower_lsp::lsp_types::{SemanticToken, SemanticTokenModifier, SemanticTokenType};
use tree_sitter::{Query, QueryCursor};

use crate::document::Document;
use crate::util::{byte_to_position, utf16_len};

// OpenIDEA 的语义高亮分两层：
//   - Lezer 层（ui-mode）：唯一能着色 string/number/comment/operator 的层；
//   - Semantic 层：只处理下面这些类型，且必须与 OpenIDEA 的 TYPE_CLASS 映射表
//     (src/editor/lsp/semantic/index.ts) 的键一致，否则会被 IDE 丢弃（不着色）。
// TYPE_CLASS 里没有裸 "keyword"/"number"/"string"/"comment"/"operator"/"constructor"，
// 所以：关键字用 "selfKeyword"（TYPE_CLASS → keyword class，CSS 存在）；
// string/number/comment/operator 交给 Lezer，不在此发出；constructor 归入 function。
const SELF_KEYWORD: SemanticTokenType = SemanticTokenType::new("selfKeyword");
const SELF_TYPE_KEYWORD: SemanticTokenType = SemanticTokenType::new("selfTypeKeyword");
const CONSTANT: SemanticTokenType = SemanticTokenType::new("constant");

/// 基本类型名：these render orange (TYPE_CLASS selfTypeKeyword → keyword class → #cf8e6d),
/// matching the official DevEco tool. The grammar parses String/Bool as `user_type`, so we must
/// distinguish them from reference types by name. All other type names (ArrayList, user classes)
/// render as the function-definition colour (TYPE_CLASS function + DEFINITION modifier → #56a8f5).
const PRIMITIVE_TYPES: &[&str] = &[
    "String", "Bool", "Boolean", "Char", "Rune", "Unit", "Nothing", "This",
    "Int8", "Int16", "Int32", "Int64", "IntNative",
    "Uint8", "Uint16", "Uint32", "Uint64", "UintNative",
    "Float16", "Float32", "Float64",
];

fn is_primitive_type(text: &[u8]) -> bool {
    let s = std::str::from_utf8(text).unwrap_or("");
    let first = s.split(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("");
    PRIMITIVE_TYPES.contains(&first)
}

/// From a `call_suffix` node, find the identifier being called. The callee is the
/// first named child of the parent `postfix_expression`; descend into its last named
/// child (skipping member chains, prefix operators, type arguments) until an identifier
/// is reached. E.g. `foo()`, `this.executor.execute()`, `!respIsError()`.
pub(crate) fn call_callee(call_suffix: tree_sitter::Node<'_>) -> Option<tree_sitter::Node<'_>> {
    fn rightmost_ident(node: tree_sitter::Node<'_>) -> Option<tree_sitter::Node<'_>> {
        if node.kind() == "identifier" {
            return Some(node);
        }
        let mut cursor = node.walk();
        let last = node.named_children(&mut cursor).last()?;
        rightmost_ident(last)
    }
    let parent = call_suffix.parent()?;
    let mut cursor = parent.walk();
    let callee = parent.named_children(&mut cursor).next()?;
    rightmost_ident(callee)
}

/// Type name of a `user_type` node: its rightmost path identifier, excluding type arguments.
/// So `Array<Int64>` yields `Array`, letting `<Int64>` be coloured by its own type rule.
fn user_type_name(node: tree_sitter::Node<'_>) -> Option<tree_sitter::Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|n| n.kind() == "identifier")
        .last()
}

pub const TOKEN_TYPES: &[SemanticTokenType] = &[
    SemanticTokenType::TYPE,          // 0  → type
    SemanticTokenType::FUNCTION,      // 1  → function
    SemanticTokenType::METHOD,        // 2  → function
    SemanticTokenType::VARIABLE,      // 3  → variable
    CONSTANT,                        // 4  → constant
    SemanticTokenType::PROPERTY,      // 5  → property
    SemanticTokenType::ENUM_MEMBER,   // 6  → constant
    SELF_KEYWORD,                    // 7  → keyword
    SemanticTokenType::MACRO,        // 8  → macro
    SemanticTokenType::PARAMETER,     // 9  → parameter
    SemanticTokenType::NAMESPACE,     // 10 → namespace
    SemanticTokenType::new("annotation"), // 11 → annotation（@Entry/@State 等）
    SELF_TYPE_KEYWORD,               // 12 → selfTypeKeyword（TYPE_CLASS → keyword class → 橙色，类型名用）
];

pub const TOKEN_MODIFIERS: &[SemanticTokenModifier] = &[SemanticTokenModifier::DEFINITION];

fn token_type(capture: &str) -> Option<usize> {
    Some(match capture {
        // 类型名用 selfTypeKeyword：OpenIDEA 的 TYPE_CLASS 把它映射到 keyword class（橙色 #cf8e6d），
        // 与官方 DevEco 工具一致；裸 "type" 映射到 --syn-type 浅灰，几乎看不出颜色。
        "type" | "type.primitive" => 12,
        "function" | "function.call" | "functionExpression" | "constructor" => 1,
        "method" | "method.call" | "arrowFunction" => 2,
        "variable" => 3,
        "constant" | "constant.builtin" => 4,
        "property" => 5,
        "enumMember" => 6,
        "keyword" => 7,
        "macro" => 8,
        "parameter" => 9,
        "namespace" => 10,
        "annotation" | "decorator" => 11,
        // string/number/comment/operator 由 Lezer 层着色，语义层不发这些 token。
        _ => return None,
    })
}

#[derive(Clone, Copy)]
struct RawToken {
    start: usize,
    end: usize,
    ty: usize,
    mods: u32,
}

pub fn compute(doc: &Document, highlights: &Query, outline: &Query) -> Vec<SemanticToken> {
    let bytes = doc.text.as_bytes();

    // Definition ranges: the `name` capture of every outline pattern.
    let mut definitions: Vec<(usize, usize)> = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(outline, doc.tree.root_node(), bytes);
    while let Some(m) = matches.next() {
        for capture in m.captures {
            if outline.capture_names()[capture.index as usize] == "name" {
                let range = capture.node.byte_range();
                definitions.push((range.start, range.end));
            }
        }
    }
    definitions.sort();

    let mut raw: Vec<RawToken> = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(highlights, doc.tree.root_node(), bytes);
    while let Some(m) = matches.next() {
        for capture in m.captures {
            let name = highlights.capture_names()[capture.index as usize];
            // 函数调用：capture 是 call_suffix，着色目标是它的 callee 标识符。
            // 从 call_suffix 的父 postfix_expression 的第一个子节点里找出被调用的标识符：
            // 支持 foo(...)、this.executor.execute(...)、!respIsError(...) 等。
            let call_range;
            let type_range;
            let range = if name == "function.call" && capture.node.kind() != "identifier" {
                let Some(callee) = call_callee(capture.node) else { continue };
                call_range = callee.byte_range();
                call_range.clone()
            } else if name == "type" && capture.node.kind() == "user_type" {
                let Some(id) = user_type_name(capture.node) else { continue };
                type_range = id.byte_range();
                type_range.clone()
            } else {
                capture.node.byte_range()
            };
            // 单引号 raw string（#'...'#）被 Scala Lezer 误判为字符常量（斜体紫）。
            // 只对单引号的发出 annotation token（非斜体），覆盖掉这个错误着色；
            // 双引号 raw string（###"..."###）由 Lezer 正确着色为绿色，不发出。
            let (ty, force_definition) = if name == "rawstring" {
                let text = &bytes[range.start..range.end];
                let single_quote = text.iter().position(|&b| b == b'\'').map(|i| {
                    text[..i].iter().all(|&b| b == b'#')
                }).unwrap_or(false);
                if !single_quote { continue; }
                (11, false) // annotation
            } else if name == "type" || name == "type.primitive" {
                let text = &bytes[range.start..range.end];
                if is_primitive_type(text) {
                    (12, false) // 基本类型 → selfTypeKeyword → 橙色
                } else {
                    // 引用类型 → function + DEFINITION → 函数定义名的蓝色 #56a8f5
                    (1, true)
                }
            } else if name == "function.call" {
                // 函数调用 → function + DEFINITION → 函数定义名的蓝色 #56a8f5
                (1, true)
            } else {
                let Some(ty) = token_type(name) else { continue };
                (ty, false)
            };
            let mut mods = u32::from(definitions.binary_search(&(range.start, range.end)).is_ok());
            if force_definition {
                mods |= 1;
            }
            raw.push(RawToken { start: range.start, end: range.end, ty, mods });
        }
    }

    // Longest first, then earliest; drop overlapping captures (LSP tokens cannot overlap).
    raw.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
    let mut deduped: Vec<RawToken> = Vec::new();
    for token in raw {
        if deduped.iter().any(|p| token.start < p.end && p.start < token.end) {
            continue;
        }
        deduped.push(token);
    }

    let starts = &doc.starts;
    let mut out = Vec::new();
    let mut prev_line = 0u32;
    let mut prev_start = 0u32;
    for token in deduped {
        let sp = byte_to_position(&doc.text, token.start, starts);
        let ep = byte_to_position(&doc.text, token.end, starts);
        if sp.line == ep.line {
            if ep.character > sp.character {
                push(&mut out, sp.line, sp.character, ep.character - sp.character, token, &mut prev_line, &mut prev_start);
            }
        } else {
            let first_end = utf16_line_len(&doc.text, sp.line as usize, starts);
            if first_end > sp.character {
                push(&mut out, sp.line, sp.character, first_end - sp.character, token, &mut prev_line, &mut prev_start);
            }
            for line in (sp.line + 1)..ep.line {
                let len = utf16_line_len(&doc.text, line as usize, starts);
                if len > 0 {
                    push(&mut out, line, 0, len, token, &mut prev_line, &mut prev_start);
                }
            }
            if ep.character > 0 {
                push(&mut out, ep.line, 0, ep.character, token, &mut prev_line, &mut prev_start);
            }
        }
    }
    out
}

fn utf16_line_len(text: &str, line: usize, starts: &[usize]) -> u32 {
    let Some(&start) = starts.get(line) else { return 0 };
    let end = text[start..].find('\n').map(|i| start + i).unwrap_or(text.len());
    utf16_len(&text[start..end])
}

fn push(
    out: &mut Vec<SemanticToken>,
    line: u32,
    start: u32,
    length: u32,
    token: RawToken,
    prev_line: &mut u32,
    prev_start: &mut u32,
) {
    out.push(SemanticToken {
        delta_line: line - *prev_line,
        delta_start: if line == *prev_line { start - *prev_start } else { start },
        length,
        token_type: token.ty as u32,
        token_modifiers_bitset: token.mods,
    });
    *prev_line = line;
    *prev_start = start;
}
