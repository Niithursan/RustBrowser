//! What a site asks of programs in its `robots.txt` (RFC 9309, and the older
//! `Crawl-delay`).

use std::time::Duration;

/// The rules for programs the file does not name, as ours is not known to any site.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Robots {
    /// Whether a path that matches may be asked for.
    rules: Vec<(bool, String)>,
    pub delay: Option<Duration>,
}

impl Robots {
    pub fn read(text: &str) -> Robots {
        let mut robots = Robots::default();
        let (mut for_us, mut naming) = (false, false);
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or_default();
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();
            let name = name.trim().to_ascii_lowercase();
            if name == "user-agent" {
                // Several names in a row share the rules that follow them.
                for_us = (naming && for_us) || value == "*";
                naming = true;
                continue;
            }
            naming = false;
            match name.as_str() {
                "allow" | "disallow" if for_us && !value.is_empty() => {
                    robots.rules.push((name == "allow", value.to_owned()));
                }
                "crawl-delay" if for_us => {
                    let seconds = value.parse().ok();
                    let delay = seconds.and_then(|s| Duration::try_from_secs_f64(s).ok());
                    robots.delay = delay.or(robots.delay);
                }
                _ => {}
            }
        }
        robots
    }

    /// Whether this path, with its query, may be asked for. The longest rule that matches
    /// decides, and of two as long the one that allows.
    pub fn allows(&self, path: &str) -> bool {
        let matching = self.rules.iter().filter(|(_, rule)| matches(rule, path));
        let longest = matching.max_by_key(|(allowed, rule)| (rule.len(), *allowed));
        longest.is_none_or(|(allowed, _)| *allowed)
    }
}

/// `*` stands for anything, and `$` at the end for the end of the path.
fn matches(rule: &str, path: &str) -> bool {
    let (rule, to_the_end) = match rule.strip_suffix('$') {
        Some(rule) => (rule, true),
        None => (rule, false),
    };
    let mut parts = rule.split('*');
    let Some(mut rest) = parts.next().and_then(|first| path.strip_prefix(first)) else {
        return false;
    };
    let mut parts = parts.peekable();
    if parts.peek().is_none() {
        return !to_the_end || rest.is_empty();
    }
    while let Some(part) = parts.next() {
        if to_the_end && parts.peek().is_none() {
            return rest.ends_with(part);
        }
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_rule_that_matches_decides() {
        let robots = Robots::read(
            "User-agent: Named\nDisallow: /\n\nUser-Agent: Other\nuser-agent: *\n\
             Allow: /w/load.php?\nDisallow: /w/ # scripts\nDisallow: /*/print$\nDisallow:\n\
             Crawl-delay: 30\n\nUser-agent: Last\nDisallow: /wiki/\nCrawl-delay: 1\n",
        );
        assert_eq!(robots.delay, Some(Duration::from_secs(30)));
        for (path, allowed) in [
            ("/", true),
            ("/wiki/Japan", true),
            ("/w/index.php?title=Japan", false),
            ("/w/load.php?lang=en", true),
            ("/a/b/print", false),
            ("/a/b/print?x", true),
        ] {
            assert_eq!(robots.allows(path), allowed, "{path}");
        }
    }

    #[test]
    fn without_rules_everything_is_allowed() {
        for text in [
            "",
            "<html>Not found</html>",
            "User-agent: Named\nDisallow: /",
        ] {
            assert_eq!(Robots::read(text), Robots::default());
            assert!(Robots::read(text).allows("/any"));
        }
        assert!(!Robots::read("User-agent: *\nDisallow: /").allows("/any"));
    }
}
