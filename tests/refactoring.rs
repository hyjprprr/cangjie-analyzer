//! Document-scoped rename and unused-import quickfix.

use std::time::Duration;

use cangjie_analyzer::backend::Backend;
use cangjie_analyzer::service::InlineService;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::time::timeout;
use tower::Service;
use tower_lsp::jsonrpc::Request;

async fn drain(socket: &mut tower_lsp::ClientSocket) {
    while timeout(Duration::from_millis(50), socket.next()).await.is_ok() {}
}

async fn setup(text: &str) -> (InlineService, tower_lsp::ClientSocket, String) {
    let uri = "file:///refactor_demo.cj".to_string();
    let (mut service, mut socket) = InlineService::new(Backend::new);
    service
        .call(
            Request::build("initialize")
                .id(1)
                .params(json!({ "processId": null, "rootUri": null, "capabilities": {} }))
                .finish(),
        )
        .await
        .unwrap();
    service.call(Request::build("initialized").params(json!({})).finish()).await.unwrap();
    drain(&mut socket).await;
    service
        .call(
            Request::build("textDocument/didOpen")
                .params(json!({ "textDocument": { "uri": uri, "languageId": "cangjie", "version": 1, "text": text } }))
                .finish(),
        )
        .await
        .unwrap();
    drain(&mut socket).await;
    (service, socket, uri)
}

async fn request(service: &mut InlineService, id: i64, method: &'static str, params: Value) -> Value {
    let resp = service.call(Request::build(method).id(id).params(params).finish()).await.unwrap().unwrap();
    let (_, body) = resp.into_parts();
    body.unwrap_or(json!(null))
}

#[tokio::test]
async fn rename_replaces_all_occurrences_in_document() {
    let text = "package demo\n\nfunc foo(): Unit {}\n\nmain(): Int64 {\n    foo()\n    foo()\n    return 0\n}\n";
    let (mut service, mut socket, uri) = setup(text).await;

    let prepared = request(
        &mut service,
        10,
        "textDocument/prepareRename",
        json!({ "textDocument": { "uri": uri }, "position": { "line": 2, "character": 6 } }),
    )
    .await;
    assert_eq!(prepared["placeholder"], "foo");

    let edited = request(
        &mut service,
        11,
        "textDocument/rename",
        json!({ "textDocument": { "uri": uri }, "position": { "line": 2, "character": 6 }, "newName": "bar" }),
    )
    .await;
    let edits = edited["changes"][&uri].as_array().expect("rename edits");
    assert_eq!(edits.len(), 3, "declaration + 2 calls: {edits:?}");
    assert!(edits.iter().all(|e| e["newText"] == "bar"), "{edits:?}");

    let invalid = request(
        &mut service,
        12,
        "textDocument/rename",
        json!({ "textDocument": { "uri": uri }, "position": { "line": 2, "character": 6 }, "newName": "func" }),
    )
    .await;
    assert_eq!(invalid, json!(null), "keywords must not be valid rename targets");

    let _ = timeout(Duration::from_millis(50), socket.next()).await;
}

#[tokio::test]
async fn quickfix_removes_unused_import() {
    let text = "package demo\nimport pkg.Foo\n\nmain(): Int64 {\n    return 0\n}\n";
    let (mut service, mut socket, uri) = setup(text).await;

    let actions = request(
        &mut service,
        20,
        "textDocument/codeAction",
        json!({
            "textDocument": { "uri": uri },
            "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 16 } },
            "context": { "diagnostics": [] }
        }),
    )
    .await;
    let actions = actions.as_array().expect("code actions");
    assert_eq!(actions.len(), 1, "expected one quickfix: {actions:?}");
    assert_eq!(actions[0]["title"], "Remove unused import");
    let edit = &actions[0]["edit"]["changes"][&uri][0];
    assert_eq!(edit["newText"], "");
    let line = edit["range"]["start"]["line"].as_u64().unwrap();
    assert_eq!(line, 1);

    let _ = timeout(Duration::from_millis(50), socket.next()).await;
}

#[tokio::test]
async fn quickfix_removes_one_name_from_grouped_import() {
    let text = "package demo\nimport pkg.{Foo, Bar}\n\nmain(): Int64 {\n    let x = Bar\n    return 0\n}\n";
    let (mut service, mut socket, uri) = setup(text).await;

    let actions = request(
        &mut service,
        30,
        "textDocument/codeAction",
        json!({
            "textDocument": { "uri": uri },
            "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 21 } },
            "context": { "diagnostics": [] }
        }),
    )
    .await;
    let actions = actions.as_array().expect("code actions");
    assert_eq!(actions.len(), 1, "only Foo is unused: {actions:?}");
    let edit = &actions[0]["edit"]["changes"][&uri][0];
    // Applying the edit to line 1 must remove `Foo, ` and keep `Bar`.
    let start = edit["range"]["start"]["character"].as_u64().unwrap() as usize;
    let end = edit["range"]["end"]["character"].as_u64().unwrap() as usize;
    let line = "import pkg.{Foo, Bar}";
    let after = format!("{}{}", &line[..start], &line[end..]);
    assert_eq!(after, "import pkg.{Bar}", "got: {after}");

    let _ = timeout(Duration::from_millis(50), socket.next()).await;
}
