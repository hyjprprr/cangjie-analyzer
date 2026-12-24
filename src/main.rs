use tower_lsp::Server;

use cangjie_analyzer::backend::Backend;
use cangjie_analyzer::service::InlineService;

#[tokio::main]
async fn main() {
    // Logs must never corrupt the LSP JSON-RPC stream on stdout.
    tracing_subscriber::fmt().with_writer(std::io::stderr).with_ansi(false).init();

    let (service, socket) = InlineService::new(Backend::new);
    Server::new(tokio::io::stdin(), tokio::io::stdout(), socket).serve(service).await;
}
