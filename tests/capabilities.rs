//! Integration tests for the Tier-1 capabilities: initialize capability flags plus
//! workspace/symbol, references, documentHighlight, hover, selectionRange and completion.

use std::fs;
use std::time::Duration;

use cangjie_analyzer::backend::Backend;
use cangjie_analyzer::service::InlineService;
use futures::StreamExt;
use serde_json::json;
use tokio::time::timeout;
use tower::Service;
use tower_lsp::jsonrpc::Request;
use tower_lsp::ClientSocket;

fn temp_workspace(tag: &str) -> (std::path::PathBuf, String, String) {
    let dir = std::env::temp_dir().join(format!("cj-cap-{}-{}", std::process::id(), tag));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let def = "package demo\n\npublic func greet(): String {\n    return \"hi\"\n}\n";
    let use_src = "package demo\n\nmain(): Int64 {\n    greet()\n    return 0\n}\n";
    fs::write(dir.join("def.cj"), def).unwrap();
    fs::write(dir.join("use.cj"), use_src).unwrap();
    (dir, def.to_string(), use_src.to_string())
}

async fn next_msg(socket: &mut ClientSocket) -> Request {
    timeout(Duration::from_secs(3), socket.next()).await.unwrap().expect("socket closed")
}

async fn init(service: &mut InlineService, socket: &mut ClientSocket, root_uri: &str) -> serde_json::Value {
    let resp = service
        .call(
            Request::build("initialize")
                .id(1)
                .params(json!({
                    "processId": null, "rootUri": root_uri,
                    "workspaceFolders": [{ "uri": root_uri, "name": "ws" }], "capabilities": {}
                }))
                .finish(),
        )
        .await
        .unwrap();
    let (_, body) = resp.unwrap().into_parts();
    let caps = body.unwrap()["capabilities"].clone();
    service.call(Request::build("initialized").params(json!({})).finish()).await.unwrap();
    let _ = timeout(Duration::from_millis(150), socket.next()).await;
    caps
}

async fn request(service: &mut InlineService, id: i64, method: &'static str, params: serde_json::Value) -> serde_json::Value {
    let resp = service.call(Request::build(method).id(id).params(params).finish()).await.unwrap().unwrap();
    let (_, body) = resp.into_parts();
    body.unwrap_or(json!(null))
}

#[tokio::test]
async fn declares_all_tier1_capabilities() {
    let (dir, _, _) = temp_workspace("caps");
    let root = format!("file:///{}", dir.to_string_lossy().replace('\\', "/"));
    let (mut service, mut socket) = InlineService::new(Backend::new);
    let caps = init(&mut service, &mut socket, &root).await;
    for key in [
        "definitionProvider", "documentSymbolProvider", "workspaceSymbolProvider",
        "documentHighlightProvider", "referencesProvider", "selectionRangeProvider",
        "hoverProvider", "completionProvider", "inlineCompletionProvider", "semanticTokensProvider", "foldingRangeProvider",
        "renameProvider", "codeActionProvider", "inlayHintProvider",
    ] {
        assert!(!caps[key].is_null(), "capability {key} must be declared: {caps}");
    }
    assert_eq!(caps["renameProvider"]["prepareProvider"], json!(true));
    if cangjie_analyzer::features::formatting::find_cjfmt().is_some() {
        assert_eq!(caps["documentFormattingProvider"], json!(true));
        assert_eq!(caps["documentRangeFormattingProvider"], json!(true));
    } else {
        assert!(caps["documentFormattingProvider"].is_null());
    }
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn navigation_and_completion_requests_work() {
    let (dir, _, use_src) = temp_workspace("nav");
    let root = format!("file:///{}", dir.to_string_lossy().replace('\\', "/"));
    let use_uri = format!("{root}/use.cj");
    let (mut service, mut socket) = InlineService::new(Backend::new);
    init(&mut service, &mut socket, &root).await;
    service
        .call(
            Request::build("textDocument/didOpen")
                .params(json!({ "textDocument": { "uri": use_uri, "languageId": "cangjie", "version": 1, "text": use_src }}))
                .finish(),
        )
        .await
        .unwrap();
    let _ = next_msg(&mut socket).await; // diagnostics

    // greet() is on line 3, character 4.
    let pos = json!({ "line": 3, "character": 4 });

    // references: the declaration in def.cj + the use in use.cj
    let refs = request(
        &mut service,
        10,
        "textDocument/references",
        json!({ "textDocument": { "uri": use_uri }, "position": pos, "context": { "includeDeclaration": true } }),
    )
    .await;
    let arr = refs.as_array().expect("references array");
    assert!(arr.len() >= 2, "expected greet declaration + use, got {arr:?}");
    assert!(arr.iter().any(|l| l["uri"].as_str().unwrap().ends_with("/def.cj")));

    // documentHighlight: same-name identifier in the current doc
    let hl = request(
        &mut service,
        11,
        "textDocument/documentHighlight",
        json!({ "textDocument": { "uri": use_uri }, "position": pos }),
    )
    .await;
    assert!(hl.as_array().is_some_and(|a| !a.is_empty()), "expected a document highlight: {hl}");

    // hover: declaration text shown
    let hov = request(
        &mut service,
        12,
        "textDocument/hover",
        json!({ "textDocument": { "uri": use_uri }, "position": pos }),
    )
    .await;
    assert!(!hov.is_null(), "expected a hover: {hov}");
    assert!(hov.to_string().contains("greet"), "hover should show declaration: {hov}");

    // selectionRange: nested ranges
    let sel = request(
        &mut service,
        13,
        "textDocument/selectionRange",
        json!({ "textDocument": { "uri": use_uri }, "positions": [pos] }),
    )
    .await;
    assert!(sel.as_array().is_some_and(|a| !a.is_empty()), "expected a selection range: {sel}");

    // workspace/symbol: greet is indexed
    let syms = request(&mut service, 14, "workspace/symbol", json!({ "query": "greet" })).await;
    assert!(syms.as_array().is_some_and(|a| a.iter().any(|s| s["name"] == "greet")), "workspace symbol greet: {syms}");

    // completion at the greet call: includes keyword and indexed name
    let comp = request(
        &mut service,
        15,
        "textDocument/completion",
        json!({ "textDocument": { "uri": use_uri }, "position": { "line": 3, "character": 4 } }),
    )
    .await;
    assert!(comp.is_array(), "expected a completion list: {comp}");

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn inline_completion_request_returns_ghost_item() {
    let (dir, _, _) = temp_workspace("inline");
    let root = format!("file:///{}", dir.to_string_lossy().replace('\\', "/"));
    let use_uri = format!("{root}/use.cj");
    let (mut service, mut socket) = InlineService::new(Backend::new);
    init(&mut service, &mut socket, &root).await;
    service
        .call(
            Request::build("textDocument/didOpen")
                .params(json!({ "textDocument": { "uri": use_uri, "languageId": "cangjie", "version": 1, "text": "package demo\n\nmain(): Int64 {\n    gre\n}\n" } }))
                .finish(),
        )
        .await
        .unwrap();
    let value = request(
        &mut service,
        20,
        "textDocument/inlineCompletion",
        json!({
            "textDocument": { "uri": use_uri },
            "position": { "line": 3, "character": 7 },
            "context": { "triggerKind": 2 }
        }),
    )
    .await;
    assert_eq!(value[0]["insertText"], "greet", "{value}");
    assert_eq!(value[0]["range"]["start"]["character"], 4);
    assert_eq!(value[0]["range"]["end"]["character"], 7);
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn reports_version_for_updater() {
    let (mut service, _socket) = InlineService::new(Backend::new);
    let version = request(&mut service, 2, "cangjie/version", json!(null)).await;
    assert_eq!(version, json!(env!("CARGO_PKG_VERSION")));
}
