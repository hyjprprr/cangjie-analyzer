//! LSP backend: standard lifecycle plus the syntax-analysis features.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};
use tree_sitter::{Parser, Query};

use crate::document::{Document, Documents};
use crate::features::{
    code_actions, completion, definitions, dependency_roots, diagnostics, folding, formatting, inlay_hints,
    inline_completion, navigation, rename, semantic_tokens, symbols, unused_imports, workspace_symbols,
};

const HIGHLIGHTS: &str = include_str!("../queries/highlights.scm");
const OUTLINE: &str = include_str!("../queries/outline.scm");

struct IndexState {
    index: definitions::DefinitionIndex,
    /// Whether the workspace roots have been scanned (as opposed to live docs only).
    roots_built: bool,
}

#[derive(Clone)]
pub struct Backend {
    client: Client,
    docs: Documents,
    parser: Arc<Mutex<Parser>>,
    highlights: Arc<Query>,
    outline: Arc<Query>,
    /// Workspace root (widened to the enclosing multi-module project) and its declaration index.
    root: Arc<RwLock<Option<PathBuf>>>,
    index: Arc<RwLock<IndexState>>,
    /// The client supports dynamic `workspace/didChangeWatchedFiles` registration.
    watch_files: Arc<AtomicBool>,
    /// Optional Cangjie SDK formatter; absent means formatting is not advertised.
    cjfmt: Arc<Option<PathBuf>>,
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
            index: Arc::new(RwLock::new(IndexState {
                index: definitions::DefinitionIndex::default(),
                roots_built: false,
            })),
            watch_files: Arc::new(AtomicBool::new(false)),
            cjfmt: Arc::new(formatting::find_cjfmt()),
        }
    }

    /// Build the declaration index on first use, widening to the enclosing project.
    /// Live (possibly unsaved) open documents are overlaid on top of disk contents.
    fn ensure_index(&self) -> Option<definitions::DefinitionIndex> {
        if self.index.read().unwrap().roots_built {
            return Some(self.index.read().unwrap().index.clone());
        }
        let mut guard = self.index.write().unwrap();
        if guard.roots_built {
            return Some(guard.index.clone());
        }
        if let Some(root) = self.root.read().unwrap().clone() {
            let widened = definitions::widen_root(&root);
            // Project tree (path deps included) + cached git/registry deps outside it.
            let extra = dependency_roots::extra_roots(&widened);
            let mut roots = Vec::with_capacity(1 + extra.len());
            roots.push(widened);
            roots.extend(extra);
            let mut parser = self.parser.lock().unwrap();
            guard.index = definitions::DefinitionIndex::build_roots(&roots, &mut parser);
            for (uri, text) in self.docs.all_texts() {
                guard.index.insert_file(uri, &text, &mut parser);
            }
            guard.roots_built = true;
        }
        Some(guard.index.clone())
    }

    /// Replace one file's declarations with its current live buffer (or drop it if closed).
    fn update_index_from_doc(&self, uri: &Url) {
        self.ensure_index();
        let mut guard = self.index.write().unwrap();
        let mut parser = self.parser.lock().unwrap();
        if let Some(text) = self.docs.with(uri, |doc| doc.text.clone()) {
            guard.index.insert_file(uri.clone(), &text, &mut parser);
        } else {
            guard.index.remove_file(uri);
        }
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
        self.watch_files.store(
            params
                .capabilities
                .workspace
                .as_ref()
                .and_then(|w| w.did_change_watched_files.as_ref())
                .and_then(|d| d.dynamic_registration)
                .unwrap_or(false),
            Ordering::Relaxed,
        );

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
                inlay_hint_provider: Some(OneOf::Left(true)),
                document_formatting_provider: self.cjfmt.as_deref().map(|_| OneOf::Left(true)),
                document_range_formatting_provider: self.cjfmt.as_deref().map(|_| OneOf::Left(true)),
                code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
                    code_action_kinds: Some(vec![CodeActionKind::QUICKFIX]),
                    ..Default::default()
                })),
                rename_provider: Some(OneOf::Right(RenameOptions {
                    prepare_provider: Some(true),
                    work_done_progress_options: Default::default(),
                })),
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
        if !self.watch_files.load(Ordering::Relaxed) {
            return;
        }
        // Keep the declaration index in sync with files created/edited/deleted outside the editor
        // and with cjpm.toml dependency changes. Do not block `initialized` on the client reply.
        let options = DidChangeWatchedFilesRegistrationOptions {
            watchers: vec![
                FileSystemWatcher {
                    glob_pattern: GlobPattern::String("**/*.cj".into()),
                    kind: None,
                },
                FileSystemWatcher {
                    glob_pattern: GlobPattern::String("**/cjpm.toml".into()),
                    kind: None,
                },
            ],
        };
        let registration = Registration {
            id: "cangjie-watched-files".into(),
            method: "workspace/didChangeWatchedFiles".into(),
            register_options: Some(serde_json::to_value(options).unwrap()),
        };
        let client = self.client.clone();
        tokio::spawn(async move {
            let _ = client.register_capability(vec![registration]).await;
        });
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let doc_params = params.text_document;
        let uri = doc_params.uri;
        let doc = Document::new(uri.clone(), doc_params.version, doc_params.text, &mut self.parser.lock().unwrap());
        self.docs.insert(doc);
        self.publish(uri.clone()).await;
        self.update_index_from_doc(&uri);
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
        self.publish(uri.clone()).await;
        self.update_index_from_doc(&uri);
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        let uri = params.text_document.uri;
        if let Some(text) = params.text {
            self.docs.with_mut(&uri, |doc| {
                doc.text = text;
                doc.starts = crate::util::line_starts(&doc.text);
                doc.tree = self.parser.lock().unwrap().parse(&doc.text, None).expect("tree-sitter parse must succeed");
            });
        }
        self.update_index_from_doc(&uri);
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        // Reload the on-disk version so unsaved edits do not leak into navigation after close,
        // while still publishing diagnostics (the IDE draws project-tree errors from the last
        // publishDiagnostics; clearing them here would hide an unfixed error).
        let uri = params.text_document.uri;
        if let Ok(path) = uri.to_file_path() {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let doc = Document::new(uri.clone(), 0, text, &mut self.parser.lock().unwrap());
                self.docs.insert(doc);
                self.publish(uri.clone()).await;
            }
        }
        self.update_index_from_doc(&uri);
    }

    async fn did_change_watched_files(&self, params: DidChangeWatchedFilesParams) {
        let mut rebuild_roots = false;
        for event in params.changes {
            let Ok(path) = event.uri.to_file_path() else { continue };
            if path.file_name().and_then(|n| n.to_str()) == Some("cjpm.toml") {
                rebuild_roots = true;
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("cj") {
                continue;
            }
            if event.typ == FileChangeType::DELETED {
                self.index.write().unwrap().index.remove_file(&event.uri);
                continue;
            }
            // Open documents take precedence over disk contents.
            let text = self
                .docs
                .with(&event.uri, |d| d.text.clone())
                .or_else(|| std::fs::read_to_string(&path).ok());
            if let Some(text) = text {
                let mut guard = self.index.write().unwrap();
                let mut parser = self.parser.lock().unwrap();
                guard.index.insert_file(event.uri.clone(), &text, &mut parser);
            }
        }
        if rebuild_roots {
            self.index.write().unwrap().roots_built = false;
            self.ensure_index();
        }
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

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        let Some(cjfmt) = self.cjfmt.as_deref() else { return Ok(None) };
        Ok(self.docs.with(&params.text_document.uri, |doc| formatting::format_document(doc, cjfmt, None)).flatten())
    }

    async fn range_formatting(&self, params: DocumentRangeFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        let Some(cjfmt) = self.cjfmt.as_deref() else { return Ok(None) };
        let Some(lines) = formatting::selection_lines(params.range) else { return Ok(None) };
        Ok(self
            .docs
            .with(&params.text_document.uri, |doc| formatting::format_document(doc, cjfmt, Some(lines)))
            .flatten())
    }

    async fn prepare_rename(&self, params: TextDocumentPositionParams) -> Result<Option<PrepareRenameResponse>> {
        Ok(self
            .docs
            .with(&params.text_document.uri, |doc| rename::prepare(doc, params.position))
            .flatten()
            .map(|p| PrepareRenameResponse::RangeWithPlaceholder {
                range: p.range,
                placeholder: p.placeholder,
            }))
    }

    async fn rename(&self, params: RenameParams) -> Result<Option<WorkspaceEdit>> {
        Ok(self
            .docs
            .with(&params.text_document_position.text_document.uri, |doc| {
                rename::rename(doc, params.text_document_position.position, &params.new_name)
            })
            .flatten())
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        let actions = self
            .docs
            .with(&params.text_document.uri, |doc| code_actions::compute(doc, &params))
            .unwrap_or_default();
        Ok(Some(actions.into_iter().map(CodeActionOrCommand::CodeAction).collect()))
    }

    async fn inlay_hint(&self, params: InlayHintParams) -> Result<Option<Vec<InlayHint>>> {
        let index = self.ensure_index();
        Ok(self
            .docs
            .with(&params.text_document.uri, |doc| inlay_hints::compute(doc, Some(params.range), index.as_ref())))
    }
}
