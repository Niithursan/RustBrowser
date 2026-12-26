//! Pages and style sheets in other encodings than UTF-8, and packed with gzip.

use own_engine::{Delivery, Event, Fonts, Page, Picture, Sent, Viewport};
use std::time::Duration;

fn declared(encoding: &str) -> Sent {
    Sent {
        encoding: Some(encoding.into()),
        gzip: false,
    }
}

/// The title of a page that arrives in pieces of this size.
fn title_in_pieces(sent: &Sent, bytes: &[u8], size: usize) -> Option<String> {
    let mut page = Page::open("https://a.example/", sent.clone(), Fonts::default());
    for piece in bytes.chunks(size) {
        page.add(piece);
        while page.work(Duration::ZERO) {}
    }
    page.end();
    while page.work(Duration::ZERO) {}
    std::iter::from_fn(|| page.next_event()).find_map(|event| match event {
        Event::Title(title) => Some(title),
        _ => None,
    })
}

/// The title of a page, which has to be the same however the page arrives.
fn title(sent: &Sent, bytes: &[u8]) -> String {
    let whole = title_in_pieces(sent, bytes, usize::MAX);
    for size in [1, 2, 3, 7, 1000] {
        let title = title_in_pieces(sent, bytes, size);
        assert_eq!(title, whole, "in pieces of {size}");
    }
    whole.expect("a title")
}

/// Each with a character of more than one byte, where it has them, or a state.
#[test]
fn a_page_is_read_in_the_encoding_its_server_declared() {
    let cases: [(&str, &[u8], &str); 10] = [
        ("utf-8", b"\xD0\x96", "Ж"),
        ("windows-1251", b"\xC6", "Ж"),
        ("KOI8-R", b"\xF6", "Ж"),
        ("latin1", b"\x80\xE9", "€é"),
        ("Shift_JIS", b"\x93\xFA\x96\x7B", "日本"),
        ("euc-jp", b"\xC6\xFC\xCB\xDC", "日本"),
        ("iso-2022-jp", b"\x1B$BF|K\\\x1B(B", "日本"),
        ("gb18030", b"\xC4\xE3\x81\x30\x81\x30", "你\u{80}"),
        ("big5", b"\xA7\x41", "你"),
        ("euc-kr", b"\xC7\xD1", "한"),
    ];
    for (encoding, bytes, text) in cases {
        let page = [b"<title>", bytes, b"</title><p>x"].concat();
        assert_eq!(title(&declared(encoding), &page), text, "{encoding}");
    }
    let page: Vec<u8> = "<title>Ж日</title>"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    assert_eq!(title(&declared("utf-16be"), &page), "Ж日");
}

/// A page with this in its head, whose title is `Ж` in windows-1251, `æ` when nothing
/// says so.
fn with_head(head: &str) -> Vec<u8> {
    let head = format!("<!DOCTYPE html><head>{head}<title>");
    [head.as_bytes(), b"\xE6</title><p>x"].concat()
}

#[test]
fn a_byte_order_mark_wins_over_everything_declared() {
    let utf16 = |to_bytes: fn(u16) -> [u8; 2]| -> Vec<u8> {
        let page = "\u{FEFF}<meta charset=windows-1251><title>Ж日</title>";
        page.encode_utf16().flat_map(to_bytes).collect()
    };
    for page in [
        utf16(u16::to_le_bytes),
        utf16(u16::to_be_bytes),
        "\u{FEFF}<meta charset=windows-1251><title>Ж日</title>".into(),
    ] {
        assert_eq!(title(&declared("windows-1252"), &page), "Ж日");
    }
    // Pages that are shorter than a mark, or start like one.
    assert_eq!(title_in_pieces(&Sent::default(), b"\xEF\xBB", 1), None);
    let page = b"\xEF\xBB<title>a</title>";
    assert_eq!(title(&declared("utf-8"), page), "a");
}

#[test]
fn a_page_can_declare_its_own_encoding() {
    for head in [
        "<meta charset=windows-1251>",
        "<META CharSet = ' Windows-1251 '>",
        "<meta charset=bogus><meta charset=windows-1251>",
        "<meta http-equiv=Content-Type content='text/html; charset=windows-1251'>",
        "<meta content='text/html; charset = \"windows-1251\" ' http-equiv=content-type>",
        "<meta http-equiv=content-type content='charset charset=windows-1251;x'>",
        "<meta content='charset=utf-8' charset=windows-1251>",
        "<script>'</title><p>'</script><style></style><meta charset=windows-1251>",
        "<!-- <meta charset=utf-8> --><meta charset=windows-1251>",
        "<bogus><meta charset=windows-1251></bogus>",
        "<object><meta charset=windows-1251></object>",
        "<svg><meta charset=windows-1251></svg>",
        "<template><meta charset=windows-1251></template>",
    ] {
        let page = with_head(head);
        assert_eq!(title(&Sent::default(), &page), "ж", "{head}");
        // What the server says counts more, unless it means nothing.
        assert_eq!(title(&declared("windows-1250"), &page), "ć", "{head}");
        assert_eq!(title(&declared("bogus"), &page), "ж", "{head}");
    }
    for head in [
        "",
        "<meta charset=bogus>",
        "<meta http-equiv=refresh content='1; charset=windows-1251'>",
        "<meta content='text/html; charset=windows-1251'>",
        "<meta http-equiv=content-type content='charset=\"windows-1251'>",
        "<!--<meta charset=windows-1251>-->",
        "<script><meta charset=windows-1251></script>",
        "<style><meta charset=windows-1251></style>",
        "<title><meta charset=windows-1251></title>",
        // It could not have been read if it were true.
        "<meta charset=utf-16>",
        "<meta charset=x-user-defined>",
    ] {
        let page = with_head(head);
        let read = title(&Sent::default(), &page);
        let expected = match head {
            "<meta charset=utf-16>" => "\u{FFFD}",
            "<title><meta charset=windows-1251></title>" => "<meta charset=windows-1251>",
            _ => "æ",
        };
        assert_eq!(read, expected, "{head}");
    }
}

/// As other browsers do: anywhere in the head, but only within the first 1024 bytes
/// after it.
#[test]
fn a_declaration_counts_in_the_head_or_near_the_start() {
    let page = |head: &str, at: usize, meta: &str| -> Vec<u8> {
        let mut page = head.as_bytes().to_vec();
        page.resize(at, b' ');
        page.extend(meta.as_bytes());
        page.extend(b"<title>\xE6</title>");
        page
    };
    let meta = "<meta charset=windows-1251>";
    let read = |page: Vec<u8>| title(&Sent::default(), &page);
    assert_eq!(read(page("<head>", 1024, meta)), "ж");
    assert_eq!(read(page("<head>", 100_000, meta)), "ж");
    for over in [
        "<head></head>",
        "<p>",
        "<template></template>",
        "<head></head>\r\n",
    ] {
        assert_eq!(read(page(over, 1023, meta)), "ж", "{over}");
        assert_eq!(read(page(over, 1024, meta)), "æ", "{over}");
    }
}

#[test]
fn an_xml_declaration_counts_when_nothing_else_does() {
    let read = |start: &str| {
        let page = [start.as_bytes(), b"<title>\xE6</title>"].concat();
        title(&Sent::default(), &page)
    };
    assert_eq!(
        read("<?xml version='1.0' encoding = \"windows-1251\"?>"),
        "ж"
    );
    assert_eq!(
        read("<?xml encoding='windows-1251'?><meta charset=windows-1250>"),
        "ć"
    );
    for start in [
        " <?xml encoding='windows-1251'?>",
        "<?xml encoding='windows-1251",
        "<?xml?>encoding='windows-1251'",
        "<?xml encoding='windows 1251'?>",
        "<?xml encoding=windows-1251?>",
    ] {
        let page = [start.as_bytes(), b"><title>\xE6</title>"].concat();
        assert_eq!(title(&Sent::default(), &page), "æ", "{start}");
    }
    let page: Vec<u8> = "<?xml version='1.0'?><title>Ж</title>"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(title(&Sent::default(), &page), "Ж");
}

/// The first bytes that are not ASCII tell.
#[test]
fn a_page_that_declares_nothing_is_utf_8_or_else_windows_1252() {
    let read = |text: &[u8]| {
        let page = [b"<title>", text, b"</title>"].concat();
        title(&Sent::default(), &page)
    };
    assert_eq!(read("é日🙂".as_bytes()), "é日🙂");
    assert_eq!(read(b"caf\xE9 \x80"), "café €");
    // One broken character does not change all others.
    assert_eq!(read(b"\xC3\xA9 \xE9 \xC3\xA9"), "é \u{FFFD} é");
    // A character that the page ends in is broken too.
    let mut page = Page::open("https://a.example/", Sent::default(), Fonts::default());
    page.add(b"<title>x\xE6\x97");
    page.end();
    while page.work(Duration::ZERO) {}
    assert_eq!(page.next_event(), Some(Event::Title("xæ—".into())));
}

/// Whether a style sheet hides the element with this ID, on a page in this encoding. It
/// can import `hide.css`, which is [`HIDE`].
fn hides(page: &str, link: &str, sheet: (&str, &[u8]), id: &str) -> bool {
    let html = format!("<div id='{id}' style='height: 9px; background: red'></div>");
    let html = format!("<link rel=stylesheet href=a.css {link}><body>{html}");
    let html: Vec<u8> = match page {
        "utf-16le" => html.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        _ => html.into(),
    };
    let sent = |encoding: &str| match encoding {
        "" => Sent::default(),
        encoding => declared(encoding),
    };
    let mut page = Page::open("https://a.example/", sent(page), Fonts::default());
    page.add(&html);
    page.end();
    let (encoding, bytes) = sheet;
    let viewport = Viewport {
        width: 20,
        height: 20,
        scale: 1.0,
        scrollbar: 0,
    };
    assert!(page.set_viewport(viewport));
    let (mut done, mut asked) = (false, false);
    while !done {
        while page.work(Duration::from_secs(1)) {}
        while let Some(event) = page.next_event() {
            match event {
                Event::Wanted(wanted) => {
                    asked = true;
                    let (encoding, bytes) = match wanted.address.ends_with("hide.css") {
                        true => ("", HIDE),
                        false => (encoding, bytes),
                    };
                    let sheet = Delivery::StyleSheet {
                        address: wanted.address,
                        sent: sent(encoding),
                        bytes: bytes.to_vec(),
                    };
                    assert!(page.deliver(wanted.file, sheet));
                }
                Event::Complete => done = true,
                _ => {}
            }
        }
    }
    assert!(asked);
    let mut picture = Picture::new(20, 20).unwrap();
    page.draw(&mut picture).unwrap();
    picture.pixels().iter().all(|&byte| byte == 255)
}

/// A style sheet that hides the element whose ID is the one byte 0xC8, whatever letter
/// that is.
const HIDE: &[u8] = b"#\xC8 { display: none }";

fn after(start: &[u8], rest: &[u8]) -> Vec<u8> {
    [start, rest].concat()
}

fn charset(name: &str, rest: &[u8]) -> Vec<u8> {
    after(format!("@charset \"{name}\";\n").as_bytes(), rest)
}

/// The cases of web-platform-tests' `css/css-syntax/charset`, which need a script there.
#[test]
fn a_style_sheet_is_read_in_its_encoding_or_else_in_the_pages() {
    /// The page's encoding, attributes of the link, what the server says of the sheet, the
    /// sheet, and an ID that is hidden or not.
    fn check(page: &str, link: &str, server: &str, sheet: &[u8], id: &str, hidden: bool) {
        // Written with references, as there.
        let id: String = id.chars().map(|c| format!("&#{};", u32::from(c))).collect();
        assert_eq!(
            hides(page, link, (server, sheet), &id),
            hidden,
            "{page} {link} {server} {} {id}",
            String::from_utf8_lossy(sheet)
        );
    }
    let little = |text: &str| -> Vec<u8> {
        let units = text.encode_utf16();
        units.flat_map(u16::to_le_bytes).collect()
    };
    let big = |text: &str| -> Vec<u8> {
        let units = text.encode_utf16();
        units.flat_map(u16::to_be_bytes).collect()
    };
    const FOO: &str = "#foo { display: none }";
    let (a, b) = ("windows-1251", "utf-16le");
    // 0xC8 in windows-1251, in windows-1250 and where it is no character.
    let (cyrillic, czech, none) = ("\u{418}", "\u{10C}", "\u{FFFD}");

    check(b, "", "", &little(FOO), "foo", true);
    check(b, "", "", &big(FOO), "foo", false);
    check(b, "", "", FOO.as_bytes(), "foo", false);
    check(b, "", "", HIDE, none, false);

    check(a, "", "", HIDE, cyrillic, true);
    check(a, "charset=bogus", "", HIDE, cyrillic, true);
    check(a, "charset=''", "", HIDE, cyrillic, true);
    let sheet = charset("windows-1250", HIDE);
    check(a, "charset=windows-1253", "", &sheet, czech, true);
    check(a, "", "bogus", &sheet, czech, true);
    let sheet = charset("bogus", HIDE);
    check(a, "charset=windows-1250", "", &sheet, czech, true);
    check(a, "", "", &sheet, cyrillic, true);
    check(a, "", "bogus", HIDE, cyrillic, true);
    let sheet = charset("windows-1253", HIDE);
    check(a, "", "windows-1250", &sheet, czech, true);

    // Only a `<meta>` means another encoding by this name.
    let sheet = charset("x-user-defined", HIDE);
    check(a, "", "", &sheet, "\u{F7C8}", true);

    // UTF-16 there means UTF-8, as whoever can read it as ASCII knows better.
    let sheet = charset("utf-16", FOO.as_bytes());
    check(a, "", "", &sheet, "foo", true);
    check(a, "", "", &charset("utf-16", HIDE), none, true);
    check(a, "", "", &charset("utf-16be", HIDE), none, true);
    // And written in UTF-16 the rule is none.
    for write in [&little as &dyn Fn(&str) -> Vec<u8>, &big] {
        let sheet = after(&write("@charset \"windows-1250\";"), b"\nx{}\n");
        let sheet = after(&sheet, HIDE);
        check(a, "", "", &sheet, none, false);
        check(a, "", "", &sheet, cyrillic, true);
        check(a, "", "", &sheet, czech, false);
    }

    let marked = after(b"\xEF\xBB\xBF", HIDE);
    check(a, "", "", &marked, none, true);
    check("windows-1252", "", a, &marked, none, true);
}

#[test]
fn an_imported_style_sheet_is_read_like_the_one_that_imports_it() {
    let imports = charset("windows-1251", b"@import 'hide.css';");
    assert!(hides("windows-1250", "", ("", &imports), "&#x418;"));
    assert!(!hides("windows-1250", "", ("", &imports), "&#x10C;"));
}

/// Pages that say nothing are UTF-8 or else windows-1252, and so are their style sheets,
/// each for itself.
#[test]
fn a_style_sheet_that_nothing_declares_is_utf_8_or_else_windows_1252() {
    assert!(hides("", "", ("", HIDE), "&Egrave;"));
    let sheet = "#\u{C8} { display: none }";
    assert!(hides("", "", ("", sheet.as_bytes()), "&Egrave;"));
}
