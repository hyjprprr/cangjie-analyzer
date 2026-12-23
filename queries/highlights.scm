; Semantic highlight captures for tree-sitter-cangjie (jstzwj grammar).
; Capture names map to LSP semantic token types in src/features/semantic_tokens.rs.

; Keywords
[
  "abstract" "as" "break" "case" "catch" "class" "const" "continue" "do" "else"
  "enum" "extend" "false" "finally" "for" "foreign" "from" "func" "get" "if"
  "import" "in" "init" "inout" "interface" "internal" "is" "let" "macro" "main"
  "match" "mut" "not" "open" "operator" "override" "package" "private" "prop"
  "protected" "public" "quote" "redef" "return" "sealed" "set" "spawn" "static"
  "struct" "super" "synchronized" "this" "throw" "true" "try" "type" "unsafe"
  "var" "where" "while"
] @keyword

; 注意：string/number/comment/operator 不在此发出——OpenIDEA 的 semantic 层
; 没有这些类型的 TYPE_CLASS 映射和 CSS，一律由 ui-mode 的 Lezer 层着色。
; 例外：单引号 raw string（#'...'#）会被 Scala Lezer 误判为字符常量（斜体紫），
; 用 @rawstring 捕获，在 compute 里只对单引号的发出 annotation token 覆盖它。
(multi_line_raw_string_literal) @rawstring
; 布尔/Unit 等常量保留，TYPE_CLASS 认 constant。
(boolean_literal) @constant.builtin
(unit_literal) @constant.builtin

; Types — scoped to type positions so member access (also a user_type) isn't mistaken for a type.
(builtin_types) @type.primitive
(variable_declaration type: (user_type) @type)
(function_definition return_type: (user_type) @type)
(unnamed_parameter (identifier) (user_type) @type)
(named_parameter (identifier) (user_type) @type)
(exception_type_pattern (user_type) @type)
; 泛型实参、元组类型中的引用类型：基本类型已由 (builtin_types) @type.primitive 全局覆盖
(type_arguments (user_type) @type)
(unnamed_tuple_type (user_type) @type)
(named_tuple_type (user_type) @type)
(class_definition name: (identifier) @type)
(struct_definition name: (identifier) @type)
(interface_definition name: (identifier) @type)
(enum_definition name: (identifier) @type)

; Functions and macros
(function_definition name: (identifier) @function)
(operator_function_definition operator: (overloaded_operators) @function)
(macro_definition name: (identifier) @macro)
; 函数调用：callee 由 compute() 从 call_suffix 的父节点解析（支持 standalone、
; 成员链 this.executor.execute、以及 !respIsError(...) 这类前缀包裹）
(call_suffix) @function.call
; 尾随 lambda 调用（values.map { x => ... }）没有 call_suffix，直接捕获被调标识符
(postfix_expression
  (user_type (identifier) (identifier) @function.call)
  (trailing_lambda_expression))
(postfix_expression
  (identifier) @function.call
  (trailing_lambda_expression))
; 注解：仓颉的 @Entry/@Component/@State 等解析为 macro_expression，
; 其首个子节点是注解名。标为 annotation（TYPE_CLASS → annotation class，CSS 存在），
; 让所有 @xxx 由 semantic 层统一着色，不再依赖 Rust Lezer 层的不一致猜测。
(macro_expression (identifier) @annotation)

; Properties and variables
(property_definition name: (identifier) @property)
; Class fields are properties; local variables stay variables.
(class_body (variable_declaration name: (var_binding_pattern (identifier) @property)))
(block (variable_declaration name: (var_binding_pattern (identifier) @variable)))
; Function/method parameters (first identifier of an unnamed/named parameter).
(unnamed_parameter (identifier) @parameter)
(named_parameter (identifier) @parameter)
; `this` / `super` are keyword-like, not ordinary variables.
(this_super_expression) @keyword
; Member access: field name as property, receiver as variable.
(left_aux_expression (this_super_expression) (identifier) @property)
(left_aux_expression (user_type (identifier) @variable (identifier) @property))

; Import/package paths: std.collection.ArrayList — mark the whole path as namespace
; so the editor's Rust base layer doesn't leak its own (wrong) colors here.
(import_part (identifier) @namespace)
(package_header (package_name_identifier (identifier) @namespace))

; Enum cases
(case_body (identifier) @enumMember)
