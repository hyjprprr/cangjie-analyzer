//! Go-to-definition into a cached git dependency that is NOT part of the project tree.
//! Simulates the cjpm layout: a project with its own cjpm.toml, and a `~/.cjpm/git/<name>/<hash>`
//! cache dir with a `src-dir` holding the dependency source.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use cangjie_analyzer::backend::Backend;
use cangjie_analyzer::features::{definitions, dependency_roots};
use futures::StreamExt;
use serde_json::json;
use tokio::time::timeout;
use tower::Service;
use tower_lsp::jsonrpc::Request;
use tower_lsp::{ClientSocket, LspService};

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn setup(tag: &str) -> (PathBuf, PathBuf, PathBuf, String, String) {
    let base = std::env::temp_dir().join(format!("cj-depjump-{}-{}", std::process::id(), tag));
    let _ = fs::remove_dir_all(&base);

    // Project: one module, imports `cached_lib` (a git dep not in the project tree).
    let project = base.join("project");
    write(
        &project.join("cjpm.toml"),
        "[package]\nname = \"myapp\"\nsrc-dir = \"src\"\n",
    );
    let use_src = "package myapp\n\nmain(): Int64 {\n    externalFn()\n    return 0\n}\n";
    write(&project.join("src/main.cj"), use_src);

    // Cache: HOME/.cjpm/git/<name>/<hash>. Package name `cached_lib` is NOT in the project.
    let home = base.join("home");
    let cache = home.join(".cjpm/git");
    let cached = cache.join("cached_lib/abc123");
    write(
        &cached.join("cjpm.toml"),
        "[package]\nname = \"cached_lib\"\nsrc-dir = \"src\"\n",
    );
    let def_src = "package cached_lib\n\npublic func externalFn(): Unit {}\n";
    write(&cached.join("src/lib.cj"), def_src);

    (base, project, cache, use_src.to_string(), def_src.to_string())
}

async fn next_msg(socket: &mut ClientSocket) -> Request {
    timeout(Duration::from_secs(3), socket.next()).await.unwrap().expect("socket closed")
}

async fn request(service: &mut LspService<Backend>, id: i64, method: &'static str, params: serde_json::Value) -> serde_json::Value {
    let resp = service.call(Request::build(method).id(id).params(params).finish()).await.unwrap().unwrap();
    let (_, body) = resp.into_parts();
    body.unwrap_or(json!(null))
}

#[test]
fn cache_roots_exclude_project_packages_and_include_missing_ones() {
    let (base, project, cache, _, _) = setup("dedup");
    // Without a `cached_lib` package in the project, the cache root must be added.
    let roots = dependency_roots::extra_roots_from(&project, std::slice::from_ref(&cache));
    assert_eq!(roots.len(), 1, "expected one cache root: {roots:?}");
    assert!(roots[0].to_string_lossy().contains("cached_lib"));

    // Now add a project module declaring the same package name; the cache copy must be dropped.
    let sibling = project.join("other");
    write(
        &sibling.join("cjpm.toml"),
        "[package]\nname = \"cached_lib\"\nsrc-dir = \"src\"\n",
    );
    write(&sibling.join("src/local.cj"), "package cached_lib\n");
    let roots_after = dependency_roots::extra_roots_from(&project, std::slice::from_ref(&cache));
    assert!(roots_after.is_empty(), "cache copy must be deduped against project package: {roots_after:?}");
    let _ = fs::remove_dir_all(&base);
}

#[tokio::test]
async fn definition_jumps_into_cached_dependency() {
    let (base, project, cache, use_src, _) = setup("e2e");
    let root_uri = format!("file:///{}", project.to_string_lossy().replace('\\', "/"));
    let use_uri = format!("{root_uri}/src/main.cj");

    // Build the index directly with project + cache roots (what ensure_index does).
    let widened = definitions::widen_root(&project);
    let extra = dependency_roots::extra_roots_from(&widened, std::slice::from_ref(&cache));
    assert_eq!(extra.len(), 1);
    let mut roots = vec![widened];
    roots.extend(extra);
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&cangjie_analyzer::cangjie_language()).unwrap();
    let index = definitions::DefinitionIndex::build_roots(&roots, &mut parser);
    let locs = index.locations("externalFn", None);
    assert_eq!(locs.len(), 1, "expected one declaration in cache: {locs:?}");
    assert!(locs[0].uri.as_str().contains("cached_lib"));

    // End-to-end via LSP: set USERPROFILE so the backend's cjpm_home() finds our cache.
    // Note: env is process-global; this test restores it at the end.
    let prev = std::env::var_os("USERPROFILE");
    let home = base.join("home");
    std::env::set_var("USERPROFILE", &home);
    let (mut service, mut socket) = LspService::new(Backend::new);
    let init = service
        .call(
            Request::build("initialize")
                .id(1)
                .params(json!({ "processId": null, "rootUri": root_uri,
                    "workspaceFolders": [{ "uri": root_uri, "name": "ws" }], "capabilities": {} }))
                .finish(),
        )
        .await
        .unwrap();
    assert!(init.is_some());
    service.call(Request::build("initialized").params(json!({})).finish()).await.unwrap();
    let _ = timeout(Duration::from_millis(150), socket.next()).await;
    service
        .call(
            Request::build("textDocument/didOpen")
                .params(json!({ "textDocument": { "uri": use_uri, "languageId": "cangjie", "version": 1, "text": use_src }}))
                .finish(),
        )
        .await
        .unwrap();
    let _ = next_msg(&mut socket).await;

    let result = request(
        &mut service,
        2,
        "textDocument/definition",
        json!({ "textDocument": { "uri": use_uri }, "position": { "line": 3, "character": 6 } }),
    )
    .await;
    let arr = result.as_array().expect("definition array");
    assert!(arr.iter().any(|l| l["uri"].as_str().unwrap().contains("cached_lib")), "jump into cache: {arr:?}");

    match prev {
        Some(v) => std::env::set_var("USERPROFILE", v),
        None => std::env::remove_var("USERPROFILE"),
    }
    let _ = fs::remove_dir_all(&base);
}
