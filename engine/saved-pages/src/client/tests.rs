use super::*;

/// Address, status, headers and contents. The same address again answers the next time.
type Answers = Vec<(
    &'static str,
    u16,
    Vec<(&'static str, &'static str)>,
    &'static str,
)>;

/// A site of our own, with what was asked of it and the pauses in between.
#[derive(Default)]
struct Site {
    answers: Answers,
    asked: Vec<String>,
    paused: Vec<Duration>,
}

impl Network for Site {
    fn fetch(&mut self, request: &Request) -> Result<(Answer, Vec<u8>), String> {
        let address = format!("{}{}", request.host, request.target);
        let times = self.asked.iter().filter(|other| **other == address).count();
        self.asked.push(address.clone());
        let mut answers = self.answers.iter().filter(|(other, ..)| *other == address);
        let Some((_, status, headers, contents)) = answers.nth(times) else {
            return Ok((
                Answer {
                    status: 404,
                    headers: vec![],
                },
                vec![],
            ));
        };
        let headers = headers.iter();
        let headers = headers
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect();
        Ok((
            Answer {
                status: *status,
                headers,
            },
            contents.as_bytes().to_vec(),
        ))
    }

    fn pause(&mut self, time: Duration) {
        self.paused.push(time);
    }
}

fn client(answers: Answers) -> Client<Site> {
    Client::new(Site {
        answers,
        ..Site::default()
    })
}

#[test]
fn a_site_is_asked_for_its_rules_first_and_then_slowly() {
    let mut client = client(vec![
        (
            "a.example/robots.txt",
            200,
            vec![],
            "User-agent: *\nCrawl-delay: 30\nDisallow: /no",
        ),
        (
            "a.example/",
            200,
            vec![("content-type", "text/html"), ("x-client-ip", "192.0.2.1")],
            "Hello",
        ),
    ]);
    let got = client.get("https://a.example/", Kind::Page).unwrap();
    assert_eq!((got.status, &got.bytes[..]), (200, &b"Hello"[..]));
    // Nothing about whoever saved the page is kept.
    assert_eq!(got.headers, [("content-type".into(), "text/html".into())]);
    let refused = client.get("https://a.example/no.png", Kind::Picture);
    assert!(matches!(refused, Err(Missing::NotAsked(why)) if why.contains("robots.txt")));
    // Used again, without asking.
    assert_eq!(client.get("https://a.example/", Kind::Page).unwrap(), got);
    assert_eq!(client.network.asked, ["a.example/robots.txt", "a.example/"]);
    assert!(client.network.paused[0] > Duration::from_secs(29));
}

#[test]
fn a_site_without_rules_still_gets_pauses() {
    let mut client = client(vec![]);
    assert_eq!(
        client
            .get("https://a.example/x", Kind::Other)
            .unwrap()
            .status,
        404
    );
    assert!(client.network.paused[0] > Duration::from_secs(1));
}

#[test]
fn redirects_are_followed_under_the_rules_of_where_they_lead() {
    let mut client = client(vec![
        (
            "a.example/",
            302,
            vec![("location", "http://b.example/in#part")],
            "",
        ),
        (
            "b.example/robots.txt",
            200,
            vec![],
            "User-agent: *\nDisallow: /private",
        ),
        ("b.example/in", 301, vec![("location", "/private")], ""),
        ("a.example/round", 302, vec![("location", "/round")], ""),
    ]);
    let refused = client.get("https://a.example/", Kind::Page);
    assert!(matches!(refused, Err(Missing::NotAsked(_))));
    assert_eq!(
        client.network.asked,
        [
            "a.example/robots.txt",
            "a.example/",
            "b.example/robots.txt",
            "b.example/in"
        ]
    );
}

#[test]
fn a_busy_site_is_asked_once_more_after_the_time_it_names() {
    let mut client = client(vec![
        ("a.example/", 429, vec![("retry-after", "7")], ""),
        ("a.example/", 200, vec![], "Now"),
        ("a.example/never", 503, vec![], ""),
        ("a.example/never", 503, vec![], ""),
        ("a.example/long", 429, vec![("retry-after", "3600")], ""),
    ]);
    assert_eq!(
        client.get("https://a.example/", Kind::Page).unwrap().bytes,
        b"Now"
    );
    assert!(client.network.paused.contains(&Duration::from_secs(7)));
    assert!(client.get("https://a.example/never", Kind::Page).is_err());
    assert!(client.get("https://a.example/long", Kind::Page).is_err());
}

#[test]
fn a_site_that_wants_no_programs_is_never_asked() {
    let mut client = client(vec![(
        "a.example/",
        302,
        vec![("location", "https://www.gutenberg.org/")],
        "",
    )]);
    for address in [
        "https://www.gutenberg.org/",
        "https://gutenberg.org/x",
        "https://lite.cnn.com/",
        "https://a.example/",
    ] {
        assert!(client.get(address, Kind::Page).is_err(), "{address}");
    }
    assert_eq!(client.network.asked, ["a.example/robots.txt", "a.example/"]);
}

#[test]
fn a_site_whose_rules_cannot_be_read_is_left_alone() {
    let mut client = client(vec![("a.example/robots.txt", 500, vec![], "")]);
    assert!(client.get("https://a.example/", Kind::Page).is_err());
    assert_eq!(client.network.asked, ["a.example/robots.txt"]);
}

#[test]
fn a_refusal_is_remembered_and_every_request_has_its_pause() {
    let mut client = client(vec![("a.example/robots.txt", 500, vec![], "")]);
    for number in 0..5 {
        let address = format!("https://a.example/{number}.png");
        assert!(client.get(&address, Kind::Picture).is_err());
    }
    assert_eq!(client.network.asked, ["a.example/robots.txt"]);
}

#[test]
fn rules_that_moved_are_read_where_they_are() {
    let mut client = client(vec![
        (
            "a.example/robots.txt",
            301,
            vec![("location", "https://b.example/w/robots.txt")],
            "",
        ),
        ("b.example/w/robots.txt", 302, vec![("location", "/r")], ""),
        ("b.example/r", 200, vec![], "User-agent: *\nDisallow: /no"),
        ("a.example/yes", 200, vec![], "Yes"),
    ]);
    assert!(client.get("https://a.example/no", Kind::Other).is_err());
    assert_eq!(
        client
            .get("https://a.example/yes", Kind::Other)
            .unwrap()
            .bytes,
        b"Yes"
    );
    // One pause at `b.example`, and one at `a.example`.
    assert_eq!(client.network.paused.len(), 2);
}

#[test]
fn what_should_have_come_is_told_from_what_may_not_be_asked_for() {
    let mut client = client(vec![("a.example/broken", 500, vec![], "")]);
    let broken = client.get("https://a.example/broken", Kind::Other);
    assert!(matches!(broken, Err(Missing::Failed(_))), "{broken:?}");
    for address in [
        "https://b.example:8443/",
        "https://me:secret@b.example/",
        "ftp://b.example/",
    ] {
        let refused = client.get(address, Kind::Other);
        assert!(matches!(refused, Err(Missing::NotAsked(_))), "{address}");
    }
    assert!(
        client
            .network
            .asked
            .iter()
            .all(|asked| asked.starts_with("a."))
    );
}

#[test]
fn only_wikimedia_is_told_where_to_complain() {
    for (host, told) in [
        ("en.wikipedia.org", true),
        ("thumb.wikimedia.org", true),
        ("wikipedia.org", true),
        ("news.ycombinator.com", false),
        ("notwikipedia.org", false),
        ("wikipedia.org.a.example", false),
    ] {
        let name = name_for(host);
        assert!(name.starts_with("GenericReader/"), "{name}");
        assert_eq!(name.contains("https://github.com/"), told, "{host}");
    }
}
