//! Draws tests with the engine and judges them, in a process of its own: a page
//! that crashes or never ends takes only that process with it. Talks to
//! [`crate::pool`] in lines of JSON.

use crate::checkout::Checkout;
use crate::checks::{self, Judged};
use crate::compare::{Difference, difference, is_blank};
use crate::discover::{Kind, Reference, Test};
use crate::xhtml;
use own_engine::{Event, Fonts, Notice, Page, PageFile, Picture, Resources, Viewport};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The window web-platform-tests assumes for picture tests.
const WIDTH: u32 = 800;
const HEIGHT: u32 = 600;
/// Starts every line for the pool, so that nothing else printed is taken for one.
pub const LINE: &str = "layout-test ";
/// The address of the checkout's root, for the engine.
const ROOT: &str = "wpt:/";
/// A page is loaded again while the files it got name others, at most this often.
const MAX_LOADS: usize = 24;
/// How many pictures of references are kept, as many tests share one.
const KEPT: usize = 24;

/// What to do with one test.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub path: String,
    pub references: Vec<Reference>,
    /// Judge the pictures. Without it the pages are only drawn.
    pub compare: bool,
    /// Judge the sizes and positions of what these select instead.
    pub measure: Option<Vec<String>>,
    /// Write the pictures here, under this name with an ending of their own.
    pub pictures: Option<PathBuf>,
}

impl Request {
    pub fn new(test: &Test) -> Request {
        let counts = |kind| test.kind == kind && test.counts();
        Request {
            path: test.path.clone(),
            references: test.references.clone(),
            compare: counts(Kind::Layout),
            measure: counts(Kind::Check).then(|| test.selectors.clone()),
            pictures: None,
        }
    }
}

/// How a test ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    /// It looks as its references say, or measures what its attributes say.
    Passed,
    /// It was only to be drawn, and was.
    Drawn,
    /// Nothing was drawn for the test, or for a page it must differ from: an
    /// engine that draws nothing must not pass.
    Blank,
    /// It looks different from its reference, by this much.
    Differs(Difference),
    /// It looks the same as a page it must look different from.
    LooksTheSame,
    /// So many of its sizes and positions are wrong, with the first of them.
    Mismeasured {
        wrong: usize,
        checks: usize,
        first: String,
    },
    /// None of its sizes and positions could be checked, and why: an engine that
    /// finds nothing to check must not pass.
    Unchecked(String),
    /// The test's page cannot be read.
    NoPage,
    /// The engine failed, with what it said.
    Crashed(String),
    /// It took longer than the limit.
    Hung,
}

impl Outcome {
    /// Whether the engine broke, whatever the picture should have been.
    pub fn is_broken(&self) -> bool {
        matches!(self, Outcome::Crashed(_) | Outcome::Hung)
    }
}

/// What came of one request.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Answer {
    pub outcome: Outcome,
    /// What the engine ignored on the test's page.
    pub ignored: Vec<String>,
}

/// What the last panic said.
static PANIC: Mutex<Option<String>> = Mutex::new(None);

/// Answers requests from standard input until it ends.
pub fn serve(checkout: Checkout, fonts: &Path) -> Result<(), String> {
    std::panic::set_hook(Box::new(|info| {
        if let Ok(mut panic) = PANIC.lock() {
            *panic = Some(info.to_string().replace('\n', " "));
        }
    }));
    let mut worker = Worker {
        fonts: load_fonts(&checkout, fonts)?,
        checkout,
        kept: VecDeque::new(),
    };
    let mut output = std::io::stdout().lock();
    let mut say = |text: &str| {
        writeln!(output, "{LINE}{text}")
            .and_then(|()| output.flush())
            .map_err(|e| format!("answering: {e}"))
    };
    say("ready")?;
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| format!("reading a request: {e}"))?;
        let request = serde_json::from_str(&line).map_err(|e| format!("a request: {e}"))?;
        let answer = catch_unwind(AssertUnwindSafe(|| worker.run(&request)));
        let answer = answer.unwrap_or_else(|_| {
            let said = PANIC.lock().ok().and_then(|mut p| p.take());
            Answer {
                outcome: Outcome::Crashed(said.unwrap_or_else(|| "it panicked".to_owned())),
                ignored: Vec::new(),
            }
        });
        say(&serde_json::to_string(&answer).map_err(|e| format!("an answer: {e}"))?)?;
    }
    Ok(())
}

/// The shipped fonts and, from the checkout, Ahem.
fn load_fonts(checkout: &Checkout, folder: &Path) -> Result<Fonts, String> {
    let mut files = Fonts::NAMES.map(|_| Vec::new());
    for (file, name) in files.iter_mut().zip(Fonts::NAMES) {
        let path = folder.join(name);
        *file = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let ahem = checkout.bytes("fonts/Ahem.ttf").unwrap_or_default();
    Ok(Fonts::new(files).with_ahem(ahem))
}

/// A page, drawn.
struct Drawn {
    page: Page,
    picture: Picture,
}

struct Worker {
    checkout: Checkout,
    fonts: Fonts,
    /// The references drawn last.
    kept: VecDeque<(Option<String>, Arc<Picture>)>,
}

impl Worker {
    fn run(&mut self, request: &Request) -> Answer {
        let mut ignored = Vec::new();
        let outcome = self
            .judge(request, &mut ignored)
            .unwrap_or_else(|broken| broken);
        Answer { outcome, ignored }
    }

    /// Draws a test and its references and compares them: one of the matching
    /// references has to match, and each of the others has to differ.
    fn judge(&mut self, request: &Request, ignored: &mut Vec<String>) -> Result<Outcome, Outcome> {
        let Some(mut test) = self.draw(Some(&request.path))? else {
            return Ok(Outcome::NoPage);
        };
        *ignored = test.page.ignored();
        save(request, "test", test.picture.pixels());
        if let Some(selectors) = &request.measure {
            return Ok(measured(&mut test.page, selectors));
        }
        let mut same = None;
        let mut closest: Option<Difference> = None;
        let mut looks_the_same = false;
        let mut blank = is_blank(&test.picture);
        for (at, reference) in request.references.iter().enumerate() {
            let Some(drawn) = self.reference(reference.path.as_deref())? else {
                continue;
            };
            let apart = difference(&test.picture, &drawn);
            let matches = reference.fuzz.allows(apart);
            if request.pictures.is_some() {
                let number = if at == 0 {
                    String::new()
                } else {
                    format!("{}", at + 1)
                };
                save(request, &format!("reference{number}"), drawn.pixels());
                let apart = difference_picture(&test.picture, &drawn);
                save(request, &format!("difference{number}"), &apart);
            }
            if reference.mismatch {
                looks_the_same |= matches;
                // Anything looks different from a reference that failed to draw.
                blank |= is_blank(&drawn);
            } else {
                same = Some(same.unwrap_or(false) || matches);
                if closest.is_none_or(|c| apart.pixels < c.pixels) {
                    closest = Some(apart);
                }
            }
        }
        Ok(if !request.compare {
            Outcome::Drawn
        } else if blank {
            Outcome::Blank
        } else if same == Some(false) {
            Outcome::Differs(closest.unwrap_or_default())
        } else if looks_the_same {
            Outcome::LooksTheSame
        } else {
            Outcome::Passed
        })
    }

    /// A reference's page, drawn now or lately.
    fn reference(&mut self, path: Option<&str>) -> Result<Option<Arc<Picture>>, Outcome> {
        if let Some((_, kept)) = self.kept.iter().find(|(p, _)| p.as_deref() == path) {
            return Ok(Some(kept.clone()));
        }
        let Some(drawn) = self.draw(path)? else {
            return Ok(None);
        };
        let drawn = Arc::new(drawn.picture);
        self.kept
            .push_back((path.map(str::to_owned), drawn.clone()));
        if self.kept.len() > KEPT {
            self.kept.pop_front();
        }
        Ok(Some(drawn))
    }

    /// Draws the page at `path`, or an empty one for `None`. Gives `None` for a
    /// page that is not there, and an error when the engine gave up.
    fn draw(&self, path: Option<&str>) -> Result<Option<Drawn>, Outcome> {
        let bytes = match path {
            Some(path) => match self.checkout.bytes(path) {
                Some(bytes) => bytes,
                None => return Ok(None),
            },
            None => Vec::new(),
        };
        let mut page = self.load(path.unwrap_or_default(), &bytes);
        let gave_up = |what: &str| Outcome::Crashed(what.to_owned());
        while let Some(event) = page.next_event() {
            if event == Event::Notice(Notice::BrokenStructure) {
                return Err(gave_up("the page's structure is broken"));
            }
        }
        page.set_viewport(Viewport {
            width: WIDTH,
            height: HEIGHT,
            scale: 1.0,
        });
        let picture = Picture::new(WIDTH, HEIGHT);
        let mut picture = picture.ok_or_else(|| gave_up("no picture of this size"))?;
        page.draw(&mut picture)
            .ok_or_else(|| gave_up("the page was not drawn"))?;
        Ok(Some(Drawn { page, picture }))
    }

    /// Loads a page with the style sheets and pictures it asks for.
    fn load(&self, path: &str, bytes: &[u8]) -> Page {
        let address = format!("{ROOT}{path}");
        let extension = path.rsplit('.').next().unwrap_or_default();
        let xml = matches!(extension, "xht" | "xhtml" | "xml" | "svg")
            .then(|| crate::checkout::text_of(bytes));
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        let mut asked = HashSet::new();
        for _ in 1..MAX_LOADS {
            let page = self.load_with(&address, bytes, xml.as_deref(), &files);
            let before = files.len();
            for missing in page.missing_files() {
                if asked.insert(missing.clone())
                    && let Some(file) = self.file(missing)
                {
                    files.insert(missing.clone(), file);
                }
            }
            if files.len() == before {
                return page;
            }
        }
        self.load_with(&address, bytes, xml.as_deref(), &files)
    }

    fn load_with(
        &self,
        address: &str,
        bytes: &[u8],
        xml: Option<&str>,
        files: &HashMap<String, Vec<u8>>,
    ) -> Page {
        // The engine looks each kind up by its address, so both get them all.
        let files: Vec<PageFile> = files
            .iter()
            .map(|(address, bytes)| PageFile {
                address: address.clone(),
                bytes: bytes.clone(),
            })
            .collect();
        let resources = Resources {
            fonts: self.fonts.clone(),
            style_sheets: files.clone(),
            images: files,
        };
        match xml {
            Some(text) => Page::from_tree(xhtml::read(text), address, resources),
            None => Page::load(bytes, address, resources),
        }
    }

    /// The file at an address the engine made from the page's and the one
    /// written there. It puts them together simply, so an address that starts at
    /// the root shows as a second slash.
    fn file(&self, address: &str) -> Option<Vec<u8>> {
        let path = address.strip_prefix(ROOT)?;
        let path = path.rfind("//").map_or(path, |root| &path[root + 1..]);
        self.checkout.bytes(&self.checkout.local("", path)?)
    }
}

/// Checks the sizes and positions that a page states for what `selectors` find.
fn measured(page: &mut Page, selectors: &[String]) -> Outcome {
    let mut elements = Vec::new();
    for selector in selectors {
        let Some(found) = page.measure(selector) else {
            return Outcome::Unchecked(format!("the engine cannot read {selector:?}"));
        };
        elements.extend(found);
    }
    match checks::judge(&elements) {
        Judged { checks: 0, .. } => Outcome::Unchecked("nothing it selects says a size".to_owned()),
        Judged {
            wrong,
            checks,
            first: Some(first),
        } => Outcome::Mismeasured {
            wrong,
            checks,
            first,
        },
        Judged { first: None, .. } => Outcome::Passed,
    }
}

fn save(request: &Request, what: &str, pixels: &[u8]) {
    let Some(name) = &request.pictures else {
        return;
    };
    let mut path = name.clone().into_os_string();
    path.push(format!("-{what}.png"));
    let path = PathBuf::from(path);
    if let Err(e) = write_png(&path, pixels) {
        eprintln!("{}: {e}", path.display());
    }
}

fn write_png(path: &Path, pixels: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, WIDTH, HEIGHT);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(pixels)?;
    Ok(())
}

/// Red where two pictures differ, over a pale copy of the first.
fn difference_picture(a: &Picture, b: &Picture) -> Vec<u8> {
    let pairs = a.pixels().chunks(4).zip(b.pixels().chunks(4));
    let pale = |c: u8| 192 + c / 4;
    pairs
        .flat_map(|(a, b)| {
            if a == b {
                [pale(a[0]), pale(a[1]), pale(a[2]), 255]
            } else {
                [255, 0, 0, 255]
            }
        })
        .collect()
}
