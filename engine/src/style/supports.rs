//! `@supports` (CSS Conditional Rules 3 and 4): whether the engine can do what a style sheet
//! asks about. It asks the readers that the page's own rules go through, so the answers are
//! never different from what the engine does.

use super::values;
use super::variables::{self, Custom, Pending};
use crate::address::Base;
use crate::css::condition::{self, Condition};
use crate::css::parser::{self, Declaration, Sibling, Value};
use crate::css::selector;
use crate::image::ImageId;

/// Whether a condition holds. `None` if it is not valid; its rule is ignored then.
pub fn holds(prelude: &[Value]) -> Option<bool> {
    let mut ask = |item: Sibling<'_>| Condition::Is(question(item));
    let condition = Condition::read(&condition::words(prelude), &mut ask)?;
    condition.answer(&|holds| Some(*holds))
}

/// The same for what `@import` has in its `supports()`, where one declaration needs no
/// brackets.
pub fn import_holds(contents: &[Value]) -> Option<bool> {
    match parser::declaration(contents) {
        Some(declaration) => Some(is_supported(&declaration)),
        None => holds(contents),
    }
}

/// What is no question that the engine knows does not hold, so `not` before it does.
fn question((value, contents): Sibling<'_>) -> bool {
    match value {
        Value::Function { name, .. } if name.eq_ignore_ascii_case("selector") => {
            // One selector, not a list.
            selector::parse_list(contents).is_ok_and(|list| list.len() == 1)
        }
        Value::Block { .. } => {
            parser::declaration(contents).is_some_and(|declaration| is_supported(&declaration))
        }
        _ => false,
    }
}

fn is_supported(declaration: &Declaration) -> bool {
    if variables::is_name(&declaration.name) {
        return Custom::read(declaration).is_some();
    }
    let read = Pending::read(declaration, &Base::default());
    read.unwrap_or_else(|| values::read(declaration, &mut |_| ImageId::NONE))
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::parser::component_values;

    fn supports(text: &str) -> Option<bool> {
        holds(&component_values(text))
    }

    #[test]
    fn declarations_are_supported_if_the_engine_reads_them() {
        for supported in [
            "(display: grid)",
            "( DISPLAY : flex )",
            "(width: calc(1px + 2vw)) ",
            "(color: red !important)",
            "(--x: anything at all)",
            "(--x:)",
            "(width: var(--x))",
            "((display: grid))",
        ] {
            assert_eq!(supports(supported), Some(true), "{supported}");
        }
        for not in [
            "(display: ruby)",
            "(colour: red)",
            "(colour: var(--x))",
            "(width: 3)",
            "(width)",
            "(width:)",
            "()",
            "(display: grid; color: red)",
            "(3px)",
        ] {
            assert_eq!(supports(not), Some(false), "{not}");
        }
    }

    #[test]
    fn selectors_are_supported_if_the_engine_reads_them() {
        for supported in ["a > b", ":hover", "p::before", ":not(.a, .b)", "a:checked"] {
            assert_eq!(supports(&format!("selector({supported})")), Some(true));
        }
        for not in [":future", "::first-line", "a, b", "", "a >", "svg|a"] {
            assert_eq!(supports(&format!("selector({not})")), Some(false), "{not}");
        }
    }

    #[test]
    fn not_and_and_or_join_questions() {
        for holds in [
            "not (display: ruby)",
            "(display: grid) and (color: red)",
            "(display: ruby) or (color: red)",
            "(not (display: ruby)) and ((color: red) or (colour: red))",
            "NOT selector(::first-line)",
            "not shiny(3)",
            "not (shiny)",
            "not font-tech(color-COLRv1)",
        ] {
            assert_eq!(supports(holds), Some(true), "{holds}");
        }
        for fails in [
            "not (display: grid)",
            "(display: grid) and (colour: red)",
            "not ((display: grid) or (colour: red))",
            "shiny(3)",
        ] {
            assert_eq!(supports(fails), Some(false), "{fails}");
        }
        for invalid in [
            "",
            "display: grid",
            "(display: grid) and (color: red) or (color: red)",
            "not (display: ruby) and (color: red)",
            "not not (display: grid)",
            "(display: grid) and",
            "(display: grid) (color: red)",
            "(display: grid), (color: red)",
            "and (display: grid)",
        ] {
            assert_eq!(supports(invalid), None, "{invalid}");
        }
    }
}
