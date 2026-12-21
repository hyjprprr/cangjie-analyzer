//! Lifecycle regression tests: a file with a syntax error must keep its published
//! diagnostics after it is closed, so the IDE's project-tree error wavy line stays.

use std::time::Duration;

use cangjie_analyzer::backend::Backend;
use futures::StreamExt;
use serde_json::json;
use tokio::time::timeout;
use tower::Service;
use tower_lsp::jsonrpc::Request;
use tower_lsp::{ClientSocket, LspService};

/// The file the diagnostics stay attached to across the test.
const URI: &str = "file:///unfinished.cj";

/// Source with a syntax error (an incomplete `let`), reused from analysis.rs.
const BROKEN: &str = "main() {\n    let x = \n}\n";

fn open_params(text: &str) -> serde_json::Value {
    json!({
        "textDocument": { "uri": URI, "languageId": "cangjie", "version": 1, "text": text }
    })
}

fn close_params() -> serde_json::Value {
    json!({ "textDocument": { "uri": URI } })
}

async fn next_msg(socket: &mut ClientSocket) -> Request {
    timeout(Duration::from_secs(2), socket.next())
        .await
        .expect("timed out waiting for a server->client message")
        .expect("client socket closed")
}

fn diagnostics_of(req: &Request) -> Vec<serde_json::Value> {
    assert_eq!(req.method(), "textDocument/publishDiagnostics");
    req.params().unwrap()["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .clone()
}

/// tower-lsp only emits server->client notifications once the server is initialized.
async fn init(service: &mut LspService<Backend>, socket: &mut ClientSocket) {
    let resp = service
        .call(
            Request::build("initialize")
                .id(1)
                .params(json!({ "processId": null, "rootUri": null, "capabilities": {} }))
                .finish(),
        )
        .await
        .expect("initialize call failed");
    assert!(resp.is_some(), "expected an initialize response");
    service
        .call(Request::build("initialized").params(json!({})).finish())
        .await
        .expect("initialized call failed");
    // The initialized handler emits a logMessage; drain it so the next message is diagnostics.
    let _ = timeout(Duration::from_millis(200), socket.next()).await;
}

#[tokio::test]
async fn close_does_not_clear_error_diagnostics() {
    let (mut service, mut socket) = LspService::new(Backend::new);
    init(&mut service, &mut socket).await;

    // Opening a broken file publishes a syntax error.
    service
        .call(Request::build("textDocument/didOpen").params(open_params(BROKEN)).finish())
        .await
        .expect("didOpen call failed");
    let published = diagnostics_of(&next_msg(&mut socket).await);
    assert!(!published.is_empty(), "expected a syntax error diagnostic on open");

    // Closing the file must NOT publish an empty list: clearing it would drop the
    // error from the IDE's caches and remove the project-tree wavy line.
    service
        .call(Request::build("textDocument/didClose").params(close_params()).finish())
        .await
        .expect("didClose call failed");
    let after_close = timeout(Duration::from_millis(300), socket.next()).await;
    assert!(
        after_close.is_err(),
        "didClose must not publish diagnostics; got {:?}",
        after_close.ok()
    );
}

#[tokio::test]
async fn reopening_a_fixed_file_clears_the_error() {
    let (mut service, mut socket) = LspService::new(Backend::new);
    init(&mut service, &mut socket).await;

    service
        .call(Request::build("textDocument/didOpen").params(open_params(BROKEN)).finish())
        .await
        .unwrap();
    assert!(!diagnostics_of(&next_msg(&mut socket).await).is_empty());

    service
        .call(Request::build("textDocument/didClose").params(close_params()).finish())
        .await
        .unwrap();

    // Reopening the (now fixed) file re-parses from the given text and publishes an
    // empty list, which clears the error once the file is actually corrected.
    service
        .call(
            Request::build("textDocument/didOpen")
                .params(open_params("main() {\n    println(\"ok\")\n}\n"))
                .finish(),
        )
        .await
        .unwrap();
    assert!(diagnostics_of(&next_msg(&mut socket).await).is_empty());
}
