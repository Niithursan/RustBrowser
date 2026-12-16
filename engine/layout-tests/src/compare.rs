//! Comparing the picture of a test with that of its reference.

use own_engine::Picture;
use serde::{Deserialize, Serialize};

/// How far two pictures may be apart and still count as the same: nothing,
/// unless the test says otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fuzz {
    /// The least and the most the furthest colour channel may differ by.
    pub channel: (u32, u32),
    /// How few and how many pixels may differ.
    pub pixels: (u32, u32),
}

impl Fuzz {
    /// Reads what a `<meta name=fuzzy>` allows, such as
    /// `maxDifference=0-1;totalPixels=0-10`.
    pub fn read(text: &str) -> Option<Fuzz> {
        let mut named = (None, None);
        let mut unnamed = Vec::new();
        for part in text.split(';') {
            let (name, range) = match part.split_once('=') {
                Some((name, range)) => (Some(name.trim()), range),
                None => (None, part),
            };
            let (least, most) = range.split_once('-').unwrap_or((range, range));
            let range = (least.trim().parse().ok()?, most.trim().parse().ok()?);
            match name {
                Some("maxDifference") => named.0 = Some(range),
                Some("totalPixels") => named.1 = Some(range),
                Some(_) => return None,
                None => unnamed.push(range),
            }
        }
        let mut unnamed = unnamed.into_iter();
        Some(Fuzz {
            channel: named.0.or_else(|| unnamed.next())?,
            pixels: named.1.or_else(|| unnamed.next())?,
        })
    }

    /// Whether two pictures this far apart count as the same. As in
    /// web-platform-tests' own runner, identical ones do unless the test says
    /// that some difference has to be there.
    pub fn allows(self, difference: Difference) -> bool {
        let Difference { channel, pixels } = difference;
        let within = |(least, most): (u32, u32), value| (least..=most).contains(&value);
        (pixels == 0 && (self.pixels.0 == 0 || self.channel.0 == 0))
            || (within(self.channel, channel) && within(self.pixels, pixels))
    }
}

/// How far two pictures are apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Difference {
    /// The largest difference in one colour channel.
    pub channel: u32,
    /// How many pixels are not the same.
    pub pixels: u32,
}

/// The difference between two pictures of the same size.
pub fn difference(a: &Picture, b: &Picture) -> Difference {
    let mut difference = Difference::default();
    if a.pixels() == b.pixels() {
        return difference;
    }
    for (a, b) in a.pixels().chunks(4).zip(b.pixels().chunks(4)) {
        if a != b {
            difference.pixels += 1;
            let furthest = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max();
            difference.channel = difference.channel.max(furthest.unwrap_or(0).into());
        }
    }
    difference
}

/// Whether nothing was drawn: every pixel is white.
pub fn is_blank(picture: &Picture) -> bool {
    picture.pixels().iter().all(|&byte| byte == 255)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fuzz(channel: (u32, u32), pixels: (u32, u32)) -> Option<Fuzz> {
        Some(Fuzz { channel, pixels })
    }

    #[test]
    fn allowed_differences_are_read_in_every_form() {
        assert_eq!(Fuzz::read("0-1;0-15"), fuzz((0, 1), (0, 15)));
        assert_eq!(Fuzz::read("2;300"), fuzz((2, 2), (300, 300)));
        assert_eq!(
            Fuzz::read("totalPixels = 0-9; maxDifference=1-2"),
            fuzz((1, 2), (0, 9))
        );
        assert_eq!(Fuzz::read("totalPixels=5;3"), fuzz((3, 3), (5, 5)));
        for broken in ["", "1", "a;b", "x=1;2"] {
            assert_eq!(Fuzz::read(broken), None, "{broken}");
        }
    }

    #[test]
    fn a_difference_counts_only_past_what_is_allowed() {
        let apart = |channel, pixels| Difference { channel, pixels };
        let exact = Fuzz::default();
        assert!(exact.allows(apart(0, 0)));
        assert!(!exact.allows(apart(1, 1)));
        let some = Fuzz::read("0-2;0-10").unwrap();
        assert!(some.allows(apart(0, 0)) && some.allows(apart(2, 10)));
        assert!(!some.allows(apart(3, 10)) && !some.allows(apart(2, 11)));
        // Some difference has to be there.
        let must = Fuzz::read("1-2;1-10").unwrap();
        assert!(!must.allows(apart(0, 0)) && must.allows(apart(1, 1)));
    }
}
