use super::*;

fn got(address: &str, headers: &[(&str, &str)], bytes: &[u8]) -> Got {
    let headers = headers
        .iter()
        .map(|(name, value)| ((*name).into(), (*value).into()));
    Got {
        address: address.into(),
        moved_to: None,
        status: 200,
        headers: headers.collect(),
        bytes: bytes.into(),
    }
}

/// A folder of its own for one test, removed when the test ends.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Place {
        let path = std::env::temp_dir().join(format!("rb-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Place(path)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn page() -> SavedPage {
    SavedPage {
        address: "https://a.example/".into(),
        saved: "2026-12-26".into(),
        by_hand: false,
        files: vec![],
        left_out: vec![],
    }
}

#[test]
fn files_come_back_as_they_were_and_one_changed_byte_shows() {
    let place = Place::new("folder");
    let folder = Folder::new(&place.0, "page");
    // Line ends that a tool could be tempted to change.
    let files = [
        got(
            "https://a.example/",
            &[("content-type", "text/html; charset=utf-8")],
            b"a\r\nb\n\0",
        ),
        got("https://a.example/x?1", &[], &[0xff, 0x00]),
    ];
    folder.save(page(), &files).unwrap();
    assert_eq!(folder.files().unwrap(), files);
    assert_eq!(folder.page().unwrap().files[0].file, "000.html");
    let sum = folder.checksum().unwrap();
    assert_eq!(folder.checksum().unwrap(), sum);
    folder.write("system-engine/a.json", &1).unwrap();
    assert_ne!(folder.checksum().unwrap(), sum);
    // A new copy takes its place without the old recordings.
    folder.save(page(), &files).unwrap();
    assert_eq!(folder.checksum().unwrap(), sum);
    fs::write(folder.path().join("files/001.bin"), [0xff, 0x01]).unwrap();
    assert_ne!(folder.checksum().unwrap(), sum);
}

#[test]
fn the_checksum_is_the_same_on_every_system() {
    let place = Place::new("checksum");
    let folder = Folder::new(&place.0, "page");
    folder.write("b", &1).unwrap();
    folder.write("a/c", &2).unwrap();
    // printf '1\n' and '2\n' through sha256sum, sorted by name, and that through it again.
    let lines = format!(
        "{}  a/c\n{}  b\n",
        hex(&Sha256::digest("2\n")),
        hex(&Sha256::digest("1\n"))
    );
    assert_eq!(folder.checksum().unwrap(), hex(&Sha256::digest(lines)));
    assert_eq!(
        hex(&Sha256::digest("1\n")),
        "4355a46b19d348dc2f57c046f8ef63d4538ebb936000f3c9ee954a27460dd865"
    );
}

#[test]
fn a_page_cannot_name_files_outside_its_folder() {
    let place = Place::new("outside");
    fs::write(place.0.join("secret"), "x").unwrap();
    let folder = Folder::new(&place.0, "page");
    let mut page = page();
    page.files.push(SavedFile {
        address: String::new(),
        moved_to: None,
        status: 200,
        headers: vec![],
        file: "../../secret".into(),
    });
    folder.write(PAGE, &page).unwrap();
    assert!(folder.files().unwrap_err().contains("leads out"));
}

#[test]
fn packed_files_are_unpacked_and_damaged_ones_refused() {
    let mut packed = vec![0x1f, 0x8b, 8, 8, 0, 0, 0, 0, 0, 3];
    packed.extend(b"name\0");
    packed.extend(miniz_oxide::deflate::compress_to_vec(b"Hello", 6));
    packed.extend([0, 0, 0, 0, 5, 0, 0, 0]);
    let file = |bytes: &[u8]| got("x", &[("content-encoding", "gzip")], bytes);
    assert_eq!(file(&packed).unpacked().unwrap(), b"Hello");
    assert!(file(&packed[..packed.len() - 1]).unpacked().is_err());
    assert!(file(b"Hello").unpacked().is_err());
    assert_eq!(got("x", &[], &packed).unpacked().unwrap(), packed);
    assert!(
        got("x", &[("content-encoding", "br")], b"")
            .unpacked()
            .is_err()
    );
}
