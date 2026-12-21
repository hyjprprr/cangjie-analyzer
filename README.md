# cangjie-analyzer

基于 tree-sitter 的仓颉（Cangjie）语言**语法分析 LSP server**，独立进程运行，通过 stdio 与 IDE 通信。不依赖 Cangjie SDK。

> 配套的 OpenIDEA 插件见 [`openidea-cangjie`](https://github.com/hyjprprr/openidea-cangjie)（语言定义、模板、片段、高亮规则与 server fallback 配置）。本仓库只提供 LSP server 本体。

## 与官方 LSP 的关系：一次只运行一个（fallback 链）

官方 `LSPServer.exe` 提供编译器级的语义能力，但在未编译 / OHOS 工程里往往不可用（definition 返回 null、不发布诊断、需要编译索引）。因此 `openidea-cangjie` 插件把两者配成 OpenIDEA 的「一次只运行一个」服务器组：

- **`cangjie-analyzer`（主）** —— 只要它可用，就由它独占服务所有 `.cj` 文件；
- **`cangjie-lsp`（fallback）** —— 仅当 analyzer 缺失 / 无法启动时自动接管，带着官方的全部语义能力兜底。

声明在 `openidea-cangjie/languages/cangjie.toml` 的 `[[language-servers]]`（顺序即优先级，第二个带 `fallback = true`）。设置里可随时临时切到「仅 cangjie-lsp」拿回完整语义能力。

这样消除了两个 server 同时发布诊断 / 抢占 semantic-tokens 的重复问题。

## 提供的 LSP 能力

全部由 tree-sitter 语法分析驱动（无类型信息）：

| 能力 | 方法 | 说明 |
| --- | --- | --- |
| 定义跳转 | `textDocument/definition` | 跨文件声明索引（`queries/definitions.scm`），含项目内与 `~/.cjpm` 缓存的依赖源码；无源码的依赖（如 SDK std，仅 `.cjo`）无可跳目标 |
| 文档大纲 | `textDocument/documentSymbol` | 包 / 类 / 结构体 / 接口 / 枚举 / 函数 / 属性 / 变量（`queries/outline.scm`） |
| 函数调用高亮 | `textDocument/semanticTokens/full` | 函数定义名与调用处的 callee（`foo()`、`this.x.execute()`、`!respIsError()`）都发 `function` token + `DEFINITION` → 函数定义名的蓝色 |
| 工作区符号 | `workspace/symbol` | 名称子串匹配整个工作区的声明 |
| 引用查找 | `textDocument/references` | 同名标识符（基于名字，非语义） |
| 高亮 | `textDocument/documentHighlight` | 当前文件同名标识符 |
| 悬停 | `textDocument/hover` | 显示声明所在行（语法提示） |
| 选择范围 | `textDocument/selectionRange` | 从语法树逐层向外的父节点链 |
| 补全 | `textDocument/completion` | 关键字 + 工作区声明名（无类型感知的成员补全） |
| 语义高亮 | `textDocument/semanticTokens/full` | 关键字 / 类型 / 函数 / 变量 / 常量 / 属性 / 命名空间等（`queries/highlights.scm`） |
| 折叠 | `textDocument/foldingRange` | 代码块 |
| 诊断 | `textDocument/publishDiagnostics` | ① 语法错误（`ERROR`/`MISSING` 节点）；② 未使用的 import —— `UNNECESSARY` 标记，IDE 渲染成灰色并提示 unused（仿 IDEA） |
| 文档同步 | `textDocument/didOpen` / `didChange` / `didClose` | 整体重解析；关闭文件不清空诊断，项目的波浪线持续到错误被修好 |

### 依赖源码跳转与只读

声明索引覆盖两类源码根：

1. **加宽后的项目根**：path 依赖（同一工程内的模块，如 `reddy_engine`、`reddy_host`）已随项目树一起索引。
2. **`~/.cjpm/git` / `~/.cjpm/repository` 缓存**：git / 仓库依赖的源码根（`src-dir`），通过扫描各 `cjpm.toml` 的 `[package].name` + `src-dir` 发现；按包名去重（项目内源码优先，避免同一依赖出现多个跳转目标）。SDK 标准库（`std`/`ohos`/`kit`/`stdx`）只有 `.cjo`、没有 `.cj` 源码，因此**没有跳转目标**——符合"没有源码就不跳"。

只读行为由 OpenIDEA 按路径决定，无需本插件干预：

- **项目外的依赖**（`~/.cjpm` 缓存）：跳转后 IDE 自动以只读方式打开（等同 IDEA 的 External Libraries）。
- **项目内的 path 依赖**：保持可编辑（IDE 视作项目代码，与 Java 多模块工程一致：同一工程的模块可编辑，外部 jar sources 才只读）。本插件不会把项目内文件设为只读。

### 能力的边界（重要）

cangjie-analyzer 是纯语法分析，**没有类型系统**。以下能力无法真实实现，需由官方 `cangjie-lsp`（切换过去）提供：

- 类型感知补全 / 成员补全、签名帮助（signature help）
- 语义重命名（本 analyzer 不声明 rename）
- declaration / type-definition / implementation
- inlay hints、call hierarchy、type hierarchy
- 格式化、inline completion、类型级诊断

引用 / 跳转 / 悬停是**基于名字**的近似：不同作用域的同名符号可能被混在一起。

## 高亮是两层协作

token 类型名必须对齐 OpenIDEA 的 `TYPE_CLASS`（`src/editor/lsp/semantic/index.ts`）：

1. **Lezer 层**（语言定义 `ui-mode = "Scala"`）是 OpenIDEA 里唯一能着色 `string`/`number`/`comment`/`operator` 的层——semantic 层既没有这些类型的 `TYPE_CLASS` 映射，也没有对应 CSS。Scala 模式原生支持三引号多行字符串和 `${}` 插值，且能把字符串内的 `//` 正确当作字符串内容（不被误判为注释）。
2. **Semantic 层只发出 IDE 认识的类型**：`function`/`method`/`variable`/`constant`/`property`/`enumMember`/`macro`/`parameter`/`namespace`，关键字用 `selfKeyword`。**类型名按类别上色**：基本类型（`String`/`Int64`/`Bool`/数值/`Rune`/`Unit` 等，`PRIMITIVE_TYPES`）用 `selfTypeKeyword`（`TYPE_CLASS` → keyword class → 橙色 `#cf8e6d`，与官方 DevEco 工具一致）；引用类型（`ArrayList`、自定义类等）用 `function` + `DEFINITION` modifier（渲染成函数定义名的蓝色 `#56a8f5`，不突兀）。grammar 把 `String`/`Bool` 也解析为 `user_type`，故按名字区分而非节点类型。裸 `type` 映射到浅灰几乎看不出颜色，不使用。**不要**发出 `keyword`/`string`/`number`/`comment`/`operator`/`constructor`——IDE 会直接丢弃。

## 构建

环境要求：Rust 稳定版（Windows 下 `stable-x86_64-pc-windows-gnu`，见 `rust-toolchain.toml`）。

```bash
cargo build --release
```

MSYS/Git Bash 下若报 `dlltool.exe: program not found`：

```bash
export PATH="/c/msys64/ucrt64/bin:$PATH"
cargo build --release
```

产物：`target/release/cangjie-analyzer.exe`。

## 测试

```bash
cargo test
```

覆盖：位置与 UTF-16 转换、中文标识符语义 token 列、增量编辑、大纲、语义 token、语法诊断、折叠、未使用 import、跨文件定义跳转、生命周期（关闭清空诊断）、全部 Tier-1 能力的初始化声明与实际请求。

## 集成到 OpenIDEA

由 `openidea-cangjie` 插件负责；analyzer 本身无需改动 IDE。声明见 `openidea-cangjie/languages/cangjie.toml` 的 `[[language-servers]]`（`process:cangjie-analyzer` 权限由该定义自动派生）。构建后需把 exe 放到 PATH，或让插件的 `programChoices` 指向构建产物。

## 实现说明

### 为什么 vendor 了 grammar

`tree-sitter-cangjie` 未发布到 crates.io，GitHub 拉取多次失败，因此把 `jstzwj/tree-sitter-cangjie`（commit `5d873a1e`）源码放进 `vendor/tree-sitter-cangjie/`，作为本地 path 依赖。选它而非 `Cangjie-Pub/tree-sitter-cangjie` 是因为后者解析 `main()` 这类输入会死循环。

grammar 已打补丁支持 OHOS 的分组导入 `import pkg.{A, B, C}`（原版会把合法语法报成错误）；改动 `grammar.js` 后需用 `tree-sitter-cli` 重新生成 `src/parser.c`。

### 为什么每次改动都整体重解析

grammar 带外部 scanner（`scanner.c`），tree-sitter 增量编辑路径未能正确保留 scanner 状态，因此 `didChange` 采用「替换文本 + 整体重解析」。

### 位置编码

tree-sitter 用字节列，LSP 用 UTF-16 码元列。`src/util.rs` 负责转换，中文标识符的列与 token 长度均按 UTF-16 计算。

## 已知限制

- grammar 的 AST 仍在开发中，outline / highlights / definitions 查询按当前节点类型定制，grammar 升级后需同步调整。
- 无类型信息：不做类型级诊断；引用 / 跳转 / 悬停是名字级近似，补全无成员补全，无语义 rename 等（见上表）。
- 跨文件索引在首次需要时构建（约 1-2 秒）并缓存；新增的声明若未保存，当前文件内可立即跳转，跨文件的新声明需重启 IDE 重建索引。
