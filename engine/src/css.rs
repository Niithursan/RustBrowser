//! Reading CSS: the CSS Syntax standard's tokenizer and parser, selectors,
//! and the colour values the engine supports. Parts of the standard that
//! pages need only through other entry points (one rule, one component value)
//! are kept for the CSS parsing tests.

pub mod color;
pub mod condition;
pub mod math;
pub mod parser;
pub mod selector;
pub mod text;
pub mod tokenizer;

#[cfg(test)]
mod css_parsing_tests;
