//! Whether an element matches a selector. Matching reads only the structure,
//! and a table of sibling positions built from it once per page.
//!
//! Combinators are matched from right to left with the restart rules Servo
//! and Gecko use, which keep a failed descendant or sibling search from being
//! retried from every ancestor. Recursion is bounded by the selector, never by
//! the page: one level per combinator ([`MAX_COMPOUNDS`]) and one per nested
//! `:not()`.
//!
//! [`MAX_COMPOUNDS`]: crate::css::selector::MAX_COMPOUNDS

use crate::controls;
use crate::css::selector::{
    AttributeOperator, CaseRule, Combinator, Compound, NthKind, Selector, Simple,
};
use crate::dom::{Document, Element, Namespace, NodeData, NodeId};
use std::collections::HashMap;

/// HTML attributes whose values selectors compare without regard to ASCII
/// case, from the HTML standard's "Selectors" section.
const CASE_INSENSITIVE_ATTRIBUTES: [&str; 46] = [
    "accept",
    "accept-charset",
    "align",
    "alink",
    "axis",
    "bgcolor",
    "charset",
    "checked",
    "clear",
    "codetype",
    "color",
    "compact",
    "declare",
    "defer",
    "dir",
    "direction",
    "disabled",
    "enctype",
    "face",
    "frame",
    "hreflang",
    "http-equiv",
    "lang",
    "language",
    "link",
    "media",
    "method",
    "multiple",
    "nohref",
    "noresize",
    "noshade",
    "nowrap",
    "readonly",
    "rel",
    "rev",
    "rules",
    "scope",
    "scrolling",
    "selected",
    "shape",
    "target",
    "text",
    "type",
    "valign",
    "valuetype",
    "vlink",
];

/// An element's place among its element siblings, counted from 1.
#[derive(Clone, Copy, Debug, Default)]
struct Position {
    index: u32,
    from_end: u32,
    of_type: u32,
    of_type_from_end: u32,
}

/// Sibling positions of every element, by node slot, and the states of form controls.
#[derive(Debug, Default)]
pub struct Positions {
    of: Vec<Position>,
    states: controls::States,
}

impl Positions {
    pub fn build(document: &Document) -> Positions {
        let mut table = vec![Position::default(); document.nodes.len()];
        let mut of_type: HashMap<(Namespace, &str), u32> = HashMap::new();
        let order = document.in_order();
        for &(parent, _) in &order {
            let elements: Vec<(NodeId, &Element)> = document
                .nodes
                .children(parent)
                .filter_map(|id| Some((id, document.element(id)?)))
                .collect();
            if elements.is_empty() {
                continue;
            }
            of_type.clear();
            let total = elements.len() as u32;
            for (at, &(id, element)) in elements.iter().enumerate() {
                let count = of_type
                    .entry((element.namespace, &element.name))
                    .or_default();
                *count += 1;
                if let Some(slot) = table.get_mut(id.index()) {
                    slot.index = at as u32 + 1;
                    slot.from_end = total - at as u32;
                    slot.of_type = *count;
                }
            }
            for &(id, element) in &elements {
                let total = of_type
                    .get(&(element.namespace, element.name.as_str()))
                    .copied()
                    .unwrap_or(0);
                if let Some(slot) = table.get_mut(id.index()) {
                    slot.of_type_from_end = total + 1 - slot.of_type;
                }
            }
        }
        Positions {
            of: table,
            states: controls::States::of(document, &order),
        }
    }

    fn of(&self, id: NodeId) -> Position {
        self.of.get(id.index()).copied().unwrap_or_default()
    }
}

/// What matching needs besides the selector.
pub struct Context<'a> {
    pub document: &'a Document,
    pub positions: &'a Positions,
    /// In quirks mode, classes and IDs compare without regard to ASCII case.
    pub quirks: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Matched,
    RestartFromClosestLaterSibling,
    RestartFromClosestDescendant,
    NotMatchedGlobally,
}

impl Context<'_> {
    /// Whether `element` matches `selector`, ignoring its pseudo-element.
    pub fn matches(&self, selector: &Selector, element: NodeId) -> bool {
        self.match_from(selector, 0, element) == Outcome::Matched
    }

    fn match_from(&self, selector: &Selector, at: usize, element: NodeId) -> Outcome {
        let Some(compound) = selector.compounds.get(at) else {
            return Outcome::Matched;
        };
        if !self.compound_matches(compound, element) {
            return Outcome::RestartFromClosestLaterSibling;
        }
        let Some(&combinator) = selector.combinators.get(at) else {
            return Outcome::Matched;
        };
        let upward = matches!(combinator, Combinator::Child | Combinator::Descendant);
        let candidate_not_found = if upward {
            Outcome::NotMatchedGlobally
        } else {
            Outcome::RestartFromClosestDescendant
        };
        let mut candidate = element;
        loop {
            let next = if upward {
                self.parent_element(candidate)
            } else {
                self.previous_element(candidate)
            };
            let Some(next) = next else {
                return candidate_not_found;
            };
            candidate = next;
            let result = self.match_from(selector, at + 1, candidate);
            match (result, combinator) {
                (Outcome::Matched | Outcome::NotMatchedGlobally, _)
                | (_, Combinator::NextSibling) => return result,
                (_, Combinator::Child) => return Outcome::RestartFromClosestDescendant,
                (Outcome::RestartFromClosestDescendant, Combinator::SubsequentSibling) => {
                    return result;
                }
                _ => {}
            }
        }
    }

    fn element(&self, id: NodeId) -> Option<&Element> {
        self.document.element(id)
    }

    fn parent_element(&self, id: NodeId) -> Option<NodeId> {
        let parent = self.document.nodes.get(id)?.parent?;
        self.element(parent).map(|_| parent)
    }

    fn previous_element(&self, id: NodeId) -> Option<NodeId> {
        let mut at = self.document.nodes.get(id)?.previous_sibling;
        while let Some(sibling) = at {
            if self.element(sibling).is_some() {
                return Some(sibling);
            }
            at = self.document.nodes.get(sibling)?.previous_sibling;
        }
        None
    }

    fn compound_matches(&self, compound: &Compound, id: NodeId) -> bool {
        let Some(element) = self.element(id) else {
            return false;
        };
        compound
            .0
            .iter()
            .all(|simple| self.simple_matches(simple, id, element))
    }

    fn simple_matches(&self, simple: &Simple, id: NodeId, element: &Element) -> bool {
        let html = element.namespace == Namespace::Html;
        match simple {
            Simple::Type(name) => {
                if html {
                    element.name == name.lower
                } else {
                    element.name == name.written
                }
            }
            Simple::Id(wanted) => element
                .attribute("id")
                .is_some_and(|id| self.same_name(id, wanted)),
            Simple::Class(wanted) => element.attribute("class").is_some_and(|classes| {
                classes
                    .split(is_ascii_whitespace)
                    .any(|class| self.same_name(class, wanted))
            }),
            Simple::Attribute { name, test, case } => {
                let wanted_name = if html { &name.lower } else { &name.written };
                let Some(value) = element.attribute(wanted_name) else {
                    return false;
                };
                let Some((operator, expected)) = test else {
                    return true;
                };
                let insensitive = match case {
                    CaseRule::Insensitive => true,
                    CaseRule::Sensitive => false,
                    CaseRule::Default => {
                        html && CASE_INSENSITIVE_ATTRIBUTES.contains(&name.lower.as_str())
                    }
                };
                attribute_matches(*operator, value, expected, insensitive)
            }
            Simple::Root => self
                .document
                .nodes
                .get(id)
                .and_then(|node| node.parent)
                .and_then(|parent| self.document.nodes.get(parent))
                .is_some_and(|parent| matches!(parent.data, NodeData::Document { .. })),
            Simple::Empty => self.document.nodes.children(id).all(|child| {
                self.document.nodes.get(child).is_none_or(|node| {
                    matches!(
                        node.data,
                        NodeData::Comment(_) | NodeData::ProcessingInstruction { .. }
                    )
                })
            }),
            Simple::Link => {
                html && (element.name == "a" || element.name == "area")
                    && element.attribute("href").is_some()
            }
            Simple::Nth { kind, a, b } => {
                let position = self.positions.of(id);
                let p = match kind {
                    NthKind::Child => position.index,
                    NthKind::LastChild => position.from_end,
                    NthKind::OfType => position.of_type,
                    NthKind::LastOfType => position.of_type_from_end,
                };
                p > 0 && nth_matches(*a, *b, p)
            }
            Simple::Not(list) => !list.iter().any(|selector| self.matches(selector, id)),
            Simple::State(state) => self.positions.states.is(id, *state),
            Simple::Never => false,
        }
    }

    fn same_name(&self, value: &str, wanted: &str) -> bool {
        if self.quirks {
            value.eq_ignore_ascii_case(wanted)
        } else {
            value == wanted
        }
    }
}

fn is_ascii_whitespace(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0C' | '\r' | ' ')
}

/// Whether position `p` (from 1) is `a * n + b` for some `n >= 0`.
fn nth_matches(a: i32, b: i32, p: u32) -> bool {
    let (a, diff) = (i64::from(a), i64::from(p) - i64::from(b));
    if a == 0 {
        diff == 0
    } else {
        diff % a == 0 && diff / a >= 0
    }
}

fn attribute_matches(
    operator: AttributeOperator,
    value: &str,
    expected: &str,
    insensitive: bool,
) -> bool {
    let equal = |a: &str, b: &str| {
        if insensitive {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    // Byte slicing below is safe for ASCII case folding: both sides are
    // compared byte by byte, and a slice that cuts a character fails `get`.
    match operator {
        AttributeOperator::Equals => equal(value, expected),
        AttributeOperator::Includes => {
            !expected.is_empty()
                && !expected.contains(is_ascii_whitespace)
                && value
                    .split(is_ascii_whitespace)
                    .any(|word| equal(word, expected))
        }
        AttributeOperator::DashMatch => {
            equal(value, expected)
                || (value
                    .get(..expected.len())
                    .is_some_and(|start| equal(start, expected))
                    && value.as_bytes().get(expected.len()) == Some(&b'-'))
        }
        AttributeOperator::Prefix => {
            !expected.is_empty()
                && value
                    .get(..expected.len())
                    .is_some_and(|start| equal(start, expected))
        }
        AttributeOperator::Suffix => {
            !expected.is_empty()
                && value
                    .len()
                    .checked_sub(expected.len())
                    .and_then(|at| value.get(at..))
                    .is_some_and(|end| equal(end, expected))
        }
        AttributeOperator::Substring => {
            !expected.is_empty()
                && if insensitive {
                    value
                        .to_ascii_lowercase()
                        .contains(&expected.to_ascii_lowercase())
                } else {
                    value.contains(expected)
                }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::parser::component_values;
    use crate::css::selector::parse_list;
    use crate::html;

    /// The ids of the elements `selector` matches, in document order.
    fn select(page: &str, selector: &str) -> Vec<String> {
        let document = html::read(page.as_bytes()).document;
        let positions = Positions::build(&document);
        let quirks = document.in_quirks_mode();
        let context = Context {
            document: &document,
            positions: &positions,
            quirks,
        };
        let list = parse_list(&component_values(selector)).unwrap();
        document
            .in_order()
            .into_iter()
            .filter(|&(id, _)| list.iter().any(|s| context.matches(s, id)))
            .filter_map(|(id, _)| Some(document.element(id)?.attribute("id")?.to_owned()))
            .collect()
    }

    const LIST: &str = "<!DOCTYPE html><ul id=u>\
        <li id=a class='x y'>1</li><li id=b>2</li><li id=c class=x>3</li>\
        <li id=d>4</li><li id=e>5</li></ul><p id=p></p><p id=q><!-- c --></p>\
        <p id=r> </p>";

    #[test]
    fn simple_selectors_match() {
        assert_eq!(select(LIST, ".x"), ["a", "c"]);
        assert_eq!(select(LIST, "li.x.y"), ["a"]);
        assert_eq!(select(LIST, "#d"), ["d"]);
        assert_eq!(select(LIST, "LI#d"), ["d"]);
        assert_eq!(select(LIST, "#D"), Vec::<String>::new());
        assert_eq!(select(LIST, ":root"), Vec::<String>::new());
        assert_eq!(select(LIST, "p:empty"), ["p", "q"]);
        assert_eq!(select(LIST, "ul :not(.x)"), ["b", "d", "e"]);
        assert_eq!(select(LIST, "li:not(.x, #b)"), ["d", "e"]);
    }

    #[test]
    fn the_nth_family_counts_from_both_ends() {
        assert_eq!(select(LIST, "li:first-child"), ["a"]);
        assert_eq!(select(LIST, "li:last-child"), ["e"]);
        assert_eq!(select(LIST, "li:nth-child(odd)"), ["a", "c", "e"]);
        assert_eq!(select(LIST, "li:nth-child(2n)"), ["b", "d"]);
        assert_eq!(select(LIST, "li:nth-child(-n+2)"), ["a", "b"]);
        assert_eq!(select(LIST, "li:nth-last-child(2)"), ["d"]);
        assert_eq!(select(LIST, "p:first-of-type"), ["p"]);
        assert_eq!(select(LIST, "p:nth-last-of-type(1)"), ["r"]);
        assert_eq!(select(LIST, "p:nth-of-type(2)"), ["q"]);
        assert_eq!(select(LIST, "ul:only-child"), Vec::<String>::new());
        assert_eq!(select(LIST, "ul:only-of-type"), ["u"]);
    }

    #[test]
    fn combinators_match_with_backtracking() {
        let page = "<!DOCTYPE html><div id=o class=a><div id=m><p id=i class=a>\
                    <span id=s></span></p></div></div><h1 id=h></h1><h2 id=g></h2><h3 id=f></h3>";
        assert_eq!(select(page, ".a span"), ["s"]);
        assert_eq!(select(page, ".a > span"), ["s"]);
        assert_eq!(select(page, "div.a > span"), Vec::<String>::new());
        assert_eq!(select(page, "div > div p > span"), ["s"]);
        assert_eq!(select(page, "h1 + h2"), ["g"]);
        assert_eq!(select(page, "h1 + h3"), Vec::<String>::new());
        assert_eq!(select(page, "h1 ~ h3"), ["f"]);
        assert_eq!(select(page, "div ~ h2 + h3"), ["f"]);
        assert_eq!(select(page, "body > div ~ *"), ["h", "g", "f"]);
    }

    #[test]
    fn attribute_values_follow_their_operators_and_case_rules() {
        let page = "<!DOCTYPE html><a id=a lang=en-GB data-v=Foo data-w='a  b' href></a>\
                    <a id=b type=TEXT data-v=foo></a>";
        assert_eq!(select(page, "[lang|=en]"), ["a"]);
        assert_eq!(select(page, "[data-w~=b]"), ["a"]);
        assert_eq!(select(page, "[data-w~='a b']"), Vec::<String>::new());
        assert_eq!(select(page, "[data-v=foo]"), ["b"]);
        assert_eq!(select(page, "[data-v=foo i]"), ["a", "b"]);
        assert_eq!(select(page, "[type=text]"), ["b"]);
        assert_eq!(select(page, "[type=text s]"), Vec::<String>::new());
        assert_eq!(select(page, "[data-v^=F]"), ["a"]);
        assert_eq!(select(page, "[data-v$=oo]"), ["a", "b"]);
        assert_eq!(select(page, "[data-v*=O i]"), ["a", "b"]);
        assert_eq!(select(page, "[data-v^='']"), Vec::<String>::new());
        assert_eq!(select(page, ":link"), ["a"]);
        assert_eq!(select(page, "[DATA-V]"), ["a", "b"]);
    }

    #[test]
    fn quirks_mode_compares_classes_and_ids_without_case() {
        let page = "<p id=Big class=Box></p>";
        assert_eq!(select(page, "#big.box"), ["Big"]);
        let standard = "<!DOCTYPE html><p id=Big class=Box></p>";
        assert_eq!(select(standard, "#big"), Vec::<String>::new());
    }

    #[test]
    fn what_a_person_would_do_to_an_element_never_matches() {
        let page = "<!DOCTYPE html><a id=a href=x>a</a>";
        for state in [
            "hover",
            "focus",
            "focus-visible",
            "focus-within",
            "active",
            "visited",
            "target",
        ] {
            assert_eq!(select(page, &format!("a:{state}")), Vec::<String>::new());
            assert_eq!(select(page, &format!("a:not(:{state})")), ["a"]);
            assert_eq!(select(page, &format!("a:{state}, a:link")), ["a"]);
        }
    }

    #[test]
    fn checked_follows_the_html() {
        let page = "<!DOCTYPE html>\
            <input id=a type=checkbox checked><input id=b type=CheckBox>\
            <input id=c checked><div id=d checked></div>\
            <form><input id=e type=radio name=r checked><input id=f type=radio name=r checked>\
            <input id=g type=radio checked><input id=h type=radio checked></form>\
            <input id=i type=radio name=r checked>\
            <select><option id=j disabled>1<option id=k>2<option id=l>3</select>\
            <select><option id=m selected>1<optgroup><option id=n selected>2</optgroup></select>\
            <select size=3><option id=o>1<option id=p>2</select>\
            <select multiple><option id=q selected>1<option id=r selected>2<option id=s>3</select>";
        assert_eq!(
            select(page, ":checked"),
            ["a", "f", "g", "h", "i", "k", "n", "q", "r"]
        );
    }

    #[test]
    fn disabled_follows_the_html() {
        let page = "<!DOCTYPE html>\
            <input id=a disabled><button id=b disabled></button><textarea id=c></textarea>\
            <a id=d disabled></a>\
            <fieldset id=e disabled><legend><input id=f></legend><legend><input id=g></legend>\
            <p><select id=h><option id=i></select><fieldset id=j><input id=k></fieldset></fieldset>\
            <select id=l><optgroup id=m disabled><option id=n></optgroup><option id=o disabled>\
            <option id=p></select>";
        assert_eq!(
            select(page, ":disabled"),
            ["a", "b", "e", "g", "h", "j", "k", "m", "n", "o"]
        );
        assert_eq!(select(page, ":enabled"), ["c", "f", "i", "l", "p"]);
    }

    #[test]
    fn root_is_the_document_element() {
        let page = "<!DOCTYPE html><html id=h><body id=b>";
        assert_eq!(select(page, ":root"), ["h"]);
        assert_eq!(select(page, ":root > body"), ["b"]);
    }

    #[test]
    fn a_long_descendant_chain_does_not_retry_from_every_ancestor() {
        // 60 nested divs and a selector of 60 descendant parts that cannot
        // match: without the restart rules this takes exponential time.
        let page = "<!DOCTYPE html>".to_owned() + &"<div>".repeat(60) + "<p id=x>";
        let selector = "span ".to_owned() + &"div ".repeat(58) + "p";
        let start = std::time::Instant::now();
        assert!(select(&page, &selector).is_empty());
        assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
    }
}
