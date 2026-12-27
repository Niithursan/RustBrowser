//! `transform`, of which only moving is supported: a list with anything else in it, such as
//! a rotation, is not valid here, so what the page says besides counts.

use super::Size;
use super::values::{Declared, Length, length};
use crate::css::parser::{Sibling, Value, siblings};
use crate::css::tokenizer::Token;

/// The most functions in one list. More is not supported, as every element would have to
/// add them up.
const MOST_MOVES: usize = 16;

/// How far a box moves to the right and down, one after the other. A percentage is of its
/// own border box.
#[derive(Clone, Debug)]
pub struct Moves(pub Vec<[Size; 2]>);

impl Moves {
    /// Tells them apart once their sizes are kept ([`super::Styles`]).
    pub fn key(&self) -> Vec<[[u32; 2]; 2]> {
        let one = |by: &[Size; 2]| by.each_ref().map(Size::bits);
        self.0.iter().map(one).collect()
    }

    /// How far a box of this size moves.
    pub fn of(&self, [width, height]: [f32; 2]) -> [f32; 2] {
        self.0.iter().fold([0.0; 2], |[right, down], [x, y]| {
            [right + x.resolve(width), down + y.resolve(height)]
        })
    }
}

pub fn read(values: &[Sibling<'_>]) -> Option<Declared> {
    if let [(value, _)] = values
        && matches!(value, Value::Token(Token::Ident(word)) if word.eq_ignore_ascii_case("none"))
    {
        return Some(Declared::Moves(None));
    }
    if values.is_empty() || values.len() > MOST_MOVES {
        return None;
    }
    let moves = values.iter().map(|value| one(*value));
    Some(Declared::Moves(Some(moves.collect::<Option<_>>()?)))
}

fn one((value, inner): Sibling<'_>) -> Option<[Length; 2]> {
    let Value::Function { name, .. } = value else {
        return None;
    };
    let items: Vec<Sibling<'_>> = siblings(inner)
        .filter(|(value, _)| !value.is_whitespace())
        .collect();
    let mut lengths = Vec::with_capacity(3);
    for argument in items.split(|(value, _)| matches!(value, Value::Token(Token::Comma))) {
        let [only] = argument else {
            return None;
        };
        lengths.push(length(*only)?);
    }
    const NONE: Length = Length::Px(0.0);
    let mut lengths = lengths.into_iter();
    let (first, second, third) = (lengths.next()?, lengths.next(), lengths.next());
    Some(match (name.to_ascii_lowercase().as_str(), second, third) {
        ("translate", down, None) => [first, down.unwrap_or(NONE)],
        ("translatex", None, None) => [first, NONE],
        ("translatey", None, None) => [NONE, first],
        // Toward the person or away changes nothing without a perspective.
        ("translatez", None, None) if !first.has_percentage() => [NONE, NONE],
        ("translate3d", Some(down), Some(near)) if !near.has_percentage() => [first, down],
        _ => return None,
    })
}
