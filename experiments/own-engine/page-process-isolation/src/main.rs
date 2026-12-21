#![allow(warnings)]
#[path = "win.rs"]
mod win;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::*;
use win::*;
use windows_sys::Win32::{
    Foundation::*,
    Security::Isolation::*,
    System::{Diagnostics::Debug::*, Memory::*, Threading::*},
};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
struct P {
    s: Started,
    r: BufReader<std::fs::File>,
    pid: u32,
}
impl P {
    fn new(l: &Launcher) -> Result<P, String> {
        let s = l.start(1).map_err(|e| e.to_string())?;
        let r = BufReader::new(s.from_page.try_clone().unwrap());
        let pid = unsafe {
            GetProcessId(std::os::windows::io::AsRawHandle::as_raw_handle(
                &s.child.process,
            ))
        };
        let mut p = P { s, r, pid };
        let l = p.line();
        if !l.starts_with("ready sentinel=5") {
            return Err(format!(
                "start said {l:?} exit {:x?}",
                p.s.child.exit_code(500)
            ));
        }
        Ok(p)
    }
    fn line(&mut self) -> String {
        let mut s = String::new();
        self.r.read_line(&mut s);
        s.trim().into()
    }
    fn ask(&mut self, q: &str) -> String {
        writeln!(self.s.to_page, "{q}");
        self.line()
    }
}
fn folder(sid: &str) -> Option<String> {
    unsafe {
        let mut p = std::ptr::null_mut();
        if GetAppContainerFolderPath(w(sid).as_ptr(), &mut p) != 0 {
            return None;
        }
        let mut n = 0;
        while *p.add(n) != 0 {
            n += 1
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)))
    }
}
fn del(n: &str) -> i32 {
    unsafe { DeleteAppContainerProfile(w(n).as_ptr()) }
}

fn make(n: &str) -> i32 {
    unsafe {
        let mut s = std::ptr::null_mut();
        CreateAppContainerProfile(
            w(n).as_ptr(),
            w(n).as_ptr(),
            w(n).as_ptr(),
            std::ptr::null(),
            0,
            &mut s,
        )
    }
}
fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}
fn stat(mut v: Vec<f64>) -> String {
    v.sort_by(f64::total_cmp);
    format!(
        "median {:.1} ms, max {:.1} ms",
        v[v.len() / 2],
        v[v.len() - 1]
    )
}
/// Deletes the profile from inside `Launcher::start`, after the checks and before the paused process runs.
fn delete_while_paused(name: Option<String>) {
    BEFORE.with(|b| {
        *b.borrow_mut() = name.map(|n| Box::new(move || assert_eq!(del(&n), 0)) as Box<dyn Fn()>)
    });
}

/// What one page process can do to another.
fn attacks(l: Lockdown, me: &Path, title: &str, n1: &str, n2: &str, profile: bool, early: bool) {
    println!("--- {title}");
    let (l1, l2) = (
        Launcher::new(l, me, n1, profile, true).unwrap(),
        Launcher::new(l, me, n2, profile, true).unwrap(),
    );
    let folders = [&l1, &l2].map(|l| folder(&l.sid_text()));
    delete_while_paused(early.then(|| n1.to_string()));
    let x = P::new(&l1);
    delete_while_paused(early.then(|| n2.to_string()));
    let y = P::new(&l2);
    delete_while_paused(None);
    match (x, y) {
        (Ok(mut x), Ok(mut y)) => {
            println!(
                "open the other page process: {}",
                x.ask(&format!("open|{}", y.pid))
            );
            println!(
                "open the browser: {}",
                x.ask(&format!("open|{}", std::process::id()))
            );
            println!(
                "named memory made: {}; found by the other: {}; by its full container path: {}",
                y.ask("make|Local\\iso192"),
                x.ask("find|Local\\iso192"),
                x.ask(&format!(
                    "find|AppContainerNamedObjects\\{}\\iso192",
                    l2.sid_text()
                ))
            );
            for (who, f) in ["own", "other's"].iter().zip(&folders) {
                if let Some(f) = f {
                    println!(
                        "write in the {who} folder: {}; folder exists: {}",
                        x.ask(&format!("write|{f}\\t")),
                        Path::new(f).exists()
                    );
                }
            }
            println!(
                "write in temp: {}; in LocalLow: {}",
                x.ask(&format!(
                    "write|{}\\iso192t",
                    std::env::temp_dir().display()
                )),
                x.ask(&format!(
                    "write|{}Low\\iso192t",
                    std::env::var("LOCALAPPDATA").unwrap()
                ))
            );
        }
        (a, b) => println!("not started: {:?} {:?}", a.err(), b.err()),
    }
    if profile && !early {
        del(n1);
        del(n2);
    }
}
fn costs(l: Lockdown, me: &Path) {
    let (mut mk, mut st, mut dl, mut sh, mut all) = (vec![], vec![], vec![], vec![], vec![]);
    let s = Launcher::new(l, me, "Iso192.S", true, true).unwrap();
    for i in 0..50 {
        let n = format!("Iso192.T{i}");
        let t = Instant::now();
        assert_eq!(make(&n), 0);
        mk.push(ms(t));
        let own = Launcher::new(l, me, &n, true, true).unwrap();
        let t = Instant::now();
        drop(P::new(&own).unwrap());
        st.push(ms(t));
        let t = Instant::now();
        assert_eq!(del(&n), 0);
        dl.push(ms(t));
        let t = Instant::now();
        drop(P::new(&s).unwrap());
        sh.push(ms(t));
        let n = format!("Iso192.R{i}");
        let t = Instant::now();
        let own = Launcher::new(l, me, &n, true, true).unwrap();
        delete_while_paused(Some(n));
        drop(P::new(&own).unwrap());
        delete_while_paused(None);
        all.push(ms(t));
    }
    del("Iso192.S");
    println!(
        "make a container: {}\nstart in a new one: {}\ndelete it: {}\nstart in the shared one: {}\neverything, program copy included, deleted while paused: {}",
        stat(mk),
        stat(st),
        stat(dl),
        stat(sh),
        stat(all)
    );
}
/// 200 full starts, 20 at a time, each deleting its container while paused.
fn many(l: Lockdown, me: &Path) {
    let hs: Vec<_> = (0..20)
        .map(|i| {
            let me = me.to_path_buf();
            std::thread::spawn(move || {
                let mut bad = vec![];
                let mut slow = 0f64;
                for k in 0..10 {
                    let n = format!("Iso192.P{i}_{k}");
                    let t = Instant::now();
                    let own = match Launcher::new(l, &me, &n, true, true) {
                        Ok(x) => x,
                        Err(e) => {
                            bad.push(e.to_string());
                            continue;
                        }
                    };
                    delete_while_paused(Some(n));
                    if let Err(e) = P::new(&own) {
                        bad.push(e)
                    }
                    slow = slow.max(ms(t));
                }
                (bad, slow)
            })
        })
        .collect();
    let r: Vec<_> = hs.into_iter().map(|h| h.join().unwrap()).collect();
    println!(
        "200 starts, 20 at a time: errors {:?}, slowest {:.0} ms",
        r.iter().flat_map(|x| x.0.clone()).collect::<Vec<_>>(),
        r.iter().fold(0., |a, x| x.1.max(a))
    );
}
fn main() {
    let me = std::env::current_exe().unwrap().with_file_name("page.exe");
    for l in [Lockdown::Lpac, Lockdown::AppContainer] {
        println!("==== {l:?}");
        attacks(
            l,
            &me,
            "one shared container (as today)",
            "Iso192.S",
            "Iso192.S",
            true,
            false,
        );
        attacks(
            l,
            &me,
            "a container each",
            "Iso192.A",
            "Iso192.B",
            true,
            false,
        );
        attacks(
            l,
            &me,
            "a container each, deleted while the process is paused",
            "Iso192.C",
            "Iso192.D",
            true,
            true,
        );
        attacks(
            l,
            &me,
            "a container each, never registered with Windows",
            "Iso192.E",
            "Iso192.F",
            false,
            false,
        );
        costs(l, &me);
        many(l, &me);
    }
}
