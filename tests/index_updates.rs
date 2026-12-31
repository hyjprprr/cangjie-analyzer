//! The declaration index must follow edits, closes and external file changes.

use std::fs;
use std::time::Duration;

use cangjie_analyzer::backend::Backend;
use cangjie_analyzer::service::InlineService;
use futures::StreamExt;
use serde_json::Value;
use serde_json::json;
use tokio::time::timeout;
use tower::Service;
use tower_lsp::jsonrpc::Request;
use tower_lsp::ClientSocket;

fn temp_workspace(tag: &str) -> (std::path::PathBuf, String, String, String) {
    let dir = std::env::temp_dir().join(format!("cj-index-{}-{}", std::process::id(), tag));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let root = format!("file:///{}", dir.to_string_lossy().replace('\\', "/"));
    let def_uri = format!("{root}/def.cj");
    let use_uri = format!("{root}/use.cj");
    let def_src = "package demo\n\npublic func first(): Unit {}\n";
    let use_src = "package demo\n\nmain(): Int64 {\n    first()\n    return 0\n}\n";
    fs::write(dir.join("def.cj"), def_src).unwrap();
    fs::write(dir.join("use.cj"), use_src).unwrap();
    (dir, root, def_uri, use_uri)
}

/// tower-lsp's client channel has capacity 1; drain published diagnostics so
/// handlers awaiting `publish_diagnostics` never block in the test harness.
async fn drain(socket: &mut ClientSocket) {
    while timeout(Duration::from_millis(50), socket.next()).await.is_ok() {}
}

async fn notify(service: &mut InlineService, socket: &mut ClientSocket, method: &'static str, params: Value) {
    service.call(Request::build(method).params(params).finish()).await.unwrap();
    drain(socket).await;
}

async fn request(service: &mut InlineService, id: i64, method: &'static str, params: Value) -> Value {
    let resp = service.call(Request::build(method).id(id).params(params).finish()).await.unwrap().unwrap();
    let (_, body) = resp.into_parts();
    body.unwrap_or(json!(null))
}

async fn init(service: &mut InlineService, socket: &mut ClientSocket, root: &str) {
    let resp = service
        .call(
            Request::build("initialize")
                .id(1)
                .params(json!({
                    "processId": null, "rootUri": root,
                    "workspaceFolders": [{ "uri": root, "name": "ws" }], "capabilities": {}
                }))
                .finish(),
        )
        .await
        .unwrap();
    assert!(resp.is_some());
    service.call(Request::build("initialized").params(json!({})).finish()).await.unwrap();
    drain(socket).await;
}

fn open_params(uri: &str, text: &str) -> Value {
    json!({ "textDocument": { "uri": uri, "languageId": "cangjie", "version": 1, "text": text } })
}

fn full_change(version: i32, text: &str) -> Value {
    json!({
        "textDocument": { "uri": "IGNORE", "version": version },
        "contentChanges": [{ "text": text }]
    })
}

#[tokio::test]
async fn unsaved_edits_and_close_refresh_workspace_index() {
    let (dir, root, def_uri, use_uri) = temp_workspace("live");
    let (mut service, mut socket) = InlineService::new(Backend::new);
    init(&mut service, &mut socket, &root).await;

    notify(&mut service, &mut socket, "textDocument/didOpen", open_params(&def_uri, "package demo\n\npublic func first(): Unit {}\n")).await;
    notify(&mut service, &mut socket, "textDocument/didOpen", open_params(&use_uri, "package demo\n\nmain(): Int64 {\n    first()\n    return 0\n}\n")).await;

    // Add a new declaration in the unsaved buffer.
    let edited = "package demo\n\npublic func first(): Unit {}\npublic func brandNew(): Unit {}\n";
    let mut change = full_change(2, edited);
    change["textDocument"]["uri"] = json!(def_uri);
    notify(&mut service, &mut socket, "textDocument/didChange", change).await;

    let syms = request(&mut service, 10, "workspace/symbol", json!({ "query": "brandNew" })).await;
    assert!(syms.as_array().is_some_and(|a| a.iter().any(|s| s["name"] == "brandNew")), "unsaved declaration must be indexed: {syms}");

    // Definition lookup from another open file sees the new declaration.
    let def = request(
        &mut service,
        11,
        "textDocument/definition",
        json!({ "textDocument": { "uri": use_uri }, "position": { "line": 3, "character": 4 } }),
    )
    .await;
    assert!(def.to_string().contains("def.cj"), "definition must resolve in def.cj: {def}");

    // Completion offers the new declaration from the index.
    let comp = request(
        &mut service,
        12,
        "textDocument/completion",
        json!({ "textDocument": { "uri": use_uri }, "position": { "line": 3, "character": 4 } }),
    )
    .await;
    assert!(comp.to_string().contains("brandNew"), "completion must include brandNew: {comp}");

    // Closing the file discards the unsaved declaration and restores the disk version.
    notify(&mut service, &mut socket, "textDocument/didClose", json!({ "textDocument": { "uri": def_uri } })).await;
    let syms = request(&mut service, 13, "workspace/symbol", json!({ "query": "brandNew" })).await;
    assert_eq!(syms.as_array().map(Vec::len), Some(0), "unsaved declaration must disappear after close: {syms}");

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn watched_file_events_update_index() {
    let (dir, root, _, _) = temp_workspace("watch");
    let (mut service, mut socket) = InlineService::new(Backend::new);
    init(&mut service, &mut socket, &root).await;

    // External file creation.
    let extra = dir.join("extra.cj");
    fs::write(&extra, "package demo\n\npublic func externalFn(): Unit {}\n").unwrap();
    let extra_uri = format!("{root}/extra.cj");
    notify(
        &mut service,
        &mut socket,
        "workspace/didChangeWatchedFiles",
        json!({ "changes": [{ "uri": extra_uri, "type": 1 }] }),
    )
    .await;
    let syms = request(&mut service, 20, "workspace/symbol", json!({ "query": "externalFn" })).await;
    assert!(syms.as_array().is_some_and(|a| !a.is_empty()), "created file must be indexed: {syms}");

    // External deletion.
    fs::remove_file(&extra).unwrap();
    notify(
        &mut service,
        &mut socket,
        "workspace/didChangeWatchedFiles",
        json!({ "changes": [{ "uri": extra_uri, "type": 3 }] }),
    )
    .await;
    let syms = request(&mut service, 21, "workspace/symbol", json!({ "query": "externalFn" })).await;
    assert_eq!(syms.as_array().map(Vec::len), Some(0), "deleted file must leave the index: {syms}");

    let _ = fs::remove_dir_all(&dir);
}
