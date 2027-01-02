// Draws pages that were recorded, or lists of declarations, in the own engine.
use own_engine::*;
use std::{collections::HashMap, fs, path::Path, time::Duration};
fn fonts() -> Fonts { Fonts::from_folder(Path::new(concat!(env!("FONTS")))).unwrap() }
struct F { ct: String, body: Vec<u8> }
fn run(html: &[u8], address: &str, files: &HashMap<String, F>, w: u32, h: u32, scale: f32) -> (Page, Picture, Vec<String>) {
    let mut page = Page::open(address, Sent { encoding: Some("utf-8".into()), gzip: false }, fonts());
    page.set_viewport(Viewport { width: w, height: h, scale, scrollbar: 15 });
    page.set_hidden(true);
    page.add(html); page.end();
    let mut refused = vec![];
    let mut pic = Picture::new(w, h).unwrap();
    for round in 0..3 {
        loop {
            let more = page.work(Duration::from_secs(1)); let mut quiet = true;
            while let Some(e) = page.next_event() { quiet = false; if let Event::Wanted(x) = e {
                let f = files.get(&x.address).or_else(|| files.get(x.address.split('#').next().unwrap()));
                let d = match f { None => { refused.push(format!("none {}", x.address)); Delivery::Missing }
                    Some(f) => match x.kind { FileKind::StyleSheet => Delivery::StyleSheet { address: x.address.clone(), sent: Sent { encoding: Some("utf-8".into()), gzip: false }, bytes: f.body.clone() },
                        _ => if request_rules::first_bytes::is_picture(&f.body) == Some(true) { Delivery::Picture(f.body.clone()) } else { refused.push(format!("{} {}", f.ct, x.address)); Delivery::Missing } } };
                page.deliver(x.file, d); } }
            if !more && quiet { break; }
        }
        if round == 0 { page.set_hidden(false); }
        page.draw(&mut pic);
    }
    (page, pic, refused)
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a[1] == "decl" {
        // Each line a whole style sheet; says what of it was ignored.
        for line in fs::read_to_string(&a[2]).unwrap().lines() {
            let html = format!("<!DOCTYPE html><style>{}</style><body class=x><p class=x>x</p>", line.replace("</", "<\\/"));
            let (p, _, _) = run(html.as_bytes(), "https://x.example/", &HashMap::new(), 300, 200, 1.0);
            println!("{}", serde_json::json!({"css": line, "ignored": p.ignored()}));
        }
        return;
    }
    // folder snapshot out.png width height scale
    let dir = Path::new(&a[2]); let ix: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("index.json")).unwrap()).unwrap();
    let mut files = HashMap::new(); let mut moved = HashMap::new();
    for l in ix["log"].as_array().unwrap() { let u = l["url"].as_str().unwrap().split('#').next().unwrap().to_string();
        if let Some(f) = l["file"].as_str() { if l["status"] == 200 { let body = fs::read(dir.join(f)).unwrap(); if !body.is_empty() { files.insert(u, F { ct: l["ct"].as_str().unwrap_or("").into(), body }); } } }
        else if let Some(t) = l["to"].as_str() { moved.insert(u, t.to_string()); } }
    for (u, t) in moved { if let Some(f) = files.get(&t) { let f = F { ct: f.ct.clone(), body: f.body.clone() }; files.insert(u, f); } }
    let snap = ix["snaps"].as_array().unwrap().iter().find(|s| s["name"] == a[3].as_str()).unwrap();
    let html = fs::read(dir.join(format!("{}.html", a[3]))).unwrap();
    let (w, h, s) = (a[5].parse().unwrap(), a[6].parse().unwrap(), a[7].parse().unwrap());
    let (p, pic, refused) = run(&html, snap["url"].as_str().unwrap(), &files, w, h, s);
    let mut e = png::Encoder::new(fs::File::create(&a[4]).unwrap(), w, h); e.set_color(png::ColorType::Rgba); e.set_depth(png::BitDepth::Eight);
    let mut px = pic.pixels().to_vec(); if a.get(8).is_some() { for c in px.chunks_mut(4) { c.swap(0, 2); } } for c in px.chunks_mut(4) { c[3] = 255; }
    e.write_header().unwrap().write_image_data(&px).unwrap();
    println!("{}", serde_json::json!({"name": a[3], "ignored": p.ignored(), "refused": refused}));
}
