//! Reads one made-up answer the way a real one is read. The crash tests
//! (fetching/tests/crashes.rs) and fuzzing (engine/fuzz/) share this.

use fetching::made_up_answer;
use request_rules::{Answer, Failure, Load, Next, PageRequest, Rules};
use std::time::Duration;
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
    match page_request().judge(&answer) {
        Ok(Next::Show(_)) => {
            assert!(![206, 304].contains(&answer.status));
            assert!(answer.values("content-type").next().is_some());
        }
        Ok(Next::Ask { request, wait }) => {
            assert_eq!(request.address().scheme(), "https");
            assert!(wait <= Duration::from_secs(10));
        }
        Err(_) => {}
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

fn page_request() -> PageRequest {
    let address = WebAddress::parse("https://a.example/").unwrap();
    Rules::new("0.0.0")
        .ask_for_page(&address, Load::Open)
        .unwrap()
}
