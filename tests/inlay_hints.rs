//! Syntax-based inlay hints: inferred variable types and parameter names.

use std::time::Duration;

use cangjie_analyzer::backend::Backend;
use cangjie_analyzer::service::InlineService;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::time::timeout;
use tower::Service;
use tower_lsp::jsonrpc::Request;

const SRC: &str = "\
package demo

func makeNum(): Int64 {
    return 1
}

func add(a: Int64, b: Int64): Int64 {
    let n = 42
    let f = 1.5
    let s = \"hi\"
    let ok = true
    let arr = [1, 2]
    let annotated: Int64 = 7
    let fromFn = makeNum()
    return add(n, 2)
}
";

async fn setup() -> (InlineService, tower_lsp::ClientSocket, String) {
    let uri = "file:///inlay_demo.cj".to_string();
    let (mut service, mut socket) = InlineService::new(Backend::new);
    let resp = service
        .call(
            Request::build("initialize")
                .id(1)
                .params(json!({ "processId": null, "rootUri": null, "capabilities": {} }))
                .finish(),
        )
        .await
        .unwrap()
        .unwrap();
    let (_, body) = resp.into_parts();
    assert_eq!(body.unwrap()["capabilities"]["inlayHintProvider"], json!(true));
    service.call(Request::build("initialized").params(json!({})).finish()).await.unwrap();
    while timeout(Duration::from_millis(50), socket.next()).await.is_ok() {}
    service
        .call(
            Request::build("textDocument/didOpen")
                .params(json!({ "textDocument": { "uri": uri, "languageId": "cangjie", "version": 1, "text": SRC } }))
                .finish(),
        )
        .await
        .unwrap();
    while timeout(Duration::from_millis(50), socket.next()).await.is_ok() {}
    (service, socket, uri)
}

async fn request(service: &mut InlineService, id: i64, method: &'static str, params: Value) -> Value {
    let resp = service.call(Request::build(method).id(id).params(params).finish()).await.unwrap().unwrap();
    let (_, body) = resp.into_parts();
    body.unwrap_or(json!(null))
}

#[tokio::test]
async fn type_and_parameter_hints() {
    let (mut service, mut socket, uri) = setup().await;
    let hints = request(
        &mut service,
        10,
        "textDocument/inlayHint",
        json!({
            "textDocument": { "uri": uri },
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 100, "character": 0 } }
        }),
    )
    .await;
    let hints = hints.as_array().expect("inlay hints");
    let summary: Vec<(u64, &str, u64)> = hints
        .iter()
        .map(|h| {
            (
                h["position"]["line"].as_u64().unwrap(),
                h["label"].as_str().unwrap(),
                h["kind"].as_u64().unwrap(),
            )
        })
        .collect();
    assert!(summary.contains(&(7, ": Int64", 1)), "{summary:?}");
    assert!(summary.contains(&(8, ": Float64", 1)), "{summary:?}");
    assert!(summary.contains(&(9, ": String", 1)), "{summary:?}");
    assert!(summary.contains(&(10, ": Bool", 1)), "{summary:?}");
    assert!(summary.contains(&(11, ": Array<Int64>", 1)), "{summary:?}");
    assert!(summary.contains(&(13, ": Int64", 1)), "{summary:?}");
    assert!(!hints.iter().any(|h| h["position"]["line"] == 12), "annotated declaration needs no hint: {summary:?}");
    assert!(summary.contains(&(14, "a: ", 2)), "{summary:?}");
    assert!(summary.contains(&(14, "b: ", 2)), "{summary:?}");

    // Visible-range filtering.
    let visible = request(
        &mut service,
        11,
        "textDocument/inlayHint",
        json!({
            "textDocument": { "uri": uri },
            "range": { "start": { "line": 7, "character": 0 }, "end": { "line": 8, "character": 20 } }
        }),
    )
    .await;
    assert_eq!(visible.as_array().map(Vec::len), Some(2), "{visible:?}");

    let _ = timeout(Duration::from_millis(50), socket.next()).await;
}
