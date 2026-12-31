//! Service wrapper adding LSP 3.18 `textDocument/inlineCompletion`, which
//! tower-lsp 0.20 (lsp-types 0.94) has no generated method or capability for.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use tower::Service;
use tower_lsp::jsonrpc::{Request, Response};
use tower_lsp::{ExitedError, LspService};

use crate::backend::Backend;

pub struct InlineService {
    inner: LspService<Backend>,
    backend: Backend,
}

impl InlineService {
    pub fn new(init: impl FnOnce(tower_lsp::Client) -> Backend) -> (Self, tower_lsp::ClientSocket) {
        let mut slot = None;
        let (inner, socket) = LspService::build(|client| {
            let backend = init(client);
            slot = Some(backend.clone());
            backend
        })
        .finish();
        (Self { inner, backend: slot.expect("backend initialized") }, socket)
    }
}

impl Service<Request> for InlineService {
    type Response = Option<Response>;
    type Error = ExitedError;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: Request) -> Self::Future {
        let (method, id, params) = req.into_parts();
        if method == "cangjie/version" {
            let version = serde_json::Value::String(env!("CARGO_PKG_VERSION").into());
            return Box::pin(async move { Ok(id.map(|id| Response::from_parts(id, Ok(version)))) });
        }
        if method == "cangjie/stop" {
            // Let the response flush before exiting; the updater replaces the
            // binary as soon as the process releases its file handle.
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(80));
                std::process::exit(0);
            });
            return Box::pin(async move { Ok(id.map(|id| Response::from_parts(id, Ok(serde_json::Value::Null)))) });
        }
        if method == "textDocument/inlineCompletion" {
            let backend = self.backend.clone();
            return Box::pin(async move {
                let value = backend.inline_completion(params.unwrap_or_default()).await;
                Ok(id.map(|id| Response::from_parts(id, Ok(value))))
            });
        }
        let initialize = method == "initialize";
        let mut builder = Request::build(method);
        if let Some(id) = &id {
            builder = builder.id(id.clone());
        }
        if let Some(params) = params {
            builder = builder.params(params);
        }
        let fut = self.inner.call(builder.finish());
        Box::pin(async move {
            let response = fut.await?;
            if initialize {
                if let Some(resp) = response {
                    let (id, body) = resp.into_parts();
                    if let Ok(mut value) = body {
                        if let Some(caps) = value.get_mut("capabilities").and_then(|c| c.as_object_mut()) {
                            caps.insert("inlineCompletionProvider".into(), serde_json::json!(true));
                        }
                        return Ok(Some(Response::from_parts(id, Ok(value))));
                    }
                    return Ok(Some(Response::from_parts(id, body)));
                }
            }
            Ok(response)
        })
    }
}
