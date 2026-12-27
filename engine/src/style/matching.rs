//! Whether an element matches a selector. Matching reads only the structure,
//! and a table of sibling positions built from it once per page.
//!
//! What a search among the siblings before an element found is kept ([`Siblings`]), so
//! that a page of many siblings takes as much work for each as a page of few.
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
use std::cmp::Ordering;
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
    /// The element before it, with any text and comments between them passed over.
    previous: Option<NodeId>,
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
            let mut previous = None;
            for (at, &(id, element)) in elements.iter().enumerate() {
                let count = of_type
                    .entry((element.namespace, &element.name))
                    .or_default();
                *count += 1;
                if let Some(slot) = table.get_mut(id.index()) {
                    slot.previous = previous.replace(id);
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

/// An element with fewer than this many before it has them looked at each time, which
/// takes less than remembering.
const FEW_SIBLINGS: u32 = 8;
/// The most searches that are remembered, a few MiB of them. Then all are forgotten.
const MOST_SEARCHES: usize = 100_000;
/// How many siblings are looked at once searches were forgotten, as they may be looked at
/// again and again from then on. It takes a few seconds.
const MOST_AFTER_FORGETTING: usize = 100_000_000;

/// What the searches of `~` found, kept for the next elements. It is for one document, and
/// for selectors that stay where they are in memory.
#[derive(Debug)]
pub struct Siblings {
    searches: HashMap<(Wanted, NodeId), Search>,
    most_searches: usize,
    /// Searches were forgotten.
    forgot: bool,
    /// How many siblings may still be looked at after that.
    left: usize,
    /// How many compounds were compared with an element.
    #[cfg(test)]
    compared: usize,
}

impl Default for Siblings {
    fn default() -> Siblings {
        Siblings::with(MOST_SEARCHES, MOST_AFTER_FORGETTING)
    }
}

impl Siblings {
    fn with(most_searches: usize, most_after_forgetting: usize) -> Siblings {
        Siblings {
            searches: HashMap::new(),
            most_searches,
            forgot: false,
            left: most_after_forgetting,
            #[cfg(test)]
            compared: 0,
        }
    }

    /// Whether the limit on the work is reached. What is not known by then is not looked
    /// for any more, and the selector that asks does not match.
    pub fn gave_up(&self) -> bool {
        self.left == 0
    }

    fn keep(&mut self, key: (Wanted, NodeId), search: Search) {
        if self.searches.len() >= self.most_searches && !self.searches.contains_key(&key) {
            self.searches.clear();
            self.forgot = true;
        }
        self.searches.insert(key, search);
    }
}

/// The compound that a search looks for, by its address, which tells it from every other
/// one as long as the selectors stay where they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Wanted(usize);

impl Wanted {
    fn of(compound: &Compound) -> Wanted {
        Wanted(std::ptr::from_ref(compound).addr())
    }
}

/// What is known of where a compound, with everything left of it in its selector, matches
/// among the children of one parent. A search only looks at children between the two ends,
/// and what it looked at is outside of them afterwards, so each is looked at once at most
/// until the search is forgotten.
#[derive(Clone, Copy, Debug)]
struct Search {
    /// None of the children up to this one matches, counted from 1.
    none_up_to: u32,
    /// How the search ended that found that out.
    outcome: Outcome,
    /// The first child that is known to match.
    first: Option<u32>,
}

impl Search {
    const NEW: Search = Search {
        none_up_to: 0,
        outcome: Outcome::RestartFromClosestDescendant,
        first: None,
    };

    /// What a search from the child at `index` finds before it, if that is known.
    fn before(&self, index: u32) -> Option<Outcome> {
        if self.first.is_some_and(|first| first < index) {
            return Some(Outcome::Matched);
        }
        match index.saturating_sub(1).cmp(&self.none_up_to) {
            Ordering::Less => Some(Outcome::RestartFromClosestDescendant),
            Ordering::Equal => Some(self.outcome),
            Ordering::Greater => None,
        }
    }
}

/// What matching needs besides the selector.
pub struct Context<'a> {
    pub document: &'a Document,
    pub positions: &'a Positions,
    pub siblings: &'a mut Siblings,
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
    pub fn matches(&mut self, selector: &Selector, element: NodeId) -> bool {
        self.match_from(selector, 0, element) == Outcome::Matched
    }

    fn match_from(&mut self, selector: &Selector, at: usize, element: NodeId) -> Outcome {
        let Some(compound) = selector.compounds.get(at) else {
            return Outcome::Matched;
        };
        if !self.compound_matches(compound, element) {
            return Outcome::RestartFromClosestLaterSibling;
        }
        let Some(&combinator) = selector.combinators.get(at) else {
            return Outcome::Matched;
        };
        if combinator == Combinator::SubsequentSibling {
            return self.match_earlier_siblings(selector, at + 1, element);
        }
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
                _ => {}
            }
        }
    }

    /// Whether a sibling before `element` matches the selector from `at` on. Looks at the
    /// closest one first, and only at those that nothing is remembered of.
    fn match_earlier_siblings(
        &mut self,
        selector: &Selector,
        at: usize,
        element: NodeId,
    ) -> Outcome {
        let index = self.positions.of(element).index;
        let parent = self.document.nodes.get(element).and_then(|n| n.parent);
        let key = match (selector.compounds.get(at), parent) {
            (Some(wanted), Some(parent)) if index > FEW_SIBLINGS => {
                Some((Wanted::of(wanted), parent))
            }
            _ => None,
        };
        let known = key.and_then(|key| self.siblings.searches.get(&key).copied());
        let mut search = known.unwrap_or(Search::NEW);
        if let Some(outcome) = search.before(index) {
            return outcome;
        }
        let mut candidate = element;
        let outcome = loop {
            if key.is_some() && self.siblings.forgot {
                if self.siblings.gave_up() {
                    return Outcome::NotMatchedGlobally;
                }
                self.siblings.left -= 1;
            }
            let Some(previous) = self.previous_element(candidate) else {
                break Outcome::RestartFromClosestDescendant;
            };
            candidate = previous;
            match self.match_from(selector, at, candidate) {
                Outcome::RestartFromClosestLaterSibling => {}
                outcome => break outcome,
            }
            if let Some(outcome) = search.before(self.positions.of(candidate).index) {
                break outcome;
            }
        };
        if let Some(key) = key {
            if outcome == Outcome::Matched {
                search.first = Some(self.positions.of(candidate).index);
            } else {
                search.none_up_to = index.saturating_sub(1);
                search.outcome = outcome;
            }
            self.siblings.keep(key, search);
        }
        outcome
    }

    fn element(&self, id: NodeId) -> Option<&Element> {
        self.document.element(id)
    }

    fn parent_element(&self, id: NodeId) -> Option<NodeId> {
        let parent = self.document.nodes.get(id)?.parent?;
        self.element(parent).map(|_| parent)
    }

    fn previous_element(&self, id: NodeId) -> Option<NodeId> {
        self.positions.of(id).previous
    }

    fn compound_matches(&mut self, compound: &Compound, id: NodeId) -> bool {
        #[cfg(test)]
        {
            self.siblings.compared += 1;
        }
        let document = self.document;
        let Some(element) = document.element(id) else {
            return false;
        };
        compound
            .0
            .iter()
            .all(|simple| self.simple_matches(simple, id, element))
    }

    fn simple_matches(&mut self, simple: &Simple, id: NodeId, element: &Element) -> bool {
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
        let matched = matched(&document, selector, &mut Siblings::default());
        matched
            .into_iter()
            .filter_map(|id| Some(document.element(id)?.attribute("id")?.to_owned()))
            .collect()
    }

    /// The elements `selector` matches, in document order.
    fn matched(document: &Document, selector: &str, siblings: &mut Siblings) -> Vec<NodeId> {
        let positions = Positions::build(document);
        let list = parse_list(&component_values(selector)).unwrap();
        let mut context = Context {
            document,
            positions: &positions,
            siblings,
            quirks: document.in_quirks_mode(),
        };
        let mut found = Vec::new();
        for (id, _) in document.in_order() {
            if list.iter().any(|s| context.matches(s, id)) {
                found.push(id);
            }
        }
        found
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

    #[test]
    fn siblings_take_as_much_work_for_each_element_however_many_there_are() {
        let siblings = |count: usize| "<i class=a></i>".repeat(count);
        let inside = |count: usize| {
            let children = "<b></b>".repeat(count);
            format!("{}<p>{children}</p>", siblings(count))
        };
        let nested = (0..6).fold("i".to_owned(), |inner, _| format!(":not({inner}).z ~ i"));
        for (selector, page) in [
            // What is looked for is not there.
            ("z ~ .a".to_owned(), &siblings as &dyn Fn(usize) -> String),
            ("z".to_owned() + &" ~ .a".repeat(60), &siblings),
            ("z ~ .a + .a ~ .a".to_owned(), &siblings),
            ("z ~ p b".to_owned(), &inside),
            ("z ~ .a ~ p > b".to_owned(), &inside),
            // It is only at the very start.
            (":first-child ~ .a:not(.a)".to_owned(), &siblings),
            (":first-child ~ .a".to_owned(), &siblings),
            (":first-child ~ p b".to_owned(), &inside),
            // Each sibling looks at its own siblings.
            ("z:not(z ~ i) ~ i".to_owned(), &siblings),
            (":not(z ~ i).z ~ i".to_owned(), &siblings),
            (":not(:first-child ~ i).z ~ i".to_owned(), &siblings),
            (nested, &siblings),
        ] {
            let work = |count: usize| {
                let page = format!("<!DOCTYPE html><body>{}", page(count));
                let document = html::read(page.as_bytes()).document;
                let mut siblings = Siblings::default();
                matched(&document, &selector, &mut siblings);
                siblings.compared
            };
            // More siblings than the longest selector has parts.
            let (once, twice) = (work(250), work(500));
            assert!(twice < once * 5 / 2, "{selector}: {once} became {twice}");
        }
    }

    #[test]
    fn a_sibling_is_not_before_itself() {
        // The last element asks about the ones before it from the closest on, so what is
        // before the tenth is asked after it was found for those that follow it.
        let page = "<!DOCTYPE html><body>".to_owned()
            + &"<i></i>".repeat(9)
            + "<i class=b></i>"
            + &"<i></i>".repeat(9)
            + "<i id=x class=last></i>";
        assert_eq!(select(&page, "i:not(.b ~ i).b ~ .last"), ["x"]);
        assert!(select(&page, "i:not(.b ~ i).c ~ .last").is_empty());
    }

    #[test]
    fn more_searches_than_are_remembered_end_at_the_limit() {
        // Every element asks for more than is kept, so that it is forgotten each time.
        let selector = vec!["z ~ i"; 50].join(", ");
        let work = |count: usize, most: usize| {
            let page = format!("<!DOCTYPE html><body>{}", "<i></i>".repeat(count));
            let document = html::read(page.as_bytes()).document;
            let mut siblings = Siblings::with(most, 5_000);
            assert!(matched(&document, &selector, &mut siblings).is_empty());
            (siblings.compared, siblings.gave_up())
        };
        let ((once, _), (twice, gave_up)) = (work(200, 40), work(400, 40));
        assert!(gave_up);
        assert!(twice < once * 5 / 2, "{once} became {twice}");
        // With room for all of them the limit does not count.
        assert!(!work(400, 50).1);
    }

    /// Whether `element` matches the selector from `at` on, by trying everything.
    fn matches_plainly(
        context: &mut Context,
        selector: &Selector,
        at: usize,
        element: NodeId,
    ) -> bool {
        let document = context.document;
        let Some(found) = document.element(element) else {
            return false;
        };
        let fits = selector.compounds[at].0.iter().all(|simple| match simple {
            Simple::Not(list) => !list
                .iter()
                .any(|inner| matches_plainly(context, inner, 0, element)),
            simple => context.simple_matches(simple, element, found),
        });
        let Some(combinator) = selector.combinators.get(at) else {
            return fits;
        };
        let parent = |id: NodeId| document.nodes.get(id)?.parent;
        let before = |id: NodeId| {
            let earlier = |&id: &NodeId| document.nodes.get(id)?.previous_sibling;
            let mut earlier = std::iter::successors(earlier(&id), earlier);
            earlier.find(|&id| document.element(id).is_some())
        };
        let candidates: Vec<NodeId> = match combinator {
            Combinator::Child => parent(element).into_iter().collect(),
            Combinator::Descendant => {
                std::iter::successors(parent(element), |&id| parent(id)).collect()
            }
            Combinator::NextSibling => before(element).into_iter().collect(),
            Combinator::SubsequentSibling => {
                std::iter::successors(before(element), |&id| before(id)).collect()
            }
        };
        fits && candidates
            .into_iter()
            .any(|id| matches_plainly(context, selector, at + 1, id))
    }

    #[test]
    fn random_selectors_match_what_trying_everything_finds() {
        let mut state = 7_u32;
        let mut below = move |limit: usize| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as usize % limit
        };
        fn selector(below: &mut impl FnMut(usize) -> usize, depth: usize) -> String {
            let mut text = String::new();
            for part in 0..1 + below(4) {
                if part > 0 {
                    text += [" ~ ", " ~ ", " ~ ", " + ", " ", " > "][below(6)];
                }
                text += ["", "i", "p"][below(3)];
                text += [".a", ".b", ".c"][below(3)];
                text += ["", "", ":first-child", ":nth-child(3n)"][below(4)];
                if depth > 0 && below(3) == 0 {
                    text += &format!(":not({})", selector(below, depth - 1));
                }
            }
            text
        }
        let mut matches = 0;
        for _ in 0..60 {
            let mut page = "<!DOCTYPE html><body>".to_owned();
            let mut open = Vec::new();
            for _ in 0..60 {
                let name = ["i", "p", "div"][below(3)];
                let class = ["a", "b", "c", "a b", "d"][below(5)];
                page += &format!("<{name} class='{class}'>");
                match below(6) {
                    0 if open.len() < 4 && name != "p" => open.push(name),
                    _ => page += &format!("</{name}>"),
                }
                if below(12) == 0
                    && let Some(name) = open.pop()
                {
                    page += &format!("</{name}><!-- between -->text");
                }
            }
            let document = html::read(page.as_bytes()).document;
            let positions = Positions::build(&document);
            for _ in 0..40 {
                let text = selector(&mut below, 2);
                let list = parse_list(&component_values(&text)).unwrap();
                let mut siblings = Siblings::default();
                let mut context = Context {
                    document: &document,
                    positions: &positions,
                    siblings: &mut siblings,
                    quirks: false,
                };
                let plainly: Vec<NodeId> = document
                    .in_order()
                    .into_iter()
                    .map(|(id, _)| id)
                    .filter(|&id| matches_plainly(&mut context, &list[0], 0, id))
                    .collect();
                // Also when most of what was found is forgotten.
                for most in [MOST_SEARCHES, 2] {
                    let mut siblings = Siblings::with(most, usize::MAX);
                    let found = matched(&document, &text, &mut siblings);
                    assert_eq!(found, plainly, "{most}: {text}\n{page}");
                }
                matches += plainly.len();
            }
        }
        assert!(matches > 1_000, "{matches}");
    }
}
