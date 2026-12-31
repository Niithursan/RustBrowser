//! Selectors, as milestone 1 supports them: type and universal selectors,
//! classes, IDs, attribute selectors (all six kinds, with the `i` and `s`
//! flags), the four combinators, `:root`, `:empty`, `:link`, `:not()` with a
//! selector list, the `:first-child` and `:nth-child()` family, the states of
//! form controls that the HTML says, and the `::before` and `::after`
//! pseudo-elements. What a person does to an element, such as `:hover`, is
//! read too and never matches, so that the rest of a rule's list counts.
//!
//! Anything else makes the selector unsupported: the rule it belongs to is
//! dropped, as an invalid selector would be, and the reason goes on the page's
//! list of what it ignored. Namespace prefixes, `:nth-child(... of S)`, and
//! every other pseudo-class and pseudo-element are unsupported.

use super::parser::{BlockKind, Value, an_plus_b, siblings};
use super::tokenizer::Token;

/// `:not()` inside `:not()` nests at most this deep; reading and matching
/// recurse once per level, so the depth never depends on the page.
const MAX_NOT_DEPTH: usize = 8;
/// A selector has at most this many compound selectors; matching recurses
/// once per combinator.
pub const MAX_COMPOUNDS: usize = 64;
/// A rule has at most this many selectors: they are all read before any is kept, and take
/// many times the memory of what is written.
const MAX_SELECTORS: usize = 100_000;
/// What a rule with more is named.
pub const TOO_MANY: &str = "list of too many selectors";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PseudoElement {
    Before,
    After,
    /// A list item's marker. No selector names it yet, so it only takes after
    /// its list item, which can be an element or its `::before` or `::after`.
    Marker,
    MarkerOfBefore,
    MarkerOfAfter,
    /// What stands for an `<img>` whose picture is not there: an icon, the words
    /// the element has for it, and a frame. No selector names these.
    PictureIcon,
    PictureText,
    PictureFrame,
    /// What a form control or an `<option>` says instead of what is in it, the
    /// link to an embedded page, and the button of a file field. No selector names these.
    Label,
    FileButton,
    /// The box around text right inside a flex container or a grid, which can be an element or
    /// its `::before` or `::after`. No selector names it.
    TextItem,
    TextItemOfBefore,
    TextItemOfAfter,
    /// A box that a table needs and the page left out, in the element or its
    /// `::before` or `::after`. No selector names it.
    Missing(MissingPart, Holder),
}

/// The boxes of a table that are made where the page has none (CSS 2 section
/// 17.2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MissingPart {
    Table,
    InlineTable,
    Group,
    Row,
    Cell,
}

/// What a missing part is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Holder {
    Element,
    Before,
    After,
}

impl PseudoElement {
    /// The marker of an element, or of its `::before` or `::after`.
    pub fn marker_of(item: Option<PseudoElement>) -> PseudoElement {
        match item {
            Some(PseudoElement::Before) => PseudoElement::MarkerOfBefore,
            Some(PseudoElement::After) => PseudoElement::MarkerOfAfter,
            _ => PseudoElement::Marker,
        }
    }

    /// A missing part in `holder`: an element, its `::before` or `::after`, or
    /// another part that was missing there.
    pub fn missing(part: MissingPart, holder: Option<PseudoElement>) -> PseudoElement {
        let holder = match holder {
            Some(PseudoElement::Before) => Holder::Before,
            Some(PseudoElement::After) => Holder::After,
            Some(PseudoElement::Missing(_, holder)) => holder,
            _ => Holder::Element,
        };
        PseudoElement::Missing(part, holder)
    }

    /// The box around text in a flex container or a grid.
    pub fn text_item_of(container: Option<PseudoElement>) -> PseudoElement {
        match container {
            Some(PseudoElement::Before) => PseudoElement::TextItemOfBefore,
            Some(PseudoElement::After) => PseudoElement::TextItemOfAfter,
            _ => PseudoElement::TextItem,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combinator {
    /// Whitespace.
    Descendant,
    /// `>`
    Child,
    /// `+`
    NextSibling,
    /// `~`
    SubsequentSibling,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttributeOperator {
    /// `=`
    Equals,
    /// `~=`
    Includes,
    /// `|=`
    DashMatch,
    /// `^=`
    Prefix,
    /// `$=`
    Suffix,
    /// `*=`
    Substring,
}

/// How an attribute value is compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseRule {
    /// As the document language says: HTML lists attributes whose values
    /// compare without regard to ASCII case.
    Default,
    /// The `i` flag.
    Insensitive,
    /// The `s` flag.
    Sensitive,
}

/// Which positions `:nth-child()` and its family count among.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NthKind {
    /// Among element siblings, from the first.
    Child,
    /// Among element siblings, from the last.
    LastChild,
    /// Among siblings of the same type, from the first.
    OfType,
    /// Among siblings of the same type, from the last.
    LastOfType,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Name {
    /// As written, for elements outside HTML.
    pub written: String,
    /// In ASCII lower case, for HTML elements and attributes.
    pub lower: String,
}

impl Name {
    fn new(written: &str) -> Self {
        Name {
            written: written.to_owned(),
            lower: written.to_ascii_lowercase(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Simple {
    Type(Name),
    Id(String),
    Class(String),
    Attribute {
        name: Name,
        test: Option<(AttributeOperator, String)>,
        case: CaseRule,
    },
    Root,
    Empty,
    Link,
    /// Matches positions `a * n + b` for some `n >= 0`, counted from 1.
    Nth {
        kind: NthKind,
        a: i32,
        b: i32,
    },
    Not(Vec<Selector>),
    State(State),
    /// `:hover` and the like: nothing on a page is ever in such a state here.
    Never,
}

/// What the HTML says about a form control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Checked,
    Disabled,
    Enabled,
}

/// Simple selectors that must all match one element. The universal selector
/// adds nothing, so a compound made only of it is empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compound(pub Vec<Simple>);

/// One complex selector, kept from right to left for matching.
#[derive(Clone, Debug, PartialEq)]
pub struct Selector {
    /// `compounds[0]` is the subject; each next one is further left.
    pub compounds: Vec<Compound>,
    /// `combinators[i]` joins `compounds[i]` to `compounds[i + 1]`.
    pub combinators: Vec<Combinator>,
    pub pseudo_element: Option<PseudoElement>,
    pub specificity: u32,
}

impl Selector {
    pub fn subject(&self) -> &Compound {
        // A selector always has at least one compound.
        &self.compounds[0]
    }

    /// Whether it needs something that no element ever is.
    pub fn never_matches(&self) -> bool {
        self.compounds
            .iter()
            .any(|compound| compound.0.contains(&Simple::Never))
    }
}

/// Packs (IDs, classes and the like, types) so that comparing the numbers
/// compares specificity; each count stops at 1023.
pub fn specificity(ids: u32, classes: u32, types: u32) -> u32 {
    (ids.min(1023) << 20) | (classes.min(1023) << 10) | types.min(1023)
}

fn unpack(specificity: u32) -> (u32, u32, u32) {
    (
        specificity >> 20,
        (specificity >> 10) & 1023,
        specificity & 1023,
    )
}

/// Why a selector list was not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unsupported {
    /// Not a selector at all.
    Invalid,
    /// A selector the engine does not support, named for the developer list.
    Feature(String),
}

/// Reads a rule's prelude as a selector list.
pub fn parse_list(prelude: &[Value]) -> Result<Vec<Selector>, Unsupported> {
    let commas = prelude.iter();
    let commas = commas.filter(|value| matches!(value, Value::Token(Token::Comma)));
    if commas.count() >= MAX_SELECTORS {
        return Err(Unsupported::Feature(TOO_MANY.into()));
    }
    parse_list_at(prelude, 0, true)
}

fn parse_list_at(
    values: &[Value],
    depth: usize,
    allow_pseudo_element: bool,
) -> Result<Vec<Selector>, Unsupported> {
    let mut list = Vec::new();
    let mut part = Vec::new();
    let items: Vec<(&Value, &[Value])> = siblings(values).collect();
    for item in items {
        if matches!(item.0, Value::Token(Token::Comma)) {
            list.push(complex(&part, depth, allow_pseudo_element)?);
            part.clear();
        } else {
            part.push(item);
        }
    }
    list.push(complex(&part, depth, allow_pseudo_element)?);
    Ok(list)
}

type Items<'v> = [(&'v Value, &'v [Value])];

fn is_whitespace(item: &(&Value, &[Value])) -> bool {
    item.0.is_whitespace()
}

fn combinator_of(item: &(&Value, &[Value])) -> Option<Combinator> {
    match item.0 {
        Value::Token(Token::Delim('>')) => Some(Combinator::Child),
        Value::Token(Token::Delim('+')) => Some(Combinator::NextSibling),
        Value::Token(Token::Delim('~')) => Some(Combinator::SubsequentSibling),
        _ => None,
    }
}

/// One complex selector from its items, whitespace around it allowed.
fn complex(
    items: &Items,
    depth: usize,
    allow_pseudo_element: bool,
) -> Result<Selector, Unsupported> {
    let mut start = 0;
    let mut end = items.len();
    while start < end && is_whitespace(&items[start]) {
        start += 1;
    }
    while end > start && is_whitespace(&items[end - 1]) {
        end -= 1;
    }
    let items = &items[start..end];
    if items.is_empty() {
        return Err(Unsupported::Invalid);
    }
    // Left to right first; reversed at the end.
    let mut compounds = Vec::new();
    let mut combinators = Vec::new();
    let mut pseudo_element = None;
    let mut at = 0;
    loop {
        if pseudo_element.is_some() {
            // Nothing may follow a pseudo-element.
            return Err(Unsupported::Invalid);
        }
        let (compound, element, next) = compound(items, at, depth)?;
        if element.is_some() && !allow_pseudo_element {
            return Err(Unsupported::Invalid);
        }
        pseudo_element = element;
        compounds.push(compound);
        at = next;
        if at >= items.len() {
            break;
        }
        // A combinator: whitespace, a delimiter, or both.
        let mut combinator = None;
        while at < items.len() {
            if is_whitespace(&items[at]) {
                combinator.get_or_insert(Combinator::Descendant);
                at += 1;
            } else if let Some(found) = combinator_of(&items[at]) {
                if matches!(combinator, Some(c) if c != Combinator::Descendant) {
                    return Err(Unsupported::Invalid);
                }
                combinator = Some(found);
                at += 1;
            } else {
                break;
            }
        }
        let Some(combinator) = combinator else {
            return Err(Unsupported::Invalid);
        };
        if at >= items.len() {
            return Err(Unsupported::Invalid);
        }
        combinators.push(combinator);
        if compounds.len() >= MAX_COMPOUNDS {
            return Err(Unsupported::Feature(format!(
                "selectors of more than {MAX_COMPOUNDS} parts"
            )));
        }
    }
    compounds.reverse();
    combinators.reverse();
    let (mut ids, mut classes, mut types) = (0, 0, 0);
    for compound in &compounds {
        for simple in &compound.0 {
            match simple {
                Simple::Id(_) => ids += 1,
                Simple::Type(_) => types += 1,
                Simple::Not(list) => {
                    let most = list.iter().map(|s| s.specificity).max().unwrap_or(0);
                    let (a, b, c) = unpack(most);
                    ids += a;
                    classes += b;
                    types += c;
                }
                _ => classes += 1,
            }
        }
    }
    if pseudo_element.is_some() {
        types += 1;
    }
    Ok(Selector {
        compounds,
        combinators,
        pseudo_element,
        specificity: specificity(ids, classes, types),
    })
}

/// One compound selector starting at `at`: what it requires, its
/// pseudo-element, and where it ends.
fn compound(
    items: &Items,
    mut at: usize,
    depth: usize,
) -> Result<(Compound, Option<PseudoElement>, usize), Unsupported> {
    let mut simple = Vec::new();
    let mut pseudo_element = None;
    let start = at;
    // A type or universal selector may come first.
    match items.get(at).map(|item| item.0) {
        Some(Value::Token(Token::Ident(name))) => {
            if is_namespace_bar(items.get(at + 1)) {
                return Err(Unsupported::Feature("namespace prefixes".to_owned()));
            }
            simple.push(Simple::Type(Name::new(name)));
            at += 1;
        }
        Some(Value::Token(Token::Delim('*'))) => {
            if is_namespace_bar(items.get(at + 1)) {
                return Err(Unsupported::Feature("namespace prefixes".to_owned()));
            }
            at += 1;
        }
        Some(Value::Token(Token::Delim('|'))) => {
            return Err(Unsupported::Feature("namespace prefixes".to_owned()));
        }
        _ => {}
    }
    while let Some(&(value, contents)) = items.get(at) {
        if pseudo_element.is_some() {
            // Only what a person does to it may follow a pseudo-element.
            let action = match (value, items.get(at + 1).map(|i| i.0)) {
                (Value::Token(Token::Colon), Some(Value::Token(Token::Ident(name)))) => {
                    is_user_action(&name.to_ascii_lowercase())
                }
                _ => false,
            };
            if !action {
                break;
            }
            simple.push(Simple::Never);
            at += 2;
            continue;
        }
        match value {
            Value::Token(Token::Hash { value, id: true }) => {
                simple.push(Simple::Id(value.clone()));
                at += 1;
            }
            Value::Token(Token::Delim('.')) => match items.get(at + 1).map(|i| i.0) {
                Some(Value::Token(Token::Ident(name))) => {
                    simple.push(Simple::Class(name.clone()));
                    at += 2;
                }
                _ => return Err(Unsupported::Invalid),
            },
            Value::Block {
                kind: BlockKind::Square,
                ..
            } => {
                simple.push(attribute(contents)?);
                at += 1;
            }
            Value::Token(Token::Colon) => {
                let double = matches!(
                    items.get(at + 1).map(|i| i.0),
                    Some(Value::Token(Token::Colon))
                );
                let name_at = if double { at + 2 } else { at + 1 };
                let Some(&(name_value, arguments)) = items.get(name_at) else {
                    return Err(Unsupported::Invalid);
                };
                at = name_at + 1;
                match name_value {
                    Value::Token(Token::Ident(name)) => {
                        let lower = name.to_ascii_lowercase();
                        if double {
                            pseudo_element = Some(pseudo_element_named(&lower)?);
                        } else if lower == "before" || lower == "after" {
                            // CSS 2's single-colon forms.
                            pseudo_element = Some(pseudo_element_named(&lower)?);
                        } else {
                            simple.extend(pseudo_class(&lower)?);
                        }
                    }
                    Value::Function { name, .. } if !double => {
                        simple.push(functional_pseudo_class(
                            &name.to_ascii_lowercase(),
                            arguments,
                            depth,
                        )?);
                    }
                    Value::Function { name, .. } => {
                        return Err(Unsupported::Feature(format!(
                            "::{}()",
                            name.to_ascii_lowercase()
                        )));
                    }
                    _ => return Err(Unsupported::Invalid),
                }
            }
            _ => break,
        }
    }
    if at == start {
        return Err(Unsupported::Invalid);
    }
    Ok((Compound(simple), pseudo_element, at))
}

fn is_namespace_bar(item: Option<&(&Value, &[Value])>) -> bool {
    matches!(item.map(|i| i.0), Some(Value::Token(Token::Delim('|'))))
}

fn pseudo_element_named(lower: &str) -> Result<PseudoElement, Unsupported> {
    match lower {
        "before" => Ok(PseudoElement::Before),
        "after" => Ok(PseudoElement::After),
        _ => Err(Unsupported::Feature(format!("::{lower}"))),
    }
}

fn nth(kind: NthKind, a: i32, b: i32) -> Simple {
    Simple::Nth { kind, a, b }
}

/// The pseudo-classes for what a person does to an element.
fn is_user_action(lower: &str) -> bool {
    matches!(
        lower,
        "hover" | "active" | "focus" | "focus-visible" | "focus-within"
    )
}

fn pseudo_class(lower: &str) -> Result<Vec<Simple>, Unsupported> {
    Ok(match lower {
        _ if is_user_action(lower) => vec![Simple::Never],
        // Which links were visited is nothing a page may find out, and the part of a page
        // that its address names has no look of its own yet.
        "visited" | "target" => vec![Simple::Never],
        "checked" => vec![Simple::State(State::Checked)],
        "disabled" => vec![Simple::State(State::Disabled)],
        "enabled" => vec![Simple::State(State::Enabled)],
        "root" => vec![Simple::Root],
        "empty" => vec![Simple::Empty],
        "link" | "any-link" => vec![Simple::Link],
        "first-child" => vec![nth(NthKind::Child, 0, 1)],
        "last-child" => vec![nth(NthKind::LastChild, 0, 1)],
        "only-child" => vec![nth(NthKind::Child, 0, 1), nth(NthKind::LastChild, 0, 1)],
        "first-of-type" => vec![nth(NthKind::OfType, 0, 1)],
        "last-of-type" => vec![nth(NthKind::LastOfType, 0, 1)],
        "only-of-type" => vec![nth(NthKind::OfType, 0, 1), nth(NthKind::LastOfType, 0, 1)],
        _ => return Err(Unsupported::Feature(format!(":{lower}"))),
    })
}

fn functional_pseudo_class(
    lower: &str,
    arguments: &[Value],
    depth: usize,
) -> Result<Simple, Unsupported> {
    let kind = match lower {
        "nth-child" => NthKind::Child,
        "nth-last-child" => NthKind::LastChild,
        "nth-of-type" => NthKind::OfType,
        "nth-last-of-type" => NthKind::LastOfType,
        "not" => {
            if depth + 1 > MAX_NOT_DEPTH {
                return Err(Unsupported::Feature(format!(
                    ":not() nested more than {MAX_NOT_DEPTH} deep"
                )));
            }
            return Ok(Simple::Not(parse_list_at(arguments, depth + 1, false)?));
        }
        _ => return Err(Unsupported::Feature(format!(":{lower}()"))),
    };
    if let Some((a, b)) = an_plus_b(arguments) {
        return Ok(nth(kind, a, b));
    }
    let has_of = siblings(arguments)
        .any(|(v, _)| matches!(v, Value::Token(Token::Ident(w)) if w.eq_ignore_ascii_case("of")));
    if has_of && matches!(kind, NthKind::Child | NthKind::LastChild) {
        return Err(Unsupported::Feature(format!(":{lower}(... of S)")));
    }
    Err(Unsupported::Invalid)
}

/// An attribute selector from the contents of its `[]`.
fn attribute(contents: &[Value]) -> Result<Simple, Unsupported> {
    let items: Vec<(&Value, &[Value])> = siblings(contents)
        .filter(|item| !is_whitespace(item))
        .collect();
    let name = match items.first().map(|i| i.0) {
        Some(Value::Token(Token::Ident(name))) => name,
        Some(Value::Token(Token::Delim('|' | '*'))) => {
            return Err(Unsupported::Feature("namespace prefixes".to_owned()));
        }
        _ => return Err(Unsupported::Invalid),
    };
    if is_namespace_bar(items.get(1)) {
        return Err(Unsupported::Feature("namespace prefixes".to_owned()));
    }
    let name = Name::new(name);
    if items.len() == 1 {
        return Ok(Simple::Attribute {
            name,
            test: None,
            case: CaseRule::Default,
        });
    }
    // `=` is a delimiter; the others are one token each.
    let (operator, value_at) = match items[1].0 {
        Value::Token(Token::Delim('=')) => (AttributeOperator::Equals, 2),
        Value::Token(Token::IncludeMatch) => (AttributeOperator::Includes, 2),
        Value::Token(Token::DashMatch) => (AttributeOperator::DashMatch, 2),
        Value::Token(Token::PrefixMatch) => (AttributeOperator::Prefix, 2),
        Value::Token(Token::SuffixMatch) => (AttributeOperator::Suffix, 2),
        Value::Token(Token::SubstringMatch) => (AttributeOperator::Substring, 2),
        _ => return Err(Unsupported::Invalid),
    };
    let value = match items.get(value_at).map(|i| i.0) {
        Some(Value::Token(Token::Ident(v))) => v.clone(),
        Some(Value::Token(Token::String { value, .. })) => value.clone(),
        _ => return Err(Unsupported::Invalid),
    };
    let case = match items.get(value_at + 1).map(|i| i.0) {
        None => CaseRule::Default,
        Some(Value::Token(Token::Ident(flag))) if flag.eq_ignore_ascii_case("i") => {
            CaseRule::Insensitive
        }
        Some(Value::Token(Token::Ident(flag))) if flag.eq_ignore_ascii_case("s") => {
            CaseRule::Sensitive
        }
        _ => return Err(Unsupported::Invalid),
    };
    if items.len() > value_at + 1 + usize::from(case != CaseRule::Default) {
        return Err(Unsupported::Invalid);
    }
    Ok(Simple::Attribute {
        name,
        test: Some((operator, value)),
        case,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::parser::component_values;

    fn read(text: &str) -> Result<Vec<Selector>, Unsupported> {
        parse_list(&component_values(text))
    }

    fn spec(text: &str) -> (u32, u32, u32) {
        let list = read(text).unwrap();
        unpack(list[0].specificity)
    }

    #[test]
    fn specificity_follows_the_standard() {
        assert_eq!(spec("*"), (0, 0, 0));
        assert_eq!(spec("li"), (0, 0, 1));
        assert_eq!(spec("ul li"), (0, 0, 2));
        assert_eq!(spec("ul ol+li"), (0, 0, 3));
        assert_eq!(spec("h1 + *[rel=up]"), (0, 1, 1));
        assert_eq!(spec("ul ol li.red"), (0, 1, 3));
        assert_eq!(spec("li.red.level"), (0, 2, 1));
        assert_eq!(spec("#x34y"), (1, 0, 0));
        assert_eq!(spec("#s12:not(FOO)"), (1, 0, 1));
        assert_eq!(spec(":not(.a, #b)"), (1, 0, 0));
        assert_eq!(spec("p::before"), (0, 0, 2));
        assert_eq!(spec("p:before"), (0, 0, 2));
        assert_eq!(spec("li:nth-child(2n+1)"), (0, 1, 1));
    }

    #[test]
    fn compounds_and_combinators_are_kept_right_to_left() {
        let list = read("div > p.a + em ~ b i").unwrap();
        let s = &list[0];
        assert_eq!(s.compounds.len(), 5);
        assert_eq!(
            s.combinators,
            [
                Combinator::Descendant,
                Combinator::SubsequentSibling,
                Combinator::NextSibling,
                Combinator::Child
            ]
        );
        assert_eq!(s.subject().0, [Simple::Type(Name::new("i"))]);
    }

    #[test]
    fn attribute_selectors_read_all_forms() {
        let list = read("[a][b=c][d~='e'][f|=g i][h^=\"\" s][j$=k][l*=m]").unwrap();
        assert_eq!(list[0].compounds[0].0.len(), 7);
        assert!(matches!(
            &list[0].compounds[0].0[3],
            Simple::Attribute { case: CaseRule::Insensitive, test: Some((AttributeOperator::DashMatch, v)), .. } if v == "g"
        ));
        assert_eq!(read("[a=b c]"), Err(Unsupported::Invalid));
        assert_eq!(read("[=b]"), Err(Unsupported::Invalid));
    }

    #[test]
    fn unsupported_selectors_say_what_they_needed() {
        let feature = |text: &str| match read(text) {
            Err(Unsupported::Feature(name)) => name,
            other => panic!("{text}: {other:?}"),
        };
        assert_eq!(feature("a:future"), ":future");
        assert_eq!(feature("p::first-line"), "::first-line");
        assert_eq!(feature("svg|rect"), "namespace prefixes");
        assert_eq!(feature("[xlink|href]"), "namespace prefixes");
        assert_eq!(feature(":is(a)"), ":is()");
        assert_eq!(feature("li:nth-child(2 of .x)"), ":nth-child(... of S)");
        let deep = ":not(".repeat(9) + "a" + &")".repeat(9);
        assert!(feature(&deep).contains("nested"));
    }

    #[test]
    fn invalid_selectors_are_refused() {
        for text in [
            "",
            "a,",
            ",a",
            "a >",
            "> a",
            "a > > b",
            ".",
            "#1a",
            "p::before span",
            "p::before::after",
            "p::before:hover span",
            "p::before:checked",
            "p::before:visited",
            ":not(p::before)",
            ":nth-child(x)",
            "a b {",
        ] {
            assert!(read(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn only_what_a_person_does_may_follow_a_pseudo_element() {
        let list = read("p::before:hover, p:after:FOCUS:active").unwrap();
        assert_eq!(list[0].pseudo_element, Some(PseudoElement::Before));
        assert_eq!(list[1].pseudo_element, Some(PseudoElement::After));
        assert!(list.iter().all(Selector::never_matches));
        assert_eq!(spec("p::before:hover"), (0, 1, 2));
        assert!(!read("p:not(:hover)").unwrap()[0].never_matches());
    }

    #[test]
    fn whitespace_around_combinators_and_lists_is_allowed() {
        let list = read("  a  >  b , c+d  ").unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].combinators, [Combinator::Child]);
        assert_eq!(list[1].combinators, [Combinator::NextSibling]);
    }

    #[test]
    fn long_selectors_are_refused_without_deep_recursion() {
        let long = "a ".repeat(MAX_COMPOUNDS + 1);
        assert!(matches!(read(&long), Err(Unsupported::Feature(_))));
        let fine = "a ".repeat(MAX_COMPOUNDS);
        assert_eq!(read(&fine).unwrap()[0].compounds.len(), MAX_COMPOUNDS);
    }
}
