//! Loads one made-up picture the way a real one is. The crash tests
//! (request-rules/tests/crashes.rs) and fuzzing (engine/fuzz/) share this.

use request_rules::{Answer, FileKind, Load, Loader, Part, Reason, Refusal, Rules, Step};
use std::time::Instant;
use web_address::WebAddress;

/// However its bytes arrive, a picture is passed on whole and unchanged, or not a
/// single byte of it is. Which of the two is judged once more here, in another way.
pub fn picture(bytes: &[u8]) {
    let expected = starts_like_a_picture(bytes).then(|| bytes.to_vec());
    for piece in [bytes.len(), 1, 3] {
        assert_eq!(passed_on(bytes, piece.max(1)), expected);
    }
}

fn starts_like_a_picture(bytes: &[u8]) -> bool {
    match bytes {
        [0x89, b'P', b'N', b'G', 13, 10, 26, 10, ..] | [0xff, 0xd8, 0xff, ..] => true,
        [b'G', b'I', b'F', b'8', version, b'a', ..] => matches!(version, b'7' | b'9'),
        _ => false,
    }
}

/// What a page process gets of a picture that arrives in pieces of this size.
fn passed_on(bytes: &[u8], piece: usize) -> Option<Vec<u8>> {
    let mut loader = Loader::new(Rules::new("0.0.0"));
    let address = WebAddress::parse("https://a.example/").unwrap();
    loader.open(&address, Load::Open, Instant::now());
    let html = ("content-type".to_owned(), b"text/html".to_vec());
    let page = asked(&mut loader);
    let answer = |headers| Answer {
        status: 200,
        headers,
    };
    loader.answered(page, Ok(&answer(vec![html]))).unwrap();
    loader.arrived(page, Ok(None)).unwrap();
    while loader.next_step().is_some() {}

    let file = loader.want(&address, FileKind::Picture).unwrap();
    let request = asked(&mut loader);
    loader.answered(request, Ok(&answer(Vec::new()))).unwrap();
    for piece in bytes.chunks(piece) {
        loader.arrived(request, Ok(Some(piece))).unwrap();
    }
    loader.arrived(request, Ok(None)).unwrap();

    let (mut contents, mut end) = (Vec::new(), None);
    while let Some(step) = loader.next_step() {
        assert_eq!(end, None, "something came after its end");
        match step {
            Step::File(id, Part::Contents(piece)) if id == file => contents.extend(piece),
            Step::File(id, Part::Whole) if id == file => end = Some(true),
            Step::File(id, Part::Missing(reason)) if id == file => {
                assert_eq!(reason, Reason::Refused(Refusal::NotPicture));
                assert!(contents.is_empty());
                end = Some(false);
            }
            Step::End(id) => assert_eq!(id, request),
            other => panic!("{other:?}"),
        }
    }
    end.expect("it never ended").then_some(contents)
}

/// The request that is to be sent next.
fn asked(loader: &mut Loader) -> request_rules::RequestId {
    match loader.next_step() {
        Some(Step::Ask { id, .. }) => id,
        other => panic!("{other:?}"),
    }
}
