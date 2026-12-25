//! Conditions of `@media` and `@supports`: `not`, `and`, `or` and brackets around
//! questions that each of the two rules has its own of.
//!
//! A page decides how deep brackets are nested, so what goes down into them goes no
//! deeper than [`MOST_DEPTH`].

use super::parser::{BlockKind, Sibling, Value, siblings};
use super::tokenizer::Token;

/// How deep brackets may be inside each other. What is deeper is a question nobody knows
/// the answer to.
pub const MOST_DEPTH: usize = 32;

/// A condition over questions of type `T`.
#[derive(Clone, Debug, PartialEq)]
pub enum Condition<T> {
    Is(T),
    Not(Box<Condition<T>>),
    All(Vec<Condition<T>>),
    Any(Vec<Condition<T>>),
}

/// Whether something is this word.
pub fn is_word(item: Sibling<'_>, word: &str) -> bool {
    matches!(item.0, Value::Token(Token::Ident(own)) if own.eq_ignore_ascii_case(word))
}

/// Without white space at its own level.
pub fn words(values: &[Value]) -> Vec<Sibling<'_>> {
    let all = siblings(values);
    all.filter(|(value, _)| !value.is_whitespace()).collect()
}

impl<T> Condition<T> {
    /// Reads a condition from its words. `ask` reads one question: brackets with what is
    /// in them, or a function. `None` if this is no condition.
    pub fn read(
        words: &[Sibling<'_>],
        ask: &mut impl FnMut(Sibling<'_>) -> Condition<T>,
    ) -> Option<Condition<T>> {
        Condition::read_at(words, ask, 0)
    }

    fn read_at(
        words: &[Sibling<'_>],
        ask: &mut impl FnMut(Sibling<'_>) -> Condition<T>,
        depth: usize,
    ) -> Option<Condition<T>> {
        if let [not, inside] = words
            && is_word(*not, "not")
        {
            let inside = Condition::in_brackets(*inside, ask, depth)?;
            return Some(Condition::Not(Box::new(inside)));
        }
        let (first, rest) = words.split_first()?;
        let first = Condition::in_brackets(*first, ask, depth)?;
        let Some(joined_by) = rest.first() else {
            return Some(first);
        };
        // Never both without brackets.
        let is_all = is_word(*joined_by, "and");
        let word = if is_all { "and" } else { "or" };
        let mut all = vec![first];
        for pair in rest.chunks(2) {
            let [joined_by, next] = pair else {
                return None;
            };
            if !is_word(*joined_by, word) {
                return None;
            }
            all.push(Condition::in_brackets(*next, ask, depth)?);
        }
        Some(if is_all {
            Condition::All(all)
        } else {
            Condition::Any(all)
        })
    }

    /// Reads a condition in brackets, or a question.
    fn in_brackets(
        item: Sibling<'_>,
        ask: &mut impl FnMut(Sibling<'_>) -> Condition<T>,
        depth: usize,
    ) -> Option<Condition<T>> {
        let (value, contents) = item;
        match value {
            Value::Block {
                kind: BlockKind::Paren,
                ..
            } => {
                let inside = words(contents);
                // Anything else starts with a word, or is a comparison with a function.
                let nests = inside.first().is_some_and(|first| {
                    let joins = |next: &Sibling<'_>| is_word(*next, "and") || is_word(*next, "or");
                    is_word(*first, "not")
                        || matches!(first.0, Value::Block { .. })
                        || (matches!(first.0, Value::Function { .. })
                            && inside.get(1).is_none_or(joins))
                });
                let nested = if nests && depth < MOST_DEPTH {
                    Condition::read_at(&inside, ask, depth + 1)
                } else {
                    None
                };
                Some(nested.unwrap_or_else(|| ask(item)))
            }
            Value::Function { .. } => Some(ask(item)),
            _ => None,
        }
    }

    /// How many conditions and questions it is made of.
    pub fn count(&self) -> usize {
        1 + match self {
            Condition::Is(_) => 0,
            Condition::Not(inside) => inside.count(),
            Condition::All(all) | Condition::Any(all) => all.iter().map(Condition::count).sum(),
        }
    }

    /// What it comes to when `answer` gives what each question does, `None` where that is
    /// not known.
    pub fn answer(&self, answer: &impl Fn(&T) -> Option<bool>) -> Option<bool> {
        match self {
            Condition::Is(question) => answer(question),
            Condition::Not(inside) => inside.answer(answer).map(|holds| !holds),
            Condition::All(all) => joined(all.iter().map(|c| c.answer(answer)), false),
            Condition::Any(any) => joined(any.iter().map(|c| c.answer(answer)), true),
        }
    }
}

/// One that is `decides` decides; without one, any that is not known leaves all unknown.
fn joined(answers: impl Iterator<Item = Option<bool>>, decides: bool) -> Option<bool> {
    let mut all = Some(!decides);
    for answer in answers {
        match answer {
            Some(holds) if holds == decides => return Some(decides),
            Some(_) => {}
            None => all = None,
        }
    }
    all
}
