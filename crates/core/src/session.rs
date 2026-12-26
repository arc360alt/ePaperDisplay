//! Decides when the panel should change. E-paper wears with every refresh, so routine data goes
//! out on a fixed beat, while edits and track changes go out at once.
use crate::{H, W, canvas::{Align, Canvas, Weight}, data::{Engine, Job, Out, Snapshot}, device::{Cmd, Link, Target}, model::{Project, Settings, render_scene}, protocol::Spot, widgets::{Control, Cx, controls}};
use std::time::{Duration, Instant};

pub fn target(s: &Settings) -> Target { Target { addr: s.device_addr.clone(), id: s.device_id.clone(), token: s.token.clone(), usb_port: s.usb_port.clone() } }

#[derive(Default)]
pub struct Pusher { beat: i64, media: Option<(String, String, bool, bool)>, seen: (usize, bool), last: Option<Instant>, force: bool, full: bool, watch: Option<Instant>, shown: Vec<String> }
/// How long a failed press stays on the panel.
const NOTE: Duration = Duration::from_secs(8);
fn note(s: &Snapshot) -> Option<(usize, &str)> { s.note.as_ref().filter(|n| n.2.elapsed() < NOTE).map(|n| (n.0, n.1.as_str())) }
/// The part of the data a press can change.
fn control_states(s: &Snapshot, c: &[Control]) -> Vec<String> {
    let Some(Out::Ha(m)) = s.out.get(&Job::Ha) else { return vec![] };
    c.iter().filter_map(|c| m.get(&c.entity)).map(|e| format!("{} {}", e.state, e.attrs["temperature"])).collect()
}
fn banner(c: &mut Canvas, m: &str) {
    let m = Canvas::ellipsize(m, W as f32 - 80.0, 18.0, Weight::Semi);
    let (w, h) = (Canvas::text_width(&m, 18.0, Weight::Semi) as i32 + 4, 24);
    let (x, y) = ((W - w) / 2, H - h - 18);
    c.round_rect(x - 18, y - 10, w + 36, h + 20, 14, false);
    c.round_rect(x - 15, y - 7, w + 30, h + 14, 12, true);
    let mut t = Canvas::new(w, h);
    t.text_in(&m, (0, 0, w, h), 18.0, Weight::Semi, Align::Center);
    t.invert();
    c.blit(&t, x, y);
}

impl Pusher {
    /// Something was switched at the display.
    pub fn control(&mut self, p: &Project, e: &Engine, id: u32, on: bool) {
        let c = { let snap = e.snap.read().unwrap(); controls(&p.scenes, &Cx { snap: &snap, set: &p.settings, now: chrono::Local::now() }) };
        // Not there any more: the layout changed just before the press arrived.
        let Some(c) = c.into_iter().find(|c| c.spot.id == id) else { return };
        e.control(c.spot.scene as usize, &c.entity, on);
        self.watch = Some(Instant::now() + Duration::from_secs(25));
    }
    pub fn force(&mut self, full: bool) { self.force = true; self.full |= full; }
    pub fn tick(&mut self, p: &Project, e: &Engine, link: &Link) -> bool {
        let now = chrono::Local::now();
        let snap = e.snap.read().unwrap();
        // Counted from the epoch, so a 60 s beat lands as the clock's minute changes.
        let beat = now.timestamp() / p.settings.interval.max(5) as i64;
        let media = snap.media.as_ref().map(|m| m.key());
        let uses_media = p.scenes.iter().flat_map(|s| &s.widgets).any(|w| crate::widgets::def(&w.kind).is_some_and(|d| d.category == "Music"));
        let seen = (snap.out.len(), snap.sys.ready);
        let rested = self.last.is_none_or(|l| l.elapsed() > Duration::from_secs(4));
        let cx = Cx { snap: &snap, set: &p.settings, now };
        let ctl = controls(&p.scenes, &cx);
        let mut shown = control_states(&snap, &ctl);
        shown.extend(note(&snap).map(|n| n.1.to_string()));
        // Right after a press, show its effect as soon as it is known. Slow things (a garage door, a dimmer) get a while to settle.
        if self.watch.is_some() && shown != self.shown { self.force = true; }
        if self.watch.is_some_and(|t| t < Instant::now()) { self.watch = None; }
        let due = beat != self.beat || (uses_media && media != self.media) || seen != self.seen;
        if !(self.force || (due && rested)) { return false; }
        (self.beat, self.media, self.seen, self.last, self.shown) = (beat, media, seen, Some(Instant::now()), shown);
        let frames = p.scenes.iter().enumerate().map(|(i, s)| {
            let mut c = render_scene(s, &cx);
            if let Some((_, m)) = note(&snap).filter(|n| n.0 == i) { banner(&mut c, m); }
            c.pack()
        }).collect();
        let spots: Vec<Spot> = ctl.into_iter().map(|c| c.spot).collect();
        link.send(Cmd::Frames { frames, spots, full: self.full });
        (self.force, self.full) = (false, false);
        true
    }
}

/// What stays on the glass while the display hibernates. E-paper keeps it with the power off.
pub fn sleep_screen() -> Canvas {
    let mut c = Canvas::new(W, H);
    let (icon, gap) = (84, 28);
    let title = 46.0;
    let tw = (Canvas::text_width("Hibernating", title, Weight::Bold) as i32).max(Canvas::text_width("Press any button to wake", 20.0, Weight::Medium) as i32);
    let x = (W - icon - gap - tw) / 2;
    c.icon('\u{ef44}', x, (H - icon) / 2, icon, true);
    c.text_in("Hibernating", (x + icon + gap, H / 2 - 52, tw, 56), title, Weight::Bold, Align::Left);
    c.text_in("Press any button to wake", (x + icon + gap, H / 2 + 10, tw, 28), 20.0, Weight::Medium, Align::Left);
    c
}
