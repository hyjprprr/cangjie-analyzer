pub mod backend;
pub mod document;
pub mod features;
pub mod service;
pub mod util;

/// The tree-sitter Language for Cangjie.
pub fn cangjie_language() -> tree_sitter::Language {
    tree_sitter_cangjie::LANGUAGE.into()
}
