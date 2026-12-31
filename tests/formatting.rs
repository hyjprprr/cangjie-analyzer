//! Optional `cjfmt` formatting: capability follows tool availability, and
//! formatting returns a TextEdit that turns messy Cangjie into canonical style.

use std::time::Duration;

use cangjie_analyzer::backend::Backend;
use cangjie_analyzer::features::formatting;
use cangjie_analyzer::service::InlineService;
use futures::StreamExt;
use serde_json::json;
use tokio::time::timeout;
use tower::Service;
use tower_lsp::jsonrpc::Request;

#[tokio::test]
async fn formatting_uses_cjfmt_when_available() {
    let Some(cjfmt) = formatting::find_cjfmt() else {
        // Without an SDK the analyzer must not advertise formatting.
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
        assert!(body.unwrap()["capabilities"]["documentFormattingProvider"].is_null());
        let _ = timeout(Duration::from_millis(100), socket.next()).await;
        return;
    };
    assert!(cjfmt.is_file());

    let uri = "file:///format_demo.cj";
    let messy = "package demo\nfunc   foo( a:Int64 ):Int64{\nreturn a+1\n}\n";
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
    assert_eq!(body.unwrap()["capabilities"]["documentFormattingProvider"], json!(true));
    service.call(Request::build("initialized").params(json!({})).finish()).await.unwrap();
    let _ = timeout(Duration::from_millis(100), socket.next()).await;

    service
        .call(
            Request::build("textDocument/didOpen")
                .params(json!({ "textDocument": { "uri": uri, "languageId": "cangjie", "version": 1, "text": messy } }))
                .finish(),
        )
        .await
        .unwrap();
    let _ = timeout(Duration::from_millis(100), socket.next()).await;

    let resp = service
        .call(
            Request::build("textDocument/formatting")
                .id(2)
                .params(json!({ "textDocument": { "uri": uri }, "options": { "tabSize": 4, "insertSpaces": true } }))
                .finish(),
        )
        .await
        .unwrap()
        .unwrap();
    let (_, body) = resp.into_parts();
    let edits = body.unwrap();
    let formatted = edits[0]["newText"].as_str().expect("formatting edit");
    assert!(formatted.contains("func foo(a: Int64): Int64 {"), "got: {formatted}");
    assert!(formatted.contains("    return a + 1"), "got: {formatted}");
}
