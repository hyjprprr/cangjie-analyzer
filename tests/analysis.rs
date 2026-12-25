use cangjie_analyzer::cangjie_language;
use cangjie_analyzer::document::Document;
use cangjie_analyzer::features::{diagnostics, folding, semantic_tokens, symbols};
use tower_lsp::lsp_types::{Position, SemanticTokenType, Url};
use tree_sitter::{Parser, Query};

const SOURCE: &str = r#"package demo

public class Greeter {
    private var name: String = "Cangjie"

    public init(name: String) {
        this.name = name
    }

    public func greet(): String {
        return "Hello, ${name}!"
    }
}

enum Color {
    Red | Green | Blue
}

main(): Int64 {
    let g = Greeter("world")
    println(g.greet())
    return 0
}
"#;

fn document(source: &str) -> Document {
    let mut parser = Parser::new();
    parser.set_language(&cangjie_language()).unwrap();
    Document::new(Url::parse("file:///test.cj").unwrap(), 1, source.to_string(), &mut parser)
}

fn queries() -> (Query, Query) {
    let language = cangjie_language();
    let highlights = Query::new(&language, include_str!("../queries/highlights.scm")).unwrap();
    let outline = Query::new(&language, include_str!("../queries/outline.scm")).unwrap();
    (highlights, outline)
}

#[test]
fn document_symbols_include_package_class_methods_and_enum() {
    let doc = document(SOURCE);
    let (_, outline) = queries();
    let found = symbols::compute(&doc, &outline);

    fn flatten(symbols: &[tower_lsp::lsp_types::DocumentSymbol], out: &mut Vec<String>) {
        for s in symbols {
            out.push(s.name.clone());
            if let Some(children) = &s.children {
                flatten(children, out);
            }
        }
    }
    let mut names = Vec::new();
    flatten(&found, &mut names);

    assert!(names.contains(&"demo".to_string()), "package symbol: {names:?}");
    assert!(names.contains(&"Greeter".to_string()), "class symbol: {names:?}");
    assert!(names.contains(&"greet".to_string()), "method symbol: {names:?}");
    assert!(names.contains(&"Color".to_string()), "enum symbol: {names:?}");
}

#[test]
fn semantic_tokens_cover_keywords_types_strings_and_functions() {
    let doc = document(SOURCE);
    let (highlights, outline) = queries();
    let tokens = semantic_tokens::compute(&doc, &highlights, &outline);
    assert!(!tokens.is_empty(), "expected semantic tokens");

    let types: Vec<SemanticTokenType> = tokens
        .iter()
        .map(|t| semantic_tokens::TOKEN_TYPES[t.token_type as usize].clone())
        .collect();
    // 关键字用 selfKeyword，类型名用 selfTypeKeyword —— OpenIDEA 的 TYPE_CLASS 都映射到
    // keyword class（橙色），与官方 DevEco 工具一致；裸 "type" 映射到浅灰，不再使用。
    let self_keyword = SemanticTokenType::new("selfKeyword");
    let self_type_keyword = SemanticTokenType::new("selfTypeKeyword");
    assert!(types.contains(&self_keyword), "keyword token: {types:?}");
    assert!(types.contains(&self_type_keyword), "type token (selfTypeKeyword): {types:?}");
    // string/number/comment/operator 由 ui-mode 的 Lezer 层着色，语义层不再发出。
    assert!(types.contains(&SemanticTokenType::FUNCTION), "function token: {types:?}");
}

#[test]
fn semantic_tokens_use_utf16_columns_for_chinese_identifiers() {
    let source = "main() {\n    let 变量 = \"你好\"\n    println(变量)\n}\n";
    let doc = document(source);
    let (highlights, outline) = queries();
    let tokens = semantic_tokens::compute(&doc, &highlights, &outline);

    // Decode absolute positions from the LSP delta encoding. The Chinese
    // identifier starts at line 1, UTF-16 column 8, and is 2 units long.
    let mut line = 0u32;
    let mut start = 0u32;
    let mut found = false;
    for token in &tokens {
        line += token.delta_line;
        start = if token.delta_line > 0 { token.delta_start } else { start + token.delta_start };
        if line == 1 && start == 8 && token.length == 2 {
            found = true;
        }
    }
    assert!(found, "Chinese identifier token at line 1 col 8 len 2: {tokens:?}");
}

#[test]
fn syntax_error_produces_diagnostic() {
    let doc = document("main() {\n    let x = \n}\n");
    let found = diagnostics::compute(&doc);
    assert!(!found.is_empty(), "expected a syntax diagnostic");
    assert!(found.iter().all(|d| d.source.as_deref() == Some("cangjie-analyzer")));
}

#[test]
fn folding_ranges_cover_multiline_blocks() {
    let doc = document(SOURCE);
    let found = folding::compute(&doc);
    assert!(!found.is_empty(), "expected folding ranges");
    assert!(found.iter().any(|r| r.start_line < r.end_line));
}

#[test]
fn position_helpers_roundtrip_utf16() {
    let source = "let 变量 = 1\nmain() {}";
    let doc = document(source);
    let start = doc.starts;
    let pos = Position::new(0, 7);
    let byte = cangjie_analyzer::util::position_to_byte(&doc.text, pos, &start);
    assert_eq!(cangjie_analyzer::util::byte_to_position(&doc.text, byte, &start), pos);
}

#[test]
fn grouped_import_parses_without_error() {
    // OHOS Cangjie SDK uses `import pkg.path.{A, B, C}`; the vendored grammar
    // originally flagged this valid syntax as a syntax error.
    let doc = document("import ohos.arkui.ui_context.{AnimatorDirection, AnimatorFill}\n");
    let found = diagnostics::compute(&doc);
    assert!(found.is_empty(), "grouped import must not produce a diagnostic: {found:?}");
}

#[test]
fn unused_imports_are_tagged_unnecessary() {
    use cangjie_analyzer::features::unused_imports;
    use tower_lsp::lsp_types::DiagnosticTag;

    let doc = document(
        "package demo\nimport std.collection.ArrayList\nimport pkg.{Foo, Bar}\nimport kit.ArkUI.*\nmain() {\n    let x = ArrayList<String>()\n}\n",
    );
    let found = unused_imports::compute(&doc);
    let names: Vec<_> = found.iter().map(|d| d.message.clone()).collect();
    // ArrayList is used; Foo/Bar are not; wildcard is skipped.
    assert_eq!(found.len(), 2, "expected Foo and Bar unused: {names:?}");
    assert!(names.iter().any(|n| n.contains("Foo")) && names.iter().any(|n| n.contains("Bar")));
    assert!(names.iter().all(|n| !n.contains("ArrayList") && !n.contains("*")));
    assert!(found.iter().all(|d| d.tags.as_ref().is_some_and(|t| t.contains(&DiagnosticTag::UNNECESSARY))));
}

#[test]
fn primitive_types_orange_reference_types_blue() {
    use tower_lsp::lsp_types::SemanticTokenType;

    let source = "package demo\nclass C {\n    let s: String\n    let n: Int64\n    let b: Bool\n    let a: ArrayList<String>\n    let c: MyRef\n}\n";
    let doc = document(source);
    let (highlights, outline) = queries();
    let tokens = semantic_tokens::compute(&doc, &highlights, &outline);

    // Decode (line, col, text) -> (type name, definition modifier) for each token.
    let lines: Vec<&str> = source.lines().collect();
    let mut line = 0u32;
    let mut col = 0u32;
    let mut by_text: std::collections::HashMap<String, (String, bool)> = std::collections::HashMap::new();
    for t in &tokens {
        line += t.delta_line;
        if t.delta_line > 0 { col = 0; }
        col += t.delta_start;
        let text: String = lines
            .get(line as usize)
            .unwrap_or(&"")
            .chars()
            .skip(col as usize)
            .take(t.length as usize)
            .collect();
        let ty = semantic_tokens::TOKEN_TYPES[t.token_type as usize].as_str().to_string();
        let def = t.token_modifiers_bitset & 1 == 1;
        by_text.insert(text, (ty, def));
    }

    // 基本类型 → selfTypeKeyword（keyword class → 橙色），无 DEFINITION modifier。
    let orange = SemanticTokenType::new("selfTypeKeyword").as_str().to_string();
    for name in ["String", "Int64", "Bool"] {
        let (ty, _) = by_text.get(name).cloned().unwrap_or(("<none>".into(), false));
        assert_eq!(ty, orange, "{name} 应为橙色 selfTypeKeyword, got {ty}");
    }
    // 引用类型 → function + DEFINITION modifier（函数定义名的蓝色 #56a8f5）。
    let blue = SemanticTokenType::FUNCTION.as_str().to_string();
    for name in ["ArrayList", "MyRef"] {
        let (ty, def) = by_text.get(name).cloned().unwrap_or(("<none>".into(), false));
        assert_eq!(ty, blue, "{name} 应为 function token, got {ty}");
        assert!(def, "{name} 应带 DEFINITION modifier 以渲染成函数定义名的蓝色");
    }
}

#[test]
fn function_calls_use_function_token() {
    use tower_lsp::lsp_types::SemanticTokenType;

    let source = "main() {\n    let d = this.executor.execute([\"X\"])\n    let ok = !respIsError(d)\n    let t = respTextOf(d)\n}\n";
    let doc = document(source);
    let (highlights, outline) = queries();
    let tokens = semantic_tokens::compute(&doc, &highlights, &outline);

    let lines: Vec<&str> = source.lines().collect();
    let mut line = 0u32;
    let mut col = 0u32;
    let mut by_text: std::collections::HashMap<String, (String, bool)> = std::collections::HashMap::new();
    for t in &tokens {
        line += t.delta_line;
        if t.delta_line > 0 { col = 0; }
        col += t.delta_start;
        let text: String = lines.get(line as usize).unwrap_or(&"")
            .chars().skip(col as usize).take(t.length as usize).collect();
        let ty = semantic_tokens::TOKEN_TYPES[t.token_type as usize].as_str().to_string();
        by_text.insert(text, (ty, t.token_modifiers_bitset & 1 == 1));
    }

    let func = SemanticTokenType::FUNCTION.as_str().to_string();
    for name in ["execute", "respIsError", "respTextOf"] {
        let (ty, def) = by_text.get(name).cloned().unwrap_or(("<none>".into(), false));
        assert_eq!(ty, func, "{name} 函数调用应为 function token, got {ty}");
        assert!(def, "{name} 应带 DEFINITION modifier 渲染成蓝色");
    }
}

#[test]
fn trailing_lambda_call_and_catch_type_use_function_token() {
    use tower_lsp::lsp_types::SemanticTokenType;

    let source = "func f(values: Array<Int64>): Unit {\n    let doubled = values.map { x => x * 2 }\n    try {\n        println(\"done\")\n    } catch (e: Exception) {\n    }\n}\n";
    let doc = document(source);
    let (highlights, outline) = queries();
    let tokens = semantic_tokens::compute(&doc, &highlights, &outline);

    let lines: Vec<&str> = source.lines().collect();
    let mut line = 0u32;
    let mut col = 0u32;
    let mut by_text: std::collections::HashMap<String, (String, bool)> = std::collections::HashMap::new();
    for t in &tokens {
        line += t.delta_line;
        if t.delta_line > 0 { col = 0; }
        col += t.delta_start;
        let text: String = lines.get(line as usize).unwrap_or(&"")
            .chars().skip(col as usize).take(t.length as usize).collect();
        let ty = semantic_tokens::TOKEN_TYPES[t.token_type as usize].as_str().to_string();
        by_text.insert(text, (ty, t.token_modifiers_bitset & 1 == 1));
    }

    let func = SemanticTokenType::FUNCTION.as_str().to_string();
    for name in ["map", "Exception"] {
        let (ty, def) = by_text.get(name).cloned().unwrap_or(("<none>".into(), false));
        assert_eq!(ty, func, "{name} 应为 function token, got {ty}");
        assert!(def, "{name} 应带 DEFINITION modifier 渲染成蓝色");
    }
    // 接收者 values 不应被尾随 lambda 规则误标为函数调用。
    assert!(!by_text.get("values").is_some_and(|(ty, _)| ty == &func), "values 不应变成蓝色函数调用");
}

#[test]
fn generic_type_arguments_and_operator_body_keep_their_own_tokens() {
    use tower_lsp::lsp_types::SemanticTokenType;

    let source = "package demo\nstruct Point2D {\n    public operator func +(other: Point2D): Point2D {\n        return Point2D(this.x + other.x, this.y + other.y)\n    }\n}\nfunc f(): Unit {\n    let numbers: Array<Int64> = [1]\n    let matrix: Array<Array<Int64>> = []\n    let pair: (Int64, String) = (42, \"a\")\n}\n";
    let doc = document(source);
    let (highlights, outline) = queries();
    let tokens = semantic_tokens::compute(&doc, &highlights, &outline);

    let lines: Vec<&str> = source.lines().collect();
    let mut line = 0u32;
    let mut col = 0u32;
    let mut spans: Vec<(u32, u32, u32, String)> = Vec::new();
    for t in &tokens {
        line += t.delta_line;
        if t.delta_line > 0 { col = 0; }
        col += t.delta_start;
        let ty = semantic_tokens::TOKEN_TYPES[t.token_type as usize].as_str().to_string();
        spans.push((line, col, t.length, ty));
    }
    let token_at = |line: usize, text: &str| -> Option<String> {
        let col = lines[line].find(text)? as u32;
        spans.iter().find(|(l, c, _, _)| *l == line as u32 && *c == col).map(|(_, _, _, ty)| ty.clone())
    };

    let blue = SemanticTokenType::FUNCTION.as_str().to_string();
    let orange = SemanticTokenType::new("selfTypeKeyword").as_str().to_string();

    // `+` 运算符应蓝色，且不应有覆盖整个 operator 定义的巨型 function token
    assert_eq!(token_at(2, "+"), Some(blue.clone()), "operator + 应为 function token");
    assert!(!spans.iter().any(|(l, _, len, ty)| *l == 2 && *len > 20 && ty == &blue), "operator 定义不应整段染色");
    // Point2D 构造调用应蓝色，而不是被整个 operator 函数吞成白色
    assert_eq!(token_at(3, "Point2D("), Some(blue.clone()), "Point2D(...) 应为蓝色");
    // 泛型实参、嵌套泛型、元组内的基本类型按自身颜色（橙色），容器类型蓝色
    assert_eq!(token_at(7, "Array<Int64>"), Some(blue), "Array 应为蓝色");
    assert_eq!(token_at(7, "Int64>"), Some(orange.clone()), "Array<Int64> 中的 Int64 应为橙色");
    assert_eq!(token_at(8, "Int64>>"), Some(orange.clone()), "Array<Array<Int64>> 内层 Int64 应为橙色");
    assert_eq!(token_at(9, "Int64,"), Some(orange.clone()), "元组中的 Int64 应为橙色");
    assert_eq!(token_at(9, "String)"), Some(orange), "元组中的 String 应为橙色");
}

#[test]
fn hover_shows_leading_doc_comment() {
    use cangjie_analyzer::features::navigation;
    use tower_lsp::lsp_types::HoverContents;

    let src = r#"package demo

/// Adds two numbers.
/// Returns their sum.
func add(a: Int64, b: Int64): Int64 {
    return a + b
}

/* Block doc
 * for Point
 */
struct Point {
    let x: Int64 = 0
}

class Calc {
    /// Doubles a value.
    func double(x: Int64): Int64 {
        return x * 2
    }
}

main(): Int64 {
    let p = Point()
    let c = Calc()
    return add(1, 2) + c.double(3)
}
"#;
    let doc = document(src);
    let hover = navigation::hover(&doc, Position::new(25, 12), None).expect("hover on add call");
    let HoverContents::Markup(markup) = hover.contents else { panic!("expected markdown hover") };
    assert!(markup.value.contains("func add(a: Int64, b: Int64): Int64"), "{}", markup.value);
    assert!(markup.value.contains("Adds two numbers.\nReturns their sum."), "{}", markup.value);

    let hover = navigation::hover(&doc, Position::new(23, 12), None).expect("hover on Point call");
    let HoverContents::Markup(markup) = hover.contents else { panic!("expected markdown hover") };
    assert!(markup.value.contains("struct Point {"), "{}", markup.value);
    assert!(markup.value.contains("Block doc\nfor Point"), "{}", markup.value);

    let hover = navigation::hover(&doc, Position::new(25, 26), None).expect("hover on double call");
    let HoverContents::Markup(markup) = hover.contents else { panic!("expected markdown hover") };
    assert!(markup.value.contains("func double(x: Int64): Int64"), "{}", markup.value);
    assert!(markup.value.contains("Doubles a value."), "{}", markup.value);
}

#[test]
fn inout_argument_accepts_plain_identifier_and_member_expression() {
    let src = r#"main(): Int64 {
    let wc = WNDCLASSEX()
    RegisterClassExA(inout wc)
    var msg = WinMsg()
    GetMessageA(inout msg, CPointer<Unit>(), 0, 0)
    TranslateMessage(inout msg)
    DispatchMessageA(inout msg)
    inout obj.field
    return 0
}
"#;
    let doc = document(src);
    assert!(diagnostics::compute(&doc).is_empty(), "{:?}", diagnostics::compute(&doc));
}

#[test]
fn inline_completion_suggests_function_name_suffix() {
    use cangjie_analyzer::features::inline_completion;

    let src = r#"package demo

func calculateTotal(): Int64 {
    return 0
}

func calculateAverage(): Int64 {
    return 0
}

main(): Int64 {
    return calcul
}
"#;
    let doc = document(src);
    let items = inline_completion::suggest(&doc, Position::new(11, 17), None, 2).expect("ghost suggestion");
    assert_eq!(items.len(), 2);
    // insertText replaces the whole prefix; the editor shows only the suffix as grey text.
    assert!(items.iter().all(|i| i.insert_text.starts_with("calcul")), "{items:?}");
    assert_eq!(items[0].insert_text, "calculateTotal");
    assert_eq!(items[1].insert_text, "calculateAverage");
    assert_eq!(items[0].range.start, Position::new(11, 11));
    assert_eq!(items[0].range.end, Position::new(11, 17));

    // No ghost text inside a comment, or in the middle of a word.
    assert!(inline_completion::suggest(&doc, Position::new(11, 14), None, 1).is_none());
}

#[test]
fn enum_pattern_qualified_case() {
    let src = r#"enum JsonKind { JsArray | JsString }
func f(v: JsonKind) {
    match (v.kind()) {
        case JsonKind.JsArray =>
            let items = ArrayList<String>()
            for (item in v.asArray().getItems()) {
                match (item.kind()) {
                    case JsonKind.JsString => items.add(item.asString().getValue())
                    case _ => ()
                }
            }
            normalizeSniffExtensions(items)
        case JsonKind.JsString | _ => ()
    }
}
"#;
    let doc = document(src);
    assert!(diagnostics::compute(&doc).is_empty(), "{:?}", diagnostics::compute(&doc));
}
