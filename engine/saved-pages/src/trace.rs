//! Finds in Chromium's trace when a picture was ready.

use serde::Deserialize;

/// Microseconds. After a zoom WebView2 goes on with layouts far shorter than this that
/// change nothing.
const REAL_LAYOUT: f64 = 1000.0;

/// Microseconds. If the last frame came into use so shortly before the end, it may still
/// be drawn.
const SOON: f64 = 50_000.0;

/// The names below, for which Chromium has to be asked by category.
pub const CATEGORIES: [&str; 3] = [
    "devtools.timeline",
    "disabled-by-default-devtools.timeline.frame",
    "blink.user_timing",
];

/// One event of the trace. Its times are microseconds of the computer's own clock
/// (`QueryPerformanceCounter`), the same in every process.
#[derive(Clone, Debug, Deserialize)]
pub struct Event {
    pub name: String,
    pub ts: f64,
    #[serde(default)]
    dur: f64,
    #[serde(default)]
    args: serde_json::Value,
}

impl Event {
    fn frame(&self) -> Option<u64> {
        let named = self.args.get("frameId");
        let named = named.or_else(|| self.args.pointer("/data/frameId"));
        named?.as_u64()
    }

    /// Whether anything here needs it. A trace has many thousands of others.
    pub fn is_used(&self) -> bool {
        matches!(
            self.name.as_str(),
            "Layout"
                | "Paint"
                | "BeginMainThreadFrame"
                | "ActivateLayerTree"
                | "DrawFrame"
                | "loadEventEnd"
        )
    }
}

/// What the page did from one moment to another, in the order of time.
pub struct Span<'a> {
    events: Vec<&'a Event>,
    to: f64,
    /// The frames that were taken in use only afterwards.
    late: Vec<u64>,
}

impl<'a> Span<'a> {
    pub fn new(events: &'a [Event], from: f64, to: f64) -> Span<'a> {
        let late = events.iter().filter(|event| event.ts >= to);
        let late = late.filter(|event| event.name == "ActivateLayerTree");
        let late = late.filter_map(Event::frame).collect();
        let inside = |event: &&Event| event.ts >= from && event.ts < to;
        let mut events: Vec<&Event> = events.iter().filter(inside).collect();
        events.sort_by(|a, b| a.ts.total_cmp(&b.ts));
        Span { events, to, late }
    }

    fn all(&self, name: &'static str) -> impl DoubleEndedIterator<Item = &'a Event> {
        self.events
            .iter()
            .copied()
            .filter(move |event| event.name == name)
    }

    /// When the first picture of the page was ready.
    pub fn first_show(&self) -> Option<f64> {
        self.drawn(self.in_use(self.all("Paint").next()?)?)
    }

    /// When the last new picture was ready. Nothing, if the page was still at work on
    /// another. A frame that looks like the one before is taken in use but not drawn, or
    /// never even taken in use.
    pub fn last_show(&self) -> Option<f64> {
        let paint = self.all("Paint").next_back()?;
        let mut later = self.all("Layout").filter(|layout| layout.ts > paint.ts);
        if later.any(|layout| layout.dur >= REAL_LAYOUT) {
            return None;
        }
        let in_use = self.in_use(paint);
        let is_late = self
            .frame_of(paint)
            .is_some_and(|frame| self.late.contains(&frame));
        if in_use.is_none() && is_late {
            return None;
        }
        let drawn = in_use.and_then(|in_use| self.drawn(in_use));
        if drawn.is_none() && self.to - in_use.unwrap_or(paint.ts) < SOON {
            return None;
        }
        let mut paints = self.all("Paint").rev();
        paints.find_map(|paint| self.drawn(self.in_use(paint)?))
    }

    /// When the page and all of its files were there and shown.
    pub fn complete(&self) -> Option<f64> {
        let loaded = self.all("loadEventEnd").next()?.ts;
        Some(self.last_show()?.max(loaded))
    }

    /// `Paint` lists what is drawn. The frame it belongs to is made into pixels by another
    /// thread, which takes the frame in use (`ActivateLayerTree`) and then hands over the
    /// finished picture (`DrawFrame`).
    fn in_use(&self, paint: &Event) -> Option<f64> {
        let begun = self.frame_of(paint)?;
        let mut later = self
            .all("ActivateLayerTree")
            .filter(|event| event.ts >= paint.ts);
        Some(later.find(|event| event.frame() >= Some(begun))?.ts)
    }

    /// The number of the frame that a `Paint` belongs to.
    fn frame_of(&self, paint: &Event) -> Option<u64> {
        let mut begun = self.all("BeginMainThreadFrame");
        begun.rfind(|event| event.ts <= paint.ts)?.frame()
    }

    fn drawn(&self, in_use: f64) -> Option<f64> {
        let drawn = self.all("DrawFrame").find(|event| event.ts >= in_use)?;
        Some(drawn.ts + drawn.dur)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn events(list: &[(&str, f64, f64, u64)]) -> Vec<Event> {
        let event = |&(name, ts, dur, frame): &(&str, f64, f64, u64)| {
            let args = match name {
                "BeginMainThreadFrame" => json!({"data": {"frameId": frame}}),
                "ActivateLayerTree" => json!({"frameId": frame}),
                _ => json!({}),
            };
            serde_json::from_value(json!({"name": name, "ts": ts, "dur": dur, "args": args}))
        };
        list.iter().map(|one| event(one).unwrap()).collect()
    }

    #[test]
    fn a_step_ends_with_its_last_picture() {
        let events = events(&[
            // The frame before is still being drawn when the new size arrives.
            ("Layout", 11.0, 5.0, 0),
            ("ActivateLayerTree", 12.0, 0.0, 4),
            ("DrawFrame", 13.0, 0.0, 0),
            ("BeginMainThreadFrame", 17.0, 0.0, 5),
            ("Paint", 18.0, 1.0, 0),
            ("ActivateLayerTree", 18.5, 0.0, 4),
            ("DrawFrame", 19.0, 0.0, 0),
            ("ActivateLayerTree", 21.0, 0.0, 5),
            ("DrawFrame", 22.0, 0.0, 0),
            ("DrawFrame", 30.0, 0.0, 0),
            ("Layout", 35.0, 1.0, 0),
            ("Layout", 50.0, 2000.0, 0),
        ]);
        let shown = |from, to| Span::new(&events, from, to).last_show();
        assert_eq!(shown(10.0, 40.0), Some(22.0));
        assert_eq!(shown(10.0, 20.0), None, "it is not drawn yet");
        assert_eq!(shown(10.0, 60.0), None, "another is being laid out");
        assert_eq!(shown(40.0, 60.0), None);
    }

    #[test]
    fn a_frame_that_changes_no_pixel_is_not_waited_for() {
        let events = events(&[
            ("BeginMainThreadFrame", 1.0, 0.0, 5),
            ("Paint", 2.0, 1.0, 0),
            ("ActivateLayerTree", 4.0, 0.0, 5),
            ("DrawFrame", 5.0, 0.0, 0),
            ("BeginMainThreadFrame", 6.0, 0.0, 6),
            ("Paint", 7.0, 1.0, 0),
            ("ActivateLayerTree", 9.0, 0.0, 6),
        ]);
        let shown = |to| Span::new(&events, 0.0, to).last_show();
        assert_eq!(shown(100_000.0), Some(5.0));
        assert_eq!(shown(10.0), None, "it may still be drawn");
    }

    #[test]
    fn a_frame_that_is_given_up_is_not_waited_for() {
        let mut list = vec![
            ("BeginMainThreadFrame", 1.0, 0.0, 5),
            ("Paint", 2.0, 1.0, 0),
            ("ActivateLayerTree", 4.0, 0.0, 5),
            ("DrawFrame", 5.0, 0.0, 0),
            ("BeginMainThreadFrame", 6.0, 0.0, 6),
            ("Paint", 7.0, 1.0, 0),
            // Of the next step.
            ("BeginMainThreadFrame", 100_001.0, 0.0, 7),
            ("ActivateLayerTree", 100_002.0, 0.0, 7),
        ];
        let shown = |list: &[_], to| Span::new(&events(list), 0.0, to).last_show();
        assert_eq!(shown(&list, 100_000.0), Some(5.0));
        assert_eq!(shown(&list, 10.0), None, "it may still be used");
        list[7].3 = 6;
        assert_eq!(shown(&list, 100_000.0), None, "it was only slow");
    }

    #[test]
    fn a_page_shows_first_and_is_complete_later() {
        let mut list = vec![
            ("Layout", 1.0, 1.0, 0),
            ("BeginMainThreadFrame", 2.5, 0.0, 1),
            ("Paint", 3.0, 1.0, 0),
            ("ActivateLayerTree", 5.0, 0.0, 1),
            ("DrawFrame", 6.0, 0.0, 0),
            ("Layout", 10.0, 1.0, 0),
            ("BeginMainThreadFrame", 11.5, 0.0, 2),
            ("Paint", 12.0, 1.0, 0),
            ("ActivateLayerTree", 14.0, 0.0, 2),
            ("DrawFrame", 15.0, 0.0, 0),
            ("loadEventEnd", 13.0, 0.0, 0),
        ];
        let done = events(&list);
        let span = Span::new(&done, 0.0, 100.0);
        assert_eq!(
            (span.first_show(), span.complete()),
            (Some(6.0), Some(15.0))
        );
        // A picture that changes no layout may be the last to arrive.
        list.last_mut().unwrap().1 = 40.0;
        let late = events(&list);
        assert_eq!(Span::new(&late, 0.0, 100.0).complete(), Some(40.0));
    }
}
