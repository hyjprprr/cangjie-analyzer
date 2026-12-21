; Declaration name captures for go-to-definition.
; Patterns mirror outline.scm (the grammar's actual node/field names), minus the
; package header. The @def capture marks the whole declaration; @name the identifier.

(class_definition name: (identifier) @name) @def
(struct_definition name: (identifier) @name) @def
(interface_definition name: (identifier) @name) @def
(enum_definition name: (identifier) @name) @def
(case_body (identifier) @name) @def
(type_alias (identifier) @name) @def
(function_definition name: (identifier) @name) @def
(operator_function_definition) @def
(macro_definition name: (identifier) @name) @def
(property_definition name: (identifier) @name) @def
(variable_declaration name: (var_binding_pattern (identifier) @name)) @def
