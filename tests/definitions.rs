//! Go-to-definition regression test: a symbol used in one file resolves to its
//! declaration in another file of the same workspace.

use std::fs;
use std::time::Duration;

use cangjie_analyzer::backend::Backend;
use futures::StreamExt;
use serde_json::json;
use tokio::time::timeout;
use tower::Service;
use tower_lsp::jsonrpc::Request;
use tower_lsp::{ClientSocket, LspService};

fn temp_workspace() -> (std::path::PathBuf, String, String) {
    let dir = std::env::temp_dir().join(format!("cj-def-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let def_src = "package demo\n\npublic func greet(): String {\n    return \"hi\"\n}\n";
    let use_src = "package demo\n\nmain(): Int64 {\n    println(greet())\n    return 0\n}\n";
    let def_path = dir.join("def.cj");
    let use_path = dir.join("use.cj");
    fs::write(&def_path, def_src).unwrap();
    fs::write(&use_path, use_src).unwrap();
    (dir, def_src.to_string(), use_src.to_string())
}

async fn next_msg(socket: &mut ClientSocket) -> Request {
    timeout(Duration::from_secs(3), socket.next())
        .await
        .expect("timed out waiting for a message")
        .expect("socket closed")
}

async fn init(service: &mut LspService<Backend>, socket: &mut ClientSocket, root_uri: &str) {
    let resp = service
        .call(
            Request::build("initialize")
                .id(1)
                .params(json!({
                    "processId": null,
                    "rootUri": root_uri,
                    "workspaceFolders": [{ "uri": root_uri, "name": "ws" }],
                    "capabilities": {}
                }))
                .finish(),
        )
        .await
        .unwrap();
    assert!(resp.is_some(), "expected an initialize response");
    let (_, body) = resp.unwrap().into_parts();
    let caps = body.unwrap()["capabilities"]["definitionProvider"].clone();
    assert_eq!(caps, json!(true), "definitionProvider must be declared");
    service
        .call(Request::build("initialized").params(json!({})).finish())
        .await
        .unwrap();
    let _ = timeout(Duration::from_millis(200), socket.next()).await;
}

#[tokio::test]
async fn definition_resolves_cross_file_symbol() {
    let (dir, _def_src, use_src) = temp_workspace();
    let root_uri = format!("file:///{}", dir.to_string_lossy().replace('\\', "/"));
    let use_uri = format!("{}/use.cj", root_uri);

    let (mut service, mut socket) = LspService::new(Backend::new);
    init(&mut service, &mut socket, &root_uri).await;

    service
        .call(
            Request::build("textDocument/didOpen")
                .params(json!({ "textDocument": {
                    "uri": use_uri, "languageId": "cangjie", "version": 1, "text": use_src
                }}))
                .finish(),
        )
        .await
        .unwrap();
    let _ = next_msg(&mut socket).await; // diagnostics

    // `greet()` sits on line 3, character 16 in use_src.
    let resp = service
        .call(
            Request::build("textDocument/definition")
                .id(2)
                .params(json!({ "textDocument": { "uri": use_uri },
                    "position": { "line": 3, "character": 16 } }))
                .finish(),
        )
        .await
        .unwrap()
        .unwrap();
    let (_, body) = resp.into_parts();
    let result = body.unwrap();
    assert!(result.is_array(), "expected an array of locations, got {result}");
    let locs = result.as_array().unwrap();
    assert!(!locs.is_empty(), "expected at least one definition for greet");
    assert!(
        locs[0]["uri"].as_str().unwrap().ends_with("/def.cj"),
        "definition should point at def.cj, got {}",
        locs[0]["uri"]
    );

    let _ = fs::remove_dir_all(&dir);
}
