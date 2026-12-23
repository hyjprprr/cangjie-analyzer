# cangjie-analyzer

基于 tree-sitter 的仓颉（Cangjie）语言 LSP server，独立进程通过 stdio 与 IDE 通信，不依赖 Cangjie SDK。

## 功能

- 定义跳转（`textDocument/definition`）：跨文件与 `~/.cjpm` 缓存中的依赖源码
- 文档大纲、工作区符号、引用查找、文档高亮、悬停、选择范围、补全
- 语义高亮（`textDocument/semanticTokens/full`）：关键字、类型、函数、变量、常量、属性、命名空间
- 折叠（`textDocument/foldingRange`）
- 诊断（`textDocument/publishDiagnostics`）：语法错误、未使用的 import
- 文档同步（`didOpen` / `didChange` / `didClose`）

纯语法分析，不提供类型感知补全、语义重命名、签名帮助等类型级能力。

## 依赖

- Rust 稳定版（见 `rust-toolchain.toml`）
- [tree-sitter](https://github.com/tree-sitter/tree-sitter)
- [tree-sitter-cangjie](https://github.com/jstzwj/tree-sitter-cangjie)（vendored 于 `vendor/tree-sitter-cangjie`）

配套 IDE 插件：[openidea-cangjie](https://github.com/hyjprprr/openidea-cangjie)。

## 构建与测试

```bash
cargo build --release
cargo test
```

产物：`target/release/cangjie-analyzer[.exe]`。
