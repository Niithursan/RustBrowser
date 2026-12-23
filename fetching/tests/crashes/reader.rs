//! Reads one made-up answer the way a real one is read. The crash tests
//! (fetching/tests/crashes.rs) and fuzzing (engine/fuzz/) share this.

use fetching::made_up_answer;
use request_rules::{Answer, Failure, FileKind, Load, Loader, RequestId, Rules, Step};
use std::time::{Duration, Instant};
use web_address::WebAddress;

/// An answer, all contents that arrived, and whether they ended as they should.
type Read = Result<(Answer, Vec<u8>, Result<(), Failure>), Failure>;

/// However the bytes arrive, they have to say the same. Only of contents that break
/// off or are broken may less be handed on: `ureq` drops what came with the break.
pub fn answer(bytes: &[u8]) {
    let (whole, slow) = (read(bytes, usize::MAX), read(bytes, 1));
    let (answer, contents) = match (whole, slow) {
        (Ok((answer, contents, end)), Ok((same, more, same_end))) => {
            assert_eq!((&answer, end), (&same, same_end));
            assert!(more.starts_with(&contents));
            assert!(end.is_err() || more == contents);
            (answer, more)
        }
        (whole, slow) => return assert_eq!(whole, slow),
    };
    assert!((200..1000).contains(&answer.status), "{}", answer.status);
    assert!(contents.len() < bytes.len());
    for (name, value) in &answer.headers {
        assert!(!name.is_empty() && !name.contains(char::is_uppercase));
        assert!(!value.contains(&b'\n') && !value.contains(&0));
    }
    judge(&answer);
}

/// The answer to a page and to each kind of file. Whatever it says, one thing follows
/// for each: it is shown, it is not, or somebody else is asked over HTTPS.
fn judge(answer: &Answer) {
    let address = WebAddress::parse("https://a.example/").unwrap();
    let mut loader = Loader::new(Rules::new("0.0.0"));
    loader.open(&address, Load::Open, Instant::now());
    let page = asked(&mut loader);
    loader.answered(page, Ok(answer)).unwrap();
    loader.arrived(page, Ok(None)).unwrap();
    if let Some(Step::Page { .. }) = follows(&mut loader) {
        assert!(![206, 304].contains(&answer.status));
        assert!(answer.values("content-type").next().is_some());
    }

    loader.open(&address, Load::Open, Instant::now());
    let page = asked(&mut loader);
    let html = ("content-type".to_owned(), b"text/html".to_vec());
    let html = Answer {
        status: 200,
        headers: vec![html],
    };
    loader.answered(page, Ok(&html)).unwrap();
    loader.arrived(page, Ok(None)).unwrap();
    while loader.next_step().is_some() {}
    for kind in [FileKind::StyleSheet, FileKind::Picture] {
        loader.want(&address, kind).unwrap();
        let file = asked(&mut loader);
        loader.answered(file, Ok(answer)).unwrap();
        loader.arrived(file, Ok(None)).unwrap();
        assert!(follows(&mut loader).is_some());
        while loader.next_step().is_some() {}
    }
}

/// What follows, apart from the end of a request.
fn follows(loader: &mut Loader) -> Option<Step> {
    let steps = std::iter::from_fn(|| loader.next_step());
    let step = steps.into_iter().find(|step| !matches!(step, Step::End(_)));
    if let Some(Step::Ask { request, wait, .. }) = &step {
        assert!(!request.host.is_empty() && request.target.starts_with('/'));
        assert!(*wait <= Duration::from_secs(10));
    }
    step
}

/// The request that is to be sent next.
fn asked(loader: &mut Loader) -> RequestId {
    match follows(loader) {
        Some(Step::Ask { id, .. }) => id,
        other => panic!("{other:?}"),
    }
}

fn read(bytes: &[u8], piece: usize) -> Read {
    let (answer, mut rest) = made_up_answer(bytes, piece)?;
    let mut contents = Vec::new();
    let end = loop {
        match rest.next_piece() {
            Ok(Some(piece)) => {
                assert!(!piece.is_empty());
                contents.extend(piece);
            }
            Ok(None) => break Ok(()),
            Err(failure) => {
                // Asking again must not make it look complete.
                assert_eq!(rest.next_piece(), Err(failure));
                break Err(failure);
            }
        }
    };
    Ok((answer, contents, end))
}
