; Document-symbol captures for tree-sitter-cangjie (jstzwj grammar).
; Each pattern captures `@name` on the identifier and `@outline.*` on the definition.

(package_header (package_name_identifier (identifier) @name)) @outline

(class_definition name: (identifier) @name) @outline.class
(struct_definition name: (identifier) @name) @outline.struct
(interface_definition name: (identifier) @name) @outline.interface
(enum_definition name: (identifier) @name) @outline.enum
(case_body (identifier) @name) @outline.enumMember
(type_alias (identifier) @name) @outline.typeAlias

(function_definition name: (identifier) @name) @outline.function
(operator_function_definition) @outline.function
(macro_definition name: (identifier) @name) @outline.macro

(property_definition name: (identifier) @name) @outline.property
(variable_declaration name: (var_binding_pattern (identifier) @name)) @outline.variable
