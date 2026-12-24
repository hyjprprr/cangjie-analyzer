//! LSP backend: standard lifecycle plus the syntax-analysis features.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};
use tree_sitter::{Parser, Query};

use crate::document::{Document, Documents};
use crate::features::{
    completion, definitions, dependency_roots, diagnostics, folding, inline_completion, navigation, semantic_tokens,
    symbols, unused_imports, workspace_symbols,
};

const HIGHLIGHTS: &str = include_str!("../queries/highlights.scm");
const OUTLINE: &str = include_str!("../queries/outline.scm");

#[derive(Clone)]
pub struct Backend {
    client: Client,
    docs: Documents,
    parser: Arc<Mutex<Parser>>,
    highlights: Arc<Query>,
    outline: Arc<Query>,
    /// Workspace root (widened to the enclosing multi-module project) and its declaration index.
    root: Arc<RwLock<Option<PathBuf>>>,
    index: Arc<RwLock<Option<definitions::DefinitionIndex>>>,
}

impl Backend {
    pub fn new(client: Client) -> Self {
        let mut parser = Parser::new();
        let language = crate::cangjie_language();
        parser.set_language(&language).expect("load cangjie grammar");
        let highlights = Query::new(&language, HIGHLIGHTS).expect("invalid highlights.scm");
        let outline = Query::new(&language, OUTLINE).expect("invalid outline.scm");
        Self {
            client,
            docs: Documents::new(),
            parser: Arc::new(Mutex::new(parser)),
            highlights: Arc::new(highlights),
            outline: Arc::new(outline),
            root: Arc::new(RwLock::new(None)),
            index: Arc::new(RwLock::new(None)),
        }
    }

    /// Build the declaration index on first use, widening to the enclosing project.
    fn ensure_index(&self) -> Option<definitions::DefinitionIndex> {
        if let Some(index) = self.index.read().unwrap().as_ref() {
            return Some(index.clone());
        }
        let root = self.root.read().unwrap().clone()?;
        let widened = definitions::widen_root(&root);
        // Project tree (path deps included) + cached git/registry deps outside it.
        let extra = dependency_roots::extra_roots(&widened);
        let mut roots = Vec::with_capacity(1 + extra.len());
        roots.push(widened);
        roots.extend(extra);
        let index = definitions::DefinitionIndex::build_roots(&roots);
        *self.index.write().unwrap() = Some(index.clone());
        Some(index)
    }

    /// Handler for LSP 3.18 `textDocument/inlineCompletion`, routed by the
    /// service wrapper in `main.rs` (tower-lsp 0.20 has no generated method).
    pub async fn inline_completion(&self, params: serde_json::Value) -> serde_json::Value {
        let Some(uri) = params
            .pointer("/textDocument/uri")
            .and_then(|v| v.as_str())
            .and_then(|s| Url::parse(s).ok())
        else {
            return serde_json::Value::Null;
        };
        let Some((line, character)) = params
            .pointer("/position/line")
            .and_then(|v| v.as_u64())
            .zip(params.pointer("/position/character").and_then(|v| v.as_u64()))
        else {
            return serde_json::Value::Null;
        };
        let invoked = params.pointer("/context/triggerKind").and_then(|v| v.as_u64()) == Some(1);
        let limit = if invoked { 3 } else { 1 };
        let index = self.ensure_index();
        let items = self
            .docs
            .with(&uri, |doc| {
                inline_completion::suggest(doc, Position::new(line as u32, character as u32), index.as_ref(), limit)
            })
            .flatten();
        serde_json::to_value(items.unwrap_or_default()).unwrap_or(serde_json::Value::Null)
    }

    async fn publish(&self, uri: Url) {
        let diags = self
            .docs
            .with(&uri, |doc| {
                let mut all = diagnostics::compute(doc);
                all.extend(unused_imports::compute(doc));
                all
            })
            .unwrap_or_default();
        self.client.publish_diagnostics(uri, diags, None).await;
    }
}

#[tower_lsp::async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        // Remember the workspace root for the declaration index. Prefer rootUri, fall back
        // to the first workspace folder.
        let root = params
            .root_uri
            .as_ref()
            .and_then(|u| u.to_file_path().ok())
            .or_else(|| {
                params
                    .workspace_folders
                    .as_ref()
                    .and_then(|f| f.first())
                    .and_then(|f| f.uri.to_file_path().ok())
            });
        *self.root.write().unwrap() = root;

        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::INCREMENTAL)),
                definition_provider: Some(OneOf::Left(true)),
                document_symbol_provider: Some(OneOf::Left(true)),
                workspace_symbol_provider: Some(OneOf::Left(true)),
                document_highlight_provider: Some(OneOf::Left(true)),
                references_provider: Some(OneOf::Left(true)),
                selection_range_provider: Some(SelectionRangeProviderCapability::Simple(true)),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some(vec![".".into()]),
                    ..Default::default()
                }),
                semantic_tokens_provider: Some(SemanticTokensServerCapabilities::SemanticTokensOptions(
                    SemanticTokensOptions {
                        work_done_progress_options: Default::default(),
                        legend: SemanticTokensLegend {
                            token_types: semantic_tokens::TOKEN_TYPES.to_vec(),
                            token_modifiers: semantic_tokens::TOKEN_MODIFIERS.to_vec(),
                        },
                        range: Some(false),
                        full: Some(SemanticTokensFullOptions::Bool(true)),
                    },
                )),
                folding_range_provider: Some(FoldingRangeProviderCapability::Simple(true)),
                ..Default::default()
            },
            server_info: Some(ServerInfo {
                name: "cangjie-analyzer".into(),
                version: Some(env!("CARGO_PKG_VERSION").into()),
            }),
        })
    }

    async fn initialized(&self, _params: InitializedParams) {
        self.client.log_message(MessageType::INFO, "cangjie-analyzer initialized").await;
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let doc_params = params.text_document;
        let uri = doc_params.uri;
        let doc = Document::new(uri.clone(), doc_params.version, doc_params.text, &mut self.parser.lock().unwrap());
        self.docs.insert(doc);
        self.publish(uri).await;
    }

    async fn did_change(&self, mut params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        let version = params.text_document.version;
        {
            let mut parser = self.parser.lock().unwrap();
            self.docs.with_mut(&uri, |doc| {
                for change in params.content_changes.drain(..) {
                    doc.apply_change(&change, &mut parser);
                }
                doc.version = version;
            });
        }
        self.publish(uri).await;
    }

    async fn did_close(&self, _params: DidCloseTextDocumentParams) {
        // Keep the document and, above all, its last published diagnostics. The IDE draws the
        // project-tree error wavy line from the last publishDiagnostics; clearing them here would
        // hide the error for a file that is still unfixed. A later did_open re-parses the (possibly
        // fixed) file and publishes again, so fixing the file still clears the error.
    }

    async fn goto_definition(&self, params: GotoDefinitionParams) -> Result<Option<GotoDefinitionResponse>> {
        let uri = params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;
        // Resolve from the live document first (unsaved edits), then the workspace index.
        let (name, local) = self
            .docs
            .with(&uri, |d| {
                let name = definitions::identifier_at(d, pos);
                let local = name.as_ref().map(|n| definitions::locations_in(d, n)).unwrap_or_default();
                (name, local)
            })
            .unwrap_or((None, Vec::new()));
        let Some(name) = name else { return Ok(None) };
        let mut locations = local;
        if let Some(index) = self.ensure_index() {
            for loc in index.locations(&name, Some(&uri)) {
                if !locations.iter().any(|l| l.uri == loc.uri && l.range == loc.range) {
                    locations.push(loc);
                }
            }
        }
        if locations.is_empty() {
            return Ok(None);
        }
        Ok(Some(GotoDefinitionResponse::Array(locations)))
    }

    async fn document_highlight(&self, params: DocumentHighlightParams) -> Result<Option<Vec<DocumentHighlight>>> {
        let p = params.text_document_position_params;
        Ok(self.docs.with(&p.text_document.uri, |doc| navigation::document_highlight(doc, p.position)).flatten())
    }

    async fn references(&self, params: ReferenceParams) -> Result<Option<Vec<Location>>> {
        let p = params.text_document_position;
        let index = self.ensure_index();
        Ok(self
            .docs
            .with(&p.text_document.uri, |doc| navigation::references(doc, p.position, index.as_ref()))
            .flatten())
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let p = params.text_document_position_params;
        let index = self.ensure_index();
        Ok(self
            .docs
            .with(&p.text_document.uri, |doc| navigation::hover(doc, p.position, index.as_ref()))
            .flatten())
    }

    async fn selection_range(&self, params: SelectionRangeParams) -> Result<Option<Vec<SelectionRange>>> {
        let uri = params.text_document.uri;
        let mut out = Vec::new();
        for pos in &params.positions {
            if let Some(range) = self.docs.with(&uri, |doc| navigation::selection_range(doc, *pos)).flatten() {
                out.push(range);
            }
        }
        Ok(if out.is_empty() { None } else { Some(out) })
    }

    async fn symbol(&self, params: WorkspaceSymbolParams) -> Result<Option<Vec<SymbolInformation>>> {
        let Some(index) = self.ensure_index() else { return Ok(None) };
        Ok(Some(workspace_symbols::search(&index, &params.query)))
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let p = params.text_document_position;
        let index = self.ensure_index();
        Ok(self
            .docs
            .with(&p.text_document.uri, |doc| completion::complete(doc, p.position, index.as_ref()))
            .flatten())
    }

    async fn document_symbol(&self, params: DocumentSymbolParams) -> Result<Option<DocumentSymbolResponse>> {
        Ok(self
            .docs
            .with(&params.text_document.uri, |doc| symbols::compute(doc, &self.outline))
            .map(DocumentSymbolResponse::Nested))
    }

    async fn semantic_tokens_full(&self, params: SemanticTokensParams) -> Result<Option<SemanticTokensResult>> {
        Ok(self
            .docs
            .with(&params.text_document.uri, |doc| {
                semantic_tokens::compute(doc, &self.highlights, &self.outline)
            })
            .map(|data| SemanticTokensResult::Tokens(SemanticTokens { result_id: None, data })))
    }

    async fn folding_range(&self, params: FoldingRangeParams) -> Result<Option<Vec<FoldingRange>>> {
        Ok(self.docs.with(&params.text_document.uri, folding::compute))
    }
}
