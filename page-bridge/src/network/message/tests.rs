use super::*;

const PROCESS: u32 = 77;

fn request() -> Request {
    Request {
        host: "a.example".to_owned(),
        target: "/b?c=d".to_owned(),
        headers: vec![
            ("Host".to_owned(), "a.example".to_owned()),
            ("Accept".to_owned(), String::new()),
        ],
        new_connection: true,
    }
}

fn answer(headers: Vec<(String, Vec<u8>)>) -> Answer {
    Answer {
        status: 404,
        headers,
    }
}

fn header(name: &str, value: &[u8]) -> (String, Vec<u8>) {
    (name.to_owned(), value.to_vec())
}

fn every_message_to_the_network_process() -> Vec<ToNetwork> {
    vec![
        ToNetwork::Ask {
            id: 1 << 40,
            connections: 3,
            request: request(),
        },
        ToNetwork::GoOn { id: 5 },
        ToNetwork::Stop { id: 6 },
        ToNetwork::Forget { connections: 3 },
        ToNetwork::Ping { number: 8 },
        ToNetwork::Close,
    ]
}

fn every_message_to_the_browser() -> Vec<FromNetwork> {
    let headers = vec![header("location", b"/\xfc"), header("x-empty", b"")];
    let failures = FAILURES.into_iter().chain([Failure::Ended]);
    let mut messages = vec![
        FromNetwork::Started { refused: 5 },
        FromNetwork::StillHere { number: 8 },
        FromNetwork::Answered {
            id: 1 << 40,
            answer: answer(headers),
        },
        FromNetwork::Piece {
            id: 9,
            bytes: vec![0, 0xFF],
        },
        FromNetwork::Whole { id: 9 },
    ];
    messages.extend(failures.map(|failure| FromNetwork::Failed { id: 9, failure }));
    messages
}

/// Reads what the network process would have to send for `messages`.
fn read(bytes: &[u8]) -> Result<FromNetwork, ReadError> {
    Reader::new(PROCESS).from_network(&mut &*bytes)
}

fn written(message: &FromNetwork) -> Vec<u8> {
    Writer::new(PROCESS).to_browser(message)
}

#[track_caller]
fn refused(bytes: &[u8], why: Refused) {
    match read(bytes) {
        Err(ReadError::Refused(refused)) => assert_eq!(refused, why),
        other => panic!("{other:?}"),
    }
}

#[test]
fn every_message_arrives_as_it_was_sent() {
    let (mut writer, mut reader) = (Writer::new(PROCESS), Reader::new(PROCESS));
    let sent = every_message_to_the_network_process();
    let bytes: Vec<u8> = sent
        .iter()
        .flat_map(|message| writer.to_network(message).unwrap())
        .collect();
    let mut input = &bytes[..];
    for message in &sent {
        assert_eq!(&reader.from_browser(&mut input).unwrap(), message);
    }
    let end = reader.from_browser(&mut input);
    assert!(matches!(end, Err(ReadError::Closed)));

    let (mut writer, mut reader) = (Writer::new(PROCESS), Reader::new(PROCESS));
    let sent = every_message_to_the_browser();
    let bytes: Vec<u8> = sent
        .iter()
        .flat_map(|message| writer.to_browser(message))
        .collect();
    let mut input = &bytes[..];
    for message in &sent {
        assert_eq!(&reader.from_network(&mut input).unwrap(), message);
    }
}

/// What is on the wire, so that a browser and a program of the same build that disagree
/// about it would be noticed here.
#[test]
fn a_failure_is_its_header_the_requests_number_and_one_byte() {
    let failure = Failure::Certificate(CertificateProblem::Revoked);
    let bytes = written(&FromNetwork::Failed { id: 2, failure });
    let expected = [
        &b"RBnw\x01\0\x6a\0\x4d\0\0\0\x01\0\0\0\x09\0\0\0"[..],
        b"\x02\0\0\0\0\0\0\0\x0e",
    ];
    assert_eq!(bytes, expected.concat());
}

#[test]
fn a_page_processs_message_is_none_of_the_network_processs() {
    let mut page = crate::message::Writer::new(PROCESS);
    let bytes = page.to_browser(&crate::message::ToBrowser::Started { refused: 5 });
    refused(&bytes, Refused::Magic);
}

#[test]
fn a_broken_header_is_refused() {
    let good = written(&FromNetwork::Whole { id: 9 });
    let with = |at: usize, value: u8| {
        let mut bytes = good.clone();
        bytes[at] = value;
        bytes
    };
    refused(&with(4, 2), Refused::Version);
    refused(&with(6, 99), Refused::UnknownKind);
    refused(&with(6, 1), Refused::WrongDirection);
    refused(&with(8, 78), Refused::WrongProcess);
    refused(&with(12, 2), Refused::OutOfOrder);
    refused(&with(16, 9), Refused::TooLong);
}

#[test]
fn a_piece_has_from_one_byte_to_64_kib() {
    let piece = |length| {
        let bytes = vec![7; length];
        written(&FromNetwork::Piece { id: 9, bytes })
    };
    assert!(read(&piece(1)).is_ok());
    assert!(read(&piece(65_536)).is_ok());
    refused(&piece(0), Refused::Malformed);
    refused(&piece(65_537), Refused::TooLong);
}

#[test]
fn an_answer_has_at_most_128_headers_and_64_kib_of_them() {
    let said = |headers: Vec<_>| {
        let answer = answer(headers);
        let room = FromNetwork::has_room_for(&answer);
        (written(&FromNetwork::Answered { id: 9, answer }), room)
    };
    let (bytes, room) = said(vec![header("a", b""); 128]);
    assert!(room && read(&bytes).is_ok());
    let (bytes, room) = said(vec![header("a", b""); 129]);
    assert!(!room);
    refused(&bytes, Refused::BadValue);

    // As many headers as there may be, and as long.
    let mut headers = vec![header("a", &[b'v'; 511]); 128];
    let (bytes, room) = said(headers.clone());
    assert!(room && read(&bytes).is_ok());
    headers[0].1.push(b'v');
    let (bytes, room) = said(headers);
    assert!(!room);
    refused(&bytes, Refused::TooLong);
}

#[test]
fn an_answer_no_server_could_give_is_refused() {
    let said = |status, headers| {
        let answer = Answer { status, headers };
        written(&FromNetwork::Answered { id: 9, answer })
    };
    for status in [0, 99, 1000, u16::MAX] {
        refused(&said(status, Vec::new()), Refused::BadValue);
    }
    for name in ["", "Location", "a b", "a\r\n", "\u{e9}"] {
        refused(&said(200, vec![header(name, b"x")]), Refused::BadValue);
    }
    let mut not_text = said(200, vec![header("ab", b"x")]);
    let name = not_text.windows(2).position(|two| two == b"ab").unwrap();
    not_text[name] = 0xFF;
    refused(&not_text, Refused::BadText);
}

#[test]
fn a_failure_nobody_knows_is_refused() {
    let mut bytes = written(&FromNetwork::Failed {
        id: 9,
        failure: Failure::Ended,
    });
    assert_eq!(bytes.last(), Some(&16));
    *bytes.last_mut().unwrap() = 17;
    refused(&bytes, Refused::BadValue);
}

#[test]
fn no_part_of_a_message_is_taken_for_all_of_it() {
    for message in every_message_to_the_browser() {
        let bytes = written(&message);
        for end in 1..bytes.len() {
            let part = read(&bytes[..end]);
            assert!(matches!(part, Err(ReadError::Io(_))), "{message:?}: {end}");
        }
        // Nor do its contents have a byte more or less than they say.
        for more in [false, true] {
            if matches!(message, FromNetwork::Piece { .. }) {
                continue;
            }
            let mut bytes = bytes.clone();
            if more {
                bytes.push(0);
            } else {
                bytes.pop();
            }
            let length = (bytes.len() - HEADER) as u32;
            bytes[16..20].copy_from_slice(&length.to_le_bytes());
            let read = read(&bytes);
            assert!(
                matches!(read, Err(ReadError::Refused(_))),
                "{message:?}: {read:?}"
            );
        }
    }
}

#[test]
fn a_request_that_is_too_long_is_not_sent() {
    let ask = |length| ToNetwork::Ask {
        id: 1,
        connections: 1,
        request: Request {
            target: format!("/{}", "a".repeat(length)),
            ..request()
        },
    };
    let mut writer = Writer::new(PROCESS);
    assert_eq!(writer.to_network(&ask(64 * 1024)), None);
    // It took no number, so the next one is the first.
    let bytes = writer.to_network(&ask(8192)).unwrap();
    let read = Reader::new(PROCESS).from_browser(&mut &bytes[..]);
    assert_eq!(read.unwrap(), ask(8192));
}
