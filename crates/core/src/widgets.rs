//! The widget catalogue. Every widget draws itself into whatever box the user dragged out.
use crate::{canvas::{Align::*, Canvas, Weight::*}, data::*, model::{Props, Scene, Settings, Widget}, protocol::{MAX_CONTROLS, Spot, crc32}};
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike, Weekday};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FieldKind {
    /// Applied when the user presses Enter or leaves the field (used by anything that triggers a request or a command).
    Text,
    /// Applied while typing.
    Live,
    Choice(&'static [&'static str]),
    Entity,
    File,
    /// Some of this computer's temperature sensors, one name per line, in the order shown.
    Sensors,
}
#[derive(Clone, Copy, Debug)]
pub struct Field { pub key: &'static str, pub label: &'static str, pub kind: FieldKind, pub default: &'static str }

pub struct Def {
    pub kind: &'static str, pub name: &'static str, pub category: &'static str, pub icon: char, pub about: &'static str,
    pub size: (i32, i32), pub min: (i32, i32), pub fields: &'static [Field],
    /// Draws edge to edge, without the shared frame and padding.
    pub bare: bool,
    draw: fn(&mut P),
}

pub struct Cx<'a> { pub snap: &'a Snapshot, pub set: &'a Settings, pub now: DateTime<Local> }

pub const FRAME: Field = Field { key: "frame", label: "Frame", kind: FieldKind::Choice(&["outline", "none", "filled"]), default: "outline" };
pub const CATEGORIES: &[&str] = &["Time", "Weather", "Computer", "Music", "Home Assistant", "Web", "Custom"];

const fn t(key: &'static str, label: &'static str, default: &'static str) -> Field { Field { key, label, kind: FieldKind::Text, default } }
const fn live(key: &'static str, label: &'static str, default: &'static str) -> Field { Field { key, label, kind: FieldKind::Live, default } }
const fn ch(key: &'static str, label: &'static str, o: &'static [&'static str]) -> Field { Field { key, label, kind: FieldKind::Choice(o), default: o[0] } }
const DIAL: Field = ch("dial", "Control from the display", &["on", "off"]);
const ENTITY: Field = Field { key: "entity", label: "Entity", kind: FieldKind::Entity, default: "" };
const LABEL: Field = live("label", "Label (optional)", "");

macro_rules! defs { ($($kind:literal $name:literal $cat:literal $icon:literal $about:literal $size:tt $min:tt $bare:literal [$($f:expr),*] $draw:expr;)*) => {
    pub static DEFS: &[Def] = &[$(Def { kind: $kind, name: $name, category: $cat, icon: $icon, about: $about, size: $size, min: $min, bare: $bare, fields: &[$($f),*], draw: $draw }),*];
} }

defs! {
    "clock" "Clock" "Time" '\u{e8b5}' "Large digital time" (240,112) (72,32) false [ch("format", "Format", &["auto", "24h", "12h"])] clock;
    "analog" "Analog clock" "Time" '\u{e192}' "Classic clock face" (128,128) (64,64) false [ch("numerals", "Numerals", &["off", "on"])] analog;
    "date" "Date" "Time" '\u{e8df}' "Weekday, day and month" (128,128) (64,40) false [] date;
    "month" "Month calendar" "Time" '\u{ebcc}' "This month with today marked" (184,136) (136,104) false [ch("start", "Week starts", &["Monday", "Sunday"])] month;
    "week" "Week strip" "Time" '\u{e8f3}' "Seven days in a row" (304,64) (168,48) false [ch("start", "Week starts", &["Monday", "Sunday"])] week;
    "world" "World clock" "Time" '\u{e894}' "Time in another city" (160,80) (80,40) false [t("tz", "Time zone", "Asia/Tokyo"), live("label", "Label (optional)", "")] world;
    "countdown" "Countdown" "Time" '\u{ea5b}' "Days until a date" (160,96) (80,40) false [live("label", "Event", "New Year"), t("date", "Date (YYYY-MM-DD, or MM-DD yearly)", "01-01")] countdown;
    "day_progress" "Day progress" "Time" '\u{e422}' "How much of today is gone" (208,64) (96,32) false [] day_progress;
    "year_progress" "Year progress" "Time" '\u{e6e1}' "How much of the year is gone" (208,64) (96,32) false [] year_progress;
    "moon" "Moon phase" "Time" '\u{ef44}' "Tonight's moon" (120,128) (64,64) false [] moon;

    "weather" "Weather now" "Weather" '\u{e430}' "Current conditions" (224,128) (104,48) false [] weather;
    "hourly" "Hourly forecast" "Weather" '\u{e01b}' "The next few hours" (304,128) (144,88) false [ch("step", "Every", &["1 h", "2 h", "3 h"])] hourly;
    "forecast" "Daily forecast" "Weather" '\u{e8f0}' "The days ahead" (304,128) (136,80) false [ch("from", "Start", &["today", "tomorrow"])] forecast;
    "sun_times" "Sunrise & sunset" "Weather" '\u{e1c6}' "Sun times on an arc" (200,112) (112,48) false [] sun_times;
    "wind" "Wind" "Weather" '\u{efd8}' "Speed and compass" (128,128) (80,48) false [] wind;
    "humidity" "Humidity" "Weather" '\u{e798}' "Relative humidity" (112,120) (72,32) false [] |p| { if let Some(w) = p.weather() { p.gauge('\u{e798}', "Humidity", &format!("{:.0}%", w.humidity), w.humidity / 100.0) } };
    "rain" "Rain chance" "Weather" '\u{eb3e}' "Next 12 hours" (224,112) (104,48) false [] rain;
    "uv" "UV index" "Weather" '\u{e81a}' "UV right now" (112,120) (72,32) false [] |p| { if let Some(w) = p.weather() { p.gauge('\u{e81a}', "UV index", &format!("{:.0}", w.uv), w.uv / 11.0) } };
    "pressure" "Air pressure" "Weather" '\u{e9e4}' "Surface pressure" (136,80) (80,32) false [] |p| { if let Some(w) = p.weather() { p.stat('\u{e9e4}', "Pressure", &format!("{:.0}", w.pressure), "hPa") } };
    "air" "Air quality" "Weather" '\u{ea35}' "US AQI and particles" (160,96) (80,32) false [] air;

    "cpu" "CPU" "Computer" '\u{e322}' "Processor load" (112,120) (72,32) false [] |p| { if p.sys_ready() { let v = p.cx.snap.sys.cpu; p.gauge('\u{e322}', "CPU", &format!("{v:.0}%"), v / 100.0) } };
    "cpu_graph" "CPU history" "Computer" '\u{e6e1}' "Load over the last minutes" (256,112) (104,56) false [] |p| { if p.sys_ready() { let s = &p.cx.snap.sys; let h: Vec<f32> = s.h_cpu.iter().copied().collect(); p.graph("CPU", &format!("{:.0}%", s.cpu), &h, Some((0.0, 100.0))) } };
    "cpu_cores" "CPU cores" "Computer" '\u{e9b0}' "One bar per core" (208,96) (96,56) false [] cores;
    "memory" "Memory" "Computer" '\u{e30d}' "RAM in use" (112,120) (72,32) false [] |p| { if p.sys_ready() { let s = &p.cx.snap.sys; let f = s.mem_used as f32 / s.mem_total.max(1) as f32; p.gauge('\u{e30d}', "Memory", &format!("{:.0}%", f * 100.0), f) } };
    "memory_graph" "Memory history" "Computer" '\u{e6e1}' "RAM over the last minutes" (256,112) (104,56) false [] |p| { if p.sys_ready() { let s = &p.cx.snap.sys; let h: Vec<f32> = s.h_mem.iter().copied().collect(); p.graph("Memory", &bytes(s.mem_used as f64), &h, Some((0.0, 100.0))) } };
    "swap" "Swap" "Computer" '\u{e8d4}' "Swap space in use" (208,56) (96,32) false [] |p| { if p.sys_ready() { let s = &p.cx.snap.sys; p.meter("Swap", &format!("{} / {}", bytes(s.swap_used as f64), bytes(s.swap_total as f64)), s.swap_used as f32 / s.swap_total.max(1) as f32) } };
    "disk" "Disk space" "Computer" '\u{e1db}' "Space used on a drive" (208,56) (96,32) false [t("mount", "Drive (blank = main)", "")] disk;
    "net" "Network speed" "Computer" '\u{e8d5}' "Download and upload" (176,80) (96,40) false [] net;
    "net_graph" "Network history" "Computer" '\u{e640}' "Traffic over time" (256,112) (104,56) false [ch("dir", "Direction", &["download", "upload"])] net_graph;
    "temps" "Temperatures" "Computer" '\u{e1ff}' "Hottest sensors" (232,112) (120,48) false [] temps;
    "temp_pick" "Chosen sensors" "Computer" '\u{e1ff}' "Temperatures you pick" (232,112) (120,48) false [live("title", "Title", "Temperatures"), Field { key: "sensors", label: "Sensors", kind: FieldKind::Sensors, default: "" }] temp_pick;
    "temp" "Hottest sensor" "Computer" '\u{f076}' "One big temperature" (112,80) (72,32) false [t("sensor", "Sensor name contains", "")] temp;
    "gpu" "GPU" "Computer" '\u{e333}' "Graphics load" (112,120) (72,32) false [] gpu_w;
    "battery" "Battery" "Computer" '\u{e1a4}' "Charge of this computer" (144,72) (72,32) false [] battery;
    "uptime" "Uptime" "Computer" '\u{e923}' "Time since restart" (176,64) (80,32) false [] |p| { if p.sys_ready() { let u = p.cx.snap.sys.uptime; let v = if u >= 86400 { format!("{}d {}h", u / 86400, u % 86400 / 3600) } else { format!("{}h {}m", u / 3600, u % 3600 / 60) }; p.stat('\u{e923}', "Uptime", &v, "") } };
    "processes" "Top processes" "Computer" '\u{e241}' "What is using the machine" (240,136) (136,64) false [ch("by", "Sort by", &["cpu", "memory"])] processes;
    "load" "Load average" "Computer" '\u{e8e5}' "1, 5 and 15 minutes" (192,72) (112,32) false [] load;
    "system_info" "System info" "Computer" '\u{e30a}' "Name, OS and processor" (264,96) (136,48) false [] system_info;
    "ip" "Network address" "Computer" '\u{eb2f}' "This computer's local IP" (192,64) (104,32) false [] |p| { if p.sys_ready() { let ip = p.cx.snap.sys.ip.clone(); if ip.is_empty() { p.empty('\u{eb2f}', "No network") } else { p.stat('\u{eb2f}', "Local IP", &ip, "") } } };

    "now_playing" "Now playing" "Music" '\u{e405}' "Track, artist and cover" (320,128) (120,40) false [ch("art", "Cover", &["on", "off"])] now_playing;
    "track_progress" "Track progress" "Music" '\u{e425}' "Position in the song" (304,56) (120,32) false [] track_progress;
    "album_art" "Album art" "Music" '\u{e019}' "Dithered cover" (192,192) (48,48) true [ch("fit", "Fit", &["cover", "contain"])] album_art;

    "ha_sensor" "Sensor" "Home Assistant" '\u{e51e}' "Any entity's value" (152,88) (72,32) false [ENTITY, LABEL] ha_sensor;
    "ha_gauge" "Sensor gauge" "Home Assistant" '\u{e9e4}' "A value on a dial" (120,120) (72,32) false [ENTITY, LABEL, t("min", "Minimum", "0"), t("max", "Maximum", "100")] ha_gauge;
    "ha_graph" "Sensor history" "Home Assistant" '\u{e6e1}' "Last 24 hours" (256,112) (104,56) false [ENTITY, LABEL] ha_graph;
    "ha_state" "On / off" "Home Assistant" '\u{e0f0}' "Lights, switches, doors" (128,96) (72,32) false [ENTITY, LABEL, DIAL] ha_state;
    "ha_climate" "Thermostat" "Home Assistant" '\u{e1ff}' "Current and target" (176,112) (104,48) false [ENTITY, LABEL, DIAL] ha_climate;
    "ha_list" "Entity list" "Home Assistant" '\u{e241}' "Several entities at once" (256,128) (136,48) false [t("entities", "Entities, separated by commas", ""), live("title", "Title", "Home"), DIAL] ha_list;

    "rss" "Headlines" "Web" '\u{e0e5}' "Any RSS or Atom feed" (320,128) (160,48) false [t("url", "Feed address", "https://feeds.bbci.co.uk/news/rss.xml"), live("title", "Title", "News")] rss;
    "crypto" "Crypto price" "Web" '\u{ebc5}' "Price and daily change" (176,88) (88,32) false [t("coin", "Coin (CoinGecko id)", "bitcoin")] crypto;
    "github" "GitHub repo" "Web" '\u{e86f}' "Stars, forks and issues" (208,88) (104,40) false [t("repo", "Repository", "zed-industries/gpui")] github;
    "ping" "Ping" "Web" '\u{ebca}' "Is it up, and how fast" (160,72) (80,32) false [t("host", "Host or host:port", "1.1.1.1")] ping;
    "json" "JSON value" "Web" '\u{ead3}' "One number from any API" (176,88) (72,32) false [t("url", "Address", ""), t("path", "Path, e.g. data.0.price", ""), live("label", "Label", "Value"), live("unit", "Unit", "")] json;

    "command" "Command output" "Custom" '\u{eb8e}' "Runs on this computer every 30 s" (240,88) (72,32) false [t("command", "Shell command", ""), live("label", "Label", "")] command;
    "note" "Note" "Custom" '\u{f1fc}' "Your own words" (208,112) (48,32) false [live("text", "Text", "Drag me anywhere"), ch("align", "Align", &["left", "center", "right"]), ch("size", "Text size", &["auto", "small", "medium", "large"])] note;
    "todo" "Checklist" "Custom" '\u{e834}' "Start an item with x when done" (208,128) (104,48) false [live("title", "Title", "To do"), live("items", "Items, separated by ;", "Water plants; x Buy milk; Call home")] todo;
    "quote" "Daily proverb" "Custom" '\u{e244}' "A new one each day" (304,96) (136,56) false [] quote;
    "image" "Picture" "Custom" '\u{e3f4}' "Dithered PNG, JPEG, WebP or GIF" (192,128) (24,24) true [Field { key: "path", label: "File", kind: FieldKind::File, default: "" }, ch("fit", "Fit", &["cover", "contain"])] picture;
    "qr" "QR code" "Custom" '\u{ef6b}' "Link, Wi-Fi or text" (128,128) (56,56) true [live("text", "Contents", "https://www.elecrow.com")] qr;
    "label" "Heading" "Custom" '\u{e264}' "Plain text, fills its box" (176,40) (24,16) true [live("text", "Text", "Heading"), ch("align", "Align", &["left", "center", "right"])] label;
    "line" "Divider" "Custom" '\u{f108}' "Straight line" (240,8) (4,2) true [ch("style", "Style", &["solid", "dotted"])] divider;
    "box" "Box" "Custom" '\u{eb54}' "Panel to group things" (200,120) (16,16) true [ch("style", "Style", &["outline", "shaded", "black"])] shape;
}

pub fn def(kind: &str) -> Option<&'static Def> { DEFS.iter().find(|d| d.kind == kind) }
pub fn prop<'a>(d: &Def, p: &'a Props, key: &str) -> &'a str {
    match p.get(key) { Some(v) => v, None => d.fields.iter().find(|f| f.key == key).map_or("", |f| f.default) }
}

fn padding(w: &Widget, d: &Def) -> i32 {
    let frame = w.props.get("frame").map(|s| s.as_str()).unwrap_or(FRAME.default);
    if d.bare { 0 } else if frame == "none" { 2 } else if w.h < 48 || w.w < 80 { 7 } else { 10 }
}
/// Where `rows` puts its lines: top of the first, how many fit, height of each.
fn row_layout(h: i32, title: &str, n: usize) -> (i32, usize, i32) {
    let y = if !title.is_empty() && h >= 60 { 24 } else { 0 };
    let n = (((h - y) / 19).max(1) as usize).min(n);
    (y, n, ((h - y) / n.max(1) as i32).min(26))
}
fn entities(s: &str) -> Vec<&str> { s.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).collect() }

/// A Home Assistant entity the user can reach with the dial.
#[derive(Clone, Debug, PartialEq)]
pub struct Control { pub entity: String, pub spot: Spot }

/// Everything on the scenes that can be switched, in reading order. Ids stay the same when widgets
/// move, so the display keeps its selection and a late press never lands on a different entity.
pub fn controls(scenes: &[Scene], cx: &Cx) -> Vec<Control> {
    let Some(Out::Ha(m)) = cx.snap.out.get(&Job::Ha) else { return vec![] };
    let mut out = vec![];
    for (si, s) in scenes.iter().enumerate() {
        let mut left: Vec<&Widget> = s.widgets.iter().filter(|w| matches!(w.kind.as_str(), "ha_state" | "ha_climate" | "ha_list")).collect();
        left.sort_by_key(|w| (w.y, w.x));
        while let Some(first) = left.first() {
            // Widgets starting above the middle of the topmost one share its line; read those left to right.
            let mid = first.y + first.h / 2;
            let (mut line, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|w| w.y < mid.max(1));
            left = rest;
            line.sort_by_key(|w| (w.x, w.y));
            for w in line {
                let Some(d) = def(&w.kind) else { continue };
                if prop(d, &w.props, "dial") == "off" { continue; }
                let mut add = |row: usize, id: &str, invert: bool, rect| if controllable(id) && m.contains_key(id) {
                    let key = crc32(&[&w.id.to_le_bytes(), &(row as u32).to_le_bytes(), id.as_bytes()]);
                    out.push(Control { entity: id.into(), spot: Spot { scene: si as u8, invert, id: key, rect } });
                };
                if w.kind == "ha_list" {
                    let (pad, ids) = (padding(w, d), entities(prop(d, &w.props, "entities")));
                    let (y, n, rh) = row_layout(w.h - 2 * pad, prop(d, &w.props, "title").trim(), ids.len());
                    for (i, id) in ids.iter().take(n).enumerate() { add(i, id, true, (w.x + pad - 2, w.y + pad + y + i as i32 * rh, w.w - 2 * pad + 4, rh)); }
                } else { add(0, prop(d, &w.props, "entity").trim(), false, (w.x, w.y, w.w, w.h)); }
            }
        }
    }
    out.truncate(MAX_CONTROLS);
    out
}

pub fn render(w: &Widget, cx: &Cx) -> Canvas {
    let mut out = Canvas::new(w.w, w.h);
    let Some(d) = def(&w.kind) else {
        out.stroke_round(0, 0, w.w, w.h, 8, 2);
        out.text_in("Unknown widget", (8, 0, w.w - 16, w.h), 13.0, Semi, Center);
        return out;
    };
    let frame = w.props.get("frame").map(|s| s.as_str()).unwrap_or(FRAME.default);
    let pad = padding(w, d);
    let mut p = P { c: Canvas::new(w.w - 2 * pad, w.h - 2 * pad), w: w.w - 2 * pad, h: w.h - 2 * pad, cx, props: &w.props, def: d };
    (d.draw)(&mut p);
    if !d.bare && frame == "filled" {
        p.c.invert();
        out.round_rect(0, 0, w.w, w.h, 10, true);
    } else if !d.bare && frame == "outline" {
        out.stroke_round(0, 0, w.w, w.h, 10, 2);
    }
    out.blit(&p.c, pad, pad);
    out
}

pub struct P<'a> { c: Canvas, w: i32, h: i32, cx: &'a Cx<'a>, props: &'a Props, def: &'static Def }

pub fn bytes(b: f64) -> String {
    let u = ["B", "KB", "MB", "GB", "TB"];
    let (mut v, mut i) = (b, 0);
    while v >= 1000.0 && i < 4 { v /= 1024.0; i += 1; }
    if v < 10.0 && i > 0 { format!("{v:.1} {}", u[i]) } else { format!("{v:.0} {}", u[i]) }
}
fn round_temp(v: f32) -> String { let r = v.round(); format!("{}°", if r == 0.0 { 0.0 } else { r }) }

impl<'a> P<'a> {
    fn get(&self, k: &str) -> &'a str {
        match self.props.get(k) { Some(v) => v.trim(), None => self.def.fields.iter().find(|f| f.key == k).map_or("", |f| f.default) }
    }
    fn small(&self) -> bool { self.h < 44 }
    fn time(&self, h: u32, m: u32) -> String {
        if self.cx.set.clock24 { format!("{h}:{m:02}") } else { format!("{}:{m:02}", if h % 12 == 0 { 12 } else { h % 12 }) }
    }
    fn iso(&self, s: &str) -> String {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").map(|t| self.time(t.hour(), t.minute())).unwrap_or_else(|_| "–".into())
    }

    fn empty(&mut self, icon: char, msg: &str) {
        let (w, h) = (self.w, self.h);
        let i = (h - 34).min(28);
        if i >= 16 { self.c.icon(icon, (w - i) / 2, 2, i, true); self.c.paragraph(msg, (0, i + 4, w, h - i - 4), 11.0, 14.0, Medium, Center); }
        else { self.c.paragraph(msg, (0, 0, w, h), 10.0, 13.0, Medium, Center); }
    }
    fn job(&mut self, j: Job) -> Option<&'a Out> {
        if let Some(o) = self.cx.snap.out.get(&j) { return Some(o); }
        let m = self.cx.snap.err.get(&j).cloned().unwrap_or_else(|| "Loading…".into());
        self.empty(self.def.icon, &m);
        None
    }
    fn weather(&mut self) -> Option<&'a Weather> {
        match weather_query(self.cx.set) {
            None => { self.empty(self.def.icon, "Set your city in Settings"); None }
            Some(q) => match self.job(Job::Weather(q))? { Out::Weather(w) => Some(w), _ => None },
        }
    }
    fn sys_ready(&mut self) -> bool { if !self.cx.snap.sys.ready { self.empty(self.def.icon, "Reading…"); } self.cx.snap.sys.ready }
    fn entity(&mut self, id: &str) -> Option<&'a HaState> {
        if self.cx.set.ha_url.trim().is_empty() || self.cx.set.ha_token.trim().is_empty() { self.empty('\u{e88a}', "Connect Home Assistant in Settings"); return None; }
        if id.is_empty() { self.empty('\u{e88a}', "Choose an entity"); return None; }
        let Out::Ha(m) = self.job(Job::Ha)? else { return None };
        let e = m.get(id);
        if e.is_none() { self.empty('\u{e88a}', &format!("{id} not found")); }
        e
    }

    // ---- shared layouts ------------------------------------------------------------------------
    fn head(&mut self, icon: char, label: &str) -> i32 {
        let isz = if self.w >= 70 { 18 } else { 0 };
        if isz > 0 { self.c.icon(icon, 0, 0, isz, true); }
        self.c.text_in(label, (if isz > 0 { isz + 5 } else { 0 }, 0, self.w - if isz > 0 { isz + 5 } else { 0 }, 18), 14.0, Semi, Left);
        22
    }
    /// Icon + label on top, one big value, optional caption. Collapses to a single row when short.
    fn stat(&mut self, icon: char, label: &str, value: &str, sub: &str) {
        let (w, h) = (self.w, self.h);
        if self.small() {
            let vw = if label.is_empty() { w } else { w * 6 / 10 };
            let px = Canvas::fit(value, vw, h, 11.0, 24.0, Bold);
            let used = Canvas::text_width(value, px, Bold) as i32;
            self.c.text_in(value, (w - used - 1, 0, used + 1, h), px, Bold, Right);
            let room = w - used - 8;
            let x = if room > 60 { let i = h.min(20); self.c.icon(icon, 0, (h - i) / 2, i, true); i + 5 } else { 0 };
            if room - x > 14 { self.c.text_in(label, (x, 0, room - x, h), 14f32.min(h as f32 * 0.7), Semi, Left); }
            return;
        }
        let top = if label.is_empty() { 0 } else { self.head(icon, label) };
        let sub_h = if sub.is_empty() || h - top < 40 { 0 } else { 18 };
        let px = Canvas::fit(value, w, h - top - sub_h - 4, 11.0, 96.0, Bold);
        self.c.text_in(value, (0, top, w, h - top - sub_h), px, Bold, Left);
        if sub_h > 0 { self.c.text_in(sub, (0, h - sub_h, w, sub_h), 13.0, Medium, Left); }
    }
    /// Label and value above a bar.
    fn meter(&mut self, label: &str, value: &str, frac: f32) {
        let (w, h) = (self.w, self.h);
        let bh = (h * 2 / 5).clamp(6, 22);
        let th = h - bh - 2;
        let px = (th as f32 * 0.85).clamp(10.0, 20.0);
        let vw = (Canvas::text_width(value, px, Bold) as i32 + 1).min(w);
        self.c.text_in(value, (w - vw, 0, vw, th), px, Bold, Right);
        if w - vw > 24 { self.c.text_in(label, (0, 0, w - vw - 6, th), px.min(15.0), Semi, Left); }
        self.c.bar(0, h - bh, w, bh, frac);
    }
    fn gauge(&mut self, icon: char, label: &str, value: &str, frac: f32) {
        let (w, h) = (self.w, self.h);
        let lab = 18;
        let r = (w as f32 / 2.0).min((h - lab) as f32 / 1.72);
        if r < 26.0 {
            if h >= 30 { self.meter(label, value, frac) } else { self.stat(icon, label, value, "") }
            return;
        }
        let (cx, cy) = (w as f32 / 2.0, r + ((h - lab) as f32 - r * 1.72).max(0.0) / 2.0);
        let t = (r * 0.2).clamp(5.0, 16.0);
        self.c.arc(cx, cy, r, t, -0.375, 0.375, 3);
        self.c.arc(cx, cy, r, 1.5, -0.375, 0.375, 16);
        self.c.arc(cx, cy, r - t + 1.5, 1.5, -0.375, 0.375, 16);
        let f = frac.clamp(0.0, 1.0);
        if f > 0.004 { self.c.arc(cx, cy, r, t, -0.375, -0.375 + 0.75 * f, 16); }
        let iw = ((r - t) * 1.7) as i32;
        let px = Canvas::fit(value, iw, (r * 0.62) as i32, 10.0, 60.0, Bold);
        self.c.text_in(value, (cx as i32 - iw / 2, cy as i32 - 20, iw, 40), px, Bold, Center);
        self.c.text_in(label, (0, h - lab, w, lab), 14.0, Semi, Center);
    }
    fn graph(&mut self, label: &str, value: &str, series: &[f32], range: Option<(f32, f32)>) {
        let (w, h) = (self.w, self.h);
        let vw = Canvas::text_width(value, 18.0, Bold) as i32 + 1;
        self.c.text_in(value, (w - vw, 0, vw, 20), 18.0, Bold, Right);
        if w - vw > 24 { self.c.text_in(label, (0, 0, w - vw - 6, 20), 14.0, Semi, Left); }
        let (y0, gh) = (26, h - 27);
        if gh < 8 { return; }
        self.c.rect(0, h - 1, w, 1, true);
        if series.len() < 2 { return; }
        let (mut lo, mut hi) = range.unwrap_or_else(|| series.iter().fold((f32::MAX, f32::MIN), |a, v| (a.0.min(*v), a.1.max(*v))));
        if hi - lo < 1e-3 { lo -= 1.0; hi += 1.0; }
        let y = |v: f32| y0 as f32 + (gh - 3) as f32 * (1.0 - ((v - lo) / (hi - lo)).clamp(0.0, 1.0)) + 1.0;
        let at = |x: i32| { let p = x as f32 / (w - 1).max(1) as f32 * (series.len() - 1) as f32; let i = (p as usize).min(series.len() - 2); series[i] + (series[i + 1] - series[i]) * (p - i as f32) };
        for x in 0..w { let yy = y(at(x)) as i32; self.c.shade(x, yy, 1, h - 1 - yy, 4); }
        for x in 1..w { self.c.line(x as f32 - 1.0, y(at(x - 1)), x as f32, y(at(x)), 2.2); }
    }
    fn rows(&mut self, title: &str, rows: &[(String, String)]) {
        let (w, h) = (self.w, self.h);
        let (y, n, rh) = row_layout(h, title, rows.len());
        if y > 0 { self.c.text_in(title, (0, 0, w, 18), 14.0, Bold, Left); self.c.rect(0, 20, w, 2, true); }
        if n == 0 { return; }
        let px = (rh as f32 * 0.66).clamp(11.0, 16.0);
        for (i, (a, b)) in rows.iter().take(n).enumerate() {
            let yy = y + i as i32 * rh;
            let bw = (Canvas::text_width(b, px, Bold) as i32 + 1).min(w * 6 / 10);
            self.c.text_in(b, (w - bw, yy, bw, rh), px, Bold, Right);
            self.c.text_in(a, (0, yy, w - bw - 6, rh), px, Medium, Left);
        }
    }
}

// ---- time ------------------------------------------------------------------------------------------
fn clock(p: &mut P) {
    let n = p.cx.now;
    let h24 = match p.get("format") { "24h" => true, "12h" => false, _ => p.cx.set.clock24 };
    let h = if h24 { n.hour() } else { let h = n.hour() % 12; if h == 0 { 12 } else { h } };
    let s = format!("{h}:{:02}", n.minute());
    let (w, hh) = (p.w, p.h);
    let ap = if h24 { 0 } else { (hh / 4).clamp(12, 26) };
    // Size against the widest possible time so digits do not change size through the day.
    let px = Canvas::fit("00:00", w - if ap > 0 { ap * 2 } else { 0 }, hh - 4, 12.0, 220.0, Bold);
    let tw = Canvas::text_width(&s, px, Bold) as i32;
    let apw = if ap > 0 { Canvas::text_width("PM", ap as f32, Bold) as i32 + 4 } else { 0 };
    let x = (w - tw - apw) / 2;
    p.c.text_in(&s, (x, 0, tw + 2, hh), px, Bold, Left);
    if ap > 0 {
        let base = (hh as f32 + px * 0.727) / 2.0;
        p.c.text(if n.hour() < 12 { "AM" } else { "PM" }, x + tw + 4, base as i32, ap as f32, Bold, true);
    }
}
fn analog(p: &mut P) {
    let r = p.w.min(p.h) as f32 / 2.0;
    let (cx, cy) = (p.w as f32 / 2.0, p.h as f32 / 2.0);
    p.c.arc(cx, cy, r, (r / 20.0).max(2.0), 0.0, 1.0, 16);
    let pt = |t: f32, d: f32| { let a = t * std::f32::consts::TAU; (cx + a.sin() * d, cy - a.cos() * d) };
    let nums = p.get("numerals") == "on" && r > 44.0;
    for i in 0..12 {
        let t = i as f32 / 12.0;
        let big = i % 3 == 0;
        if nums {
            let (x, y) = pt(t, r * 0.78);
            let s = if i == 0 { 12 } else { i }.to_string();
            p.c.text_in(&s, (x as i32 - 14, y as i32 - 10, 28, 20), r * 0.24, Bold, Center);
        } else {
            let ((a, b), (c, d)) = (pt(t, r * 0.92), pt(t, r * if big { 0.74 } else { 0.83 }));
            p.c.line(a, b, c, d, if big { (r / 16.0).max(3.0) } else { 2.0 });
        }
    }
    let n = p.cx.now;
    let m = n.minute() as f32 / 60.0;
    let (hx, hy) = pt(((n.hour() % 12) as f32 + m) / 12.0, r * 0.48);
    let (mx, my) = pt(m, r * 0.72);
    p.c.line(cx, cy, hx, hy, (r / 9.0).max(4.0));
    p.c.line(cx, cy, mx, my, (r / 15.0).max(3.0));
    p.c.disc(cx, cy, (r / 10.0).max(4.0), true);
}
fn date(p: &mut P) {
    let n = p.cx.now;
    let (w, h) = (p.w, p.h);
    let (wd, d, m) = (n.format("%A").to_string(), n.day().to_string(), n.format("%B").to_string());
    if h < 70 {
        let long = format!("{wd}, {d} {m}");
        let s = if Canvas::text_width(&long, 13.0, Semi) <= w as f32 { long } else { n.format("%a %-d %b").to_string() };
        let px = Canvas::fit(&s, w, h, 11.0, 34.0, Semi);
        p.c.text_in(&s, (0, 0, w, h), px, Semi, Center);
        return;
    }
    let band = (h / 5).clamp(18, 30);
    let px = Canvas::fit("Wednesday", w, band, 11.0, 24.0, Semi);
    p.c.text_in(&wd, (0, 0, w, band), px, Semi, Center);
    let dp = Canvas::fit("30", w, h - 2 * band - 6, 16.0, 160.0, Bold);
    p.c.text_in(&d, (0, band, w, h - 2 * band), dp, Bold, Center);
    p.c.text_in(&m, (0, h - band, w, band), px, Medium, Center);
}
fn first_day(p: &P) -> Weekday { if p.get("start") == "Sunday" { Weekday::Sun } else { Weekday::Mon } }
fn week_letters(sun: bool) -> [&'static str; 7] { if sun { ["S", "M", "T", "W", "T", "F", "S"] } else { ["M", "T", "W", "T", "F", "S", "S"] } }
fn month(p: &mut P) {
    let n = p.cx.now.date_naive();
    let (w, h) = (p.w, p.h);
    let first = n.with_day(1).unwrap();
    let sun = first_day(p) == Weekday::Sun;
    let lead = if sun { first.weekday().num_days_from_sunday() } else { first.weekday().num_days_from_monday() } as i32;
    let days = (first + chrono::Months::new(1)).signed_duration_since(first).num_days() as i32;
    let weeks = (lead + days + 6) / 7;
    let title = if h >= 112 { 20 } else { 0 };
    if title > 0 { p.c.text_in(&n.format("%B %Y").to_string(), (0, 0, w, 16), 14.0, Bold, Left); }
    let rh = (h - title) / (weeks + 1);
    let cw = w / 7;
    let px = (rh as f32 * 0.82).min(cw as f32 * 0.62).clamp(9.0, 18.0);
    for (i, l) in week_letters(sun).iter().enumerate() { p.c.text_in(l, (i as i32 * cw, title, cw, rh), px, Bold, Center); }
    for d in 1..=days {
        let i = lead + d - 1;
        let (x, y) = (i % 7 * cw, title + (i / 7 + 1) * rh);
        if d == n.day() as i32 {
            let mut c = Canvas::new(cw, rh);
            c.text_in(&d.to_string(), (0, 0, cw, rh), px, Bold, Center);
            c.invert();
            p.c.round_rect(x, y, cw, rh, 4, true);
            for yy in 1..rh - 1 { for xx in 2..cw - 2 { p.c.set(x + xx, y + yy, c.get(xx, yy)); } }
        } else { p.c.text_in(&d.to_string(), (x, y, cw, rh), px, Medium, Center); }
    }
}
fn week(p: &mut P) {
    let n = p.cx.now.date_naive();
    let sun = first_day(p) == Weekday::Sun;
    let back = if sun { n.weekday().num_days_from_sunday() } else { n.weekday().num_days_from_monday() } as i64;
    let (cw, h) = (p.w / 7, p.h);
    for i in 0..7 {
        let d = n + chrono::Duration::days(i - back);
        let mut c = Canvas::new(cw - 2, h);
        let top = h * 2 / 5;
        c.text_in(&d.format("%a").to_string()[..if cw > 34 { 3 } else { 1 }], (0, 2, cw - 2, top), (top as f32 * 0.8).clamp(9.0, 15.0), Semi, Center);
        c.text_in(&d.day().to_string(), (0, top, cw - 2, h - top - 2), Canvas::fit("30", cw - 6, h - top - 6, 10.0, 34.0, Bold), Bold, Center);
        let x = i as i32 * cw + 1;
        if d == n { c.invert(); p.c.round_rect(x, 0, cw - 2, h, 6, true); for y in 0..h { for xx in 0..cw - 2 { if !c.get(xx, y) { p.c.set(x + xx, y, false); } } }
            for (a, b) in [(0, 0), (cw - 3, 0), (0, h - 1), (cw - 3, h - 1)] { p.c.set(x + a, b, false); } }
        else { p.c.stamp(&c, x, 0); }
    }
}
fn world(p: &mut P) {
    let z = p.get("tz");
    let Ok(tz) = z.parse::<chrono_tz::Tz>() else { return p.empty('\u{e894}', "Use a zone like Europe/Paris") };
    let t = p.cx.now.with_timezone(&tz);
    let l = p.get("label");
    let label = if l.is_empty() { z.rsplit('/').next().unwrap_or(z).replace('_', " ") } else { l.to_string() };
    let diff = t.date_naive().signed_duration_since(p.cx.now.date_naive()).num_days();
    let ap = if p.cx.set.clock24 { "" } else if t.hour() < 12 { " am" } else { " pm" };
    let v = p.time(t.hour(), t.minute()) + ap;
    p.stat('\u{e894}', &label, &v, match diff { 0 => "Today", 1 => "Tomorrow", -1 => "Yesterday", _ => "" });
}
fn countdown(p: &mut P) {
    let s = p.get("date");
    let today = p.cx.now.date_naive();
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().or_else(|| {
        let f = |y: i32| NaiveDate::parse_from_str(&format!("{y}-{s}"), "%Y-%m-%d").ok();
        (today.year()..today.year() + 9).filter_map(f).find(|d| *d >= today)
    });
    let Some(d) = d else { return p.empty('\u{ea5b}', "Enter a date like 2027-06-30") };
    let n = d.signed_duration_since(today).num_days();
    let label = p.get("label").to_string();
    let (v, sub) = match n { 0 => ("Today".to_string(), "".to_string()), n => (n.abs().to_string(), format!("day{} {}", if n.abs() == 1 { "" } else { "s" }, if n > 0 { "to go" } else { "ago" })) };
    p.stat('\u{ea5b}', &label, &v, &sub);
}
fn day_progress(p: &mut P) { let n = p.cx.now; let f = (n.hour() * 60 + n.minute()) as f32 / 1440.0; p.meter("Today", &format!("{:.0}%", f * 100.0), f) }
fn year_progress(p: &mut P) {
    let n = p.cx.now;
    let len = if n.date_naive().leap_year() { 366.0 } else { 365.0 };
    let f = (n.ordinal0() as f32 + n.hour() as f32 / 24.0) / len;
    p.meter(&n.year().to_string(), &format!("{:.0}%", (f * 100.0).floor()), f)
}
/// 0 = new, 0.5 = full. Good to within about half a day.
pub fn moon_age(t: DateTime<Local>) -> f64 {
    let new = chrono::Utc.with_ymd_and_hms(2000, 1, 6, 18, 14, 0).unwrap();
    (t.with_timezone(&chrono::Utc).signed_duration_since(new).num_seconds() as f64 / 86400.0 / 29.530588853).rem_euclid(1.0)
}
fn moon(p: &mut P) {
    let a = moon_age(p.cx.now);
    let name = ["New moon", "Waxing crescent", "First quarter", "Waxing gibbous", "Full moon", "Waning gibbous", "Last quarter", "Waning crescent"][((a * 8.0).round() as usize) % 8];
    let south = p.cx.set.lat.is_some_and(|l| l < 0.0);
    let cap = if p.h > 80 { 20 } else { 0 };
    let r = (p.w.min(p.h - cap) as f32 / 2.0 - 1.0).max(4.0);
    let (cx, cy) = (p.w as f32 / 2.0, (p.h - cap) as f32 / 2.0);
    let k = (a * std::f64::consts::TAU).cos() as f32;
    for y in -(r as i32)..=r as i32 { for x in -(r as i32)..=r as i32 {
        let (fx, fy) = (x as f32, y as f32);
        if fx * fx + fy * fy > r * r { continue; }
        let half = (r * r - fy * fy).sqrt();
        let sx = if south { -fx } else { fx };
        let lit = if a < 0.5 { sx > half * k } else { sx < -half * k };
        if !lit { p.c.set((cx + fx) as i32, (cy + fy) as i32, true); }
    } }
    p.c.arc(cx, cy, r + 0.5, 2.0, 0.0, 1.0, 16);
    if cap > 0 { let (w, h) = (p.w, p.h); let px = Canvas::fit(name, w, 16, 10.0, 14.0, Semi); p.c.text_in(name, (0, h - 17, w, 17), px, Semi, Center); }
}

// ---- weather ---------------------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq)]
enum Sky { Clear, Partly, Cloud, Fog, Rain, Snow, Storm }
fn sky(code: u32) -> (Sky, &'static str) {
    match code {
        0 => (Sky::Clear, "Clear"), 1 => (Sky::Clear, "Mostly clear"), 2 => (Sky::Partly, "Partly cloudy"), 3 => (Sky::Cloud, "Overcast"),
        45 | 48 => (Sky::Fog, "Fog"), 51..=57 => (Sky::Rain, "Drizzle"), 61 | 63 => (Sky::Rain, "Rain"), 65 => (Sky::Rain, "Heavy rain"), 66 | 67 => (Sky::Rain, "Freezing rain"),
        71..=77 => (Sky::Snow, "Snow"), 80..=82 => (Sky::Rain, "Showers"), 85 | 86 => (Sky::Snow, "Snow showers"), 95..=99 => (Sky::Storm, "Thunderstorm"), _ => (Sky::Cloud, "Unknown"),
    }
}
fn draw_sky(c: &mut Canvas, code: u32, day: bool, x: i32, y: i32, s: i32) {
    let k = sky(code).0;
    let orb = if day { '\u{e430}' } else { '\u{ef44}' };
    match k {
        Sky::Clear => return c.icon(orb, x, y, s, true),
        Sky::Fog => return c.icon('\u{e818}', x, y, s, true),
        Sky::Cloud => return c.icon('\u{e2bd}', x, y, s, true),
        _ => {}
    }
    if k == Sky::Partly {
        let o = s * 6 / 10;
        c.icon(orb, x + s - o, y, o, true);
        let cs = s * 86 / 100;
        for (dx, dy) in [(-2, 0), (2, 0), (0, -2), (0, 2), (-1, -1), (1, 1), (1, -1), (-1, 1)] { c.icon('\u{e2bd}', x + dx, y + s - cs + dy + s / 14, cs, false); }
        c.icon('\u{e2bd}', x, y + s - cs + s / 14, cs, true);
        return;
    }
    let cs = s * 86 / 100;
    c.icon('\u{e2bd}', x + (s - cs) / 2, y - s / 8, cs, true);
    let (f, top) = (s as f32, y as f32 + s as f32 * 0.68);
    let th = (f / 16.0).max(2.0);
    for i in 0..3 {
        let bx = x as f32 + f * (0.28 + 0.22 * i as f32);
        match k {
            Sky::Rain => c.line(bx + f * 0.05, top + 1.0, bx - f * 0.05, top + f * 0.24, th),
            Sky::Snow => c.disc(bx, top + f * if i == 1 { 0.22 } else { 0.1 }, (f / 17.0).max(1.6), true),
            _ => if i == 1 { let z = [(0.08, 0.0), (-0.06, 0.14), (0.07, 0.14), (-0.05, 0.3)]; for q in z.windows(2) { c.line(bx + f * q[0].0, top + f * q[0].1, bx + f * q[1].0, top + f * q[1].1, th); } }
                 else { c.line(bx + f * 0.03, top + 1.0, bx - f * 0.03, top + f * 0.16, th) },
        }
    }
}
fn weather(p: &mut P) {
    let Some(w) = p.weather() else { return };
    let (pw, ph) = (p.w, p.h);
    let t = round_temp(w.temp);
    if ph < 66 {
        let i = ph.min(pw / 2);
        draw_sky(&mut p.c, w.code, w.day, 0, (ph - i) / 2, i);
        let px = Canvas::fit(&t, pw - i - 6, ph, 12.0, 60.0, Bold);
        return p.c.text_in(&t, (i + 6, 0, pw - i - 6, ph), px, Bold, Right);
    }
    let foot = if ph >= 96 { 38 } else { 20 };
    let i = (ph - foot).min(pw * 45 / 100);
    draw_sky(&mut p.c, w.code, w.day, 0, (ph - foot - i) / 2, i);
    let px = Canvas::fit(&t, pw - i - 8, ph - foot - 6, 14.0, 96.0, Bold);
    p.c.text_in(&t, (i + 8, 0, pw - i - 8, ph - foot), px, Bold, Right);
    p.c.text_in(sky(w.code).1, (0, ph - foot, pw, 20), 16.0, Semi, Left);
    if foot > 20 {
        let hl = w.days.first().map(|d| format!("H {}  L {}", round_temp(d.hi), round_temp(d.lo))).unwrap_or_default();
        let full = format!("{hl}   Feels {}", round_temp(w.feels));
        let s = if Canvas::text_width(&full, 13.0, Medium) <= pw as f32 { full } else { hl };
        p.c.text_in(&s, (0, ph - 18, pw, 18), 13.0, Medium, Left);
    }
}
fn columns(p: &mut P, cols: &[(String, u32, bool, String, String)]) {
    let n = ((p.w / 46).max(1) as usize).min(cols.len()) as i32;
    if n == 0 { return; }
    let (cw, h) = (p.w / n, p.h);
    let two = h >= 84;
    for (i, (top, code, day, a, b)) in cols.iter().take(n as usize).enumerate() {
        let x = i as i32 * cw;
        p.c.text_in(top, (x, 0, cw, 18), 14.0, Semi, Center);
        let foot = if two { 38 } else { 20 };
        let s = (h - 20 - foot).min(cw - 6).min(56);
        draw_sky(&mut p.c, *code, *day, x + (cw - s) / 2, 20 + (h - 20 - foot - s) / 2, s);
        p.c.text_in(a, (x, h - foot, cw, 20), 17.0, Bold, Center);
        if two { p.c.text_in(b, (x, h - 17, cw, 17), 13.0, Medium, Center); }
    }
}
fn hourly(p: &mut P) {
    let Some(w) = p.weather() else { return };
    let step = p.get("step").split(' ').next().and_then(|s| s.parse::<usize>().ok()).unwrap_or(1).clamp(1, 6);
    let c: Vec<_> = w.hours.iter().step_by(step).map(|h| {
        let hr: u32 = h.time.get(11..13).and_then(|s| s.parse().ok()).unwrap_or(0);
        let l = if p.cx.set.clock24 { format!("{hr:02}h") } else { format!("{}{}", if hr % 12 == 0 { 12 } else { hr % 12 }, if hr < 12 { "am" } else { "pm" }) };
        (l, h.code, h.day, round_temp(h.temp), format!("{:.0}%", h.rain))
    }).collect();
    columns(p, &c);
}
fn forecast(p: &mut P) {
    let Some(w) = p.weather() else { return };
    let skip = (p.get("from") == "tomorrow") as usize;
    let c: Vec<_> = w.days.iter().skip(skip).map(|d| {
        let l = NaiveDate::parse_from_str(&d.date, "%Y-%m-%d").map(|x| if x == p.cx.now.date_naive() { "Today".into() } else { x.format("%a").to_string() }).unwrap_or_default();
        (l, d.code, true, round_temp(d.hi), round_temp(d.lo))
    }).collect();
    columns(p, &c);
}
fn sun_times(p: &mut P) {
    let Some(w) = p.weather() else { return };
    let Some(d) = w.days.first() else { return };
    let (up, down) = (p.iso(&d.sunrise), p.iso(&d.sunset));
    let (pw, h) = (p.w, p.h);
    if h < 66 {
        let half = pw / 2;
        for (i, (ic, s)) in [('\u{e1c6}', &up), ('\u{ef44}', &down)].into_iter().enumerate() {
            let x = i as i32 * half;
            let k = h.min(22);
            p.c.icon(ic, x, (h - k) / 2, k, true);
            let px = Canvas::fit(s, half - k - 8, h, 11.0, 26.0, Bold);
            p.c.text_in(s, (x + k + 4, 0, half - k - 6, h), px, Bold, Left);
        }
        return;
    }
    let base = h - 22;
    let r = (pw as f32 / 2.0 - 10.0).min(base as f32 - 8.0);
    let cx = pw as f32 / 2.0;
    p.c.rect(0, base, pw, 2, true);
    for i in 0..=40 { let a = std::f32::consts::PI * i as f32 / 40.0; p.c.disc(cx - a.cos() * r, base as f32 - a.sin() * r, 1.2, true); }
    let parse = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok();
    if let (Some(a), Some(b)) = (parse(&d.sunrise), parse(&d.sunset)) {
        let f = (p.cx.now.naive_local() - a).num_seconds() as f32 / (b - a).num_seconds().max(1) as f32;
        if (0.0..=1.0).contains(&f) {
            let t = f * std::f32::consts::PI;
            let (x, y) = (cx - t.cos() * r, base as f32 - t.sin() * r);
            p.c.disc(x, y, 9.0, false); p.c.disc(x, y, 7.0, true);
        }
    }
    p.c.text_in(&up, (0, base + 4, pw / 2, 18), 15.0, Bold, Left);
    p.c.text_in(&down, (pw / 2, base + 4, pw - pw / 2, 18), 15.0, Bold, Right);
}
fn wind(p: &mut P) {
    let Some(w) = p.weather() else { return };
    let unit = if p.cx.set.imperial { "mph" } else { "km/h" };
    let dir = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"][((w.wind_dir / 45.0).round() as usize) % 8];
    let (pw, h) = (p.w, p.h);
    let r = (pw as f32 / 2.0).min((h - 20) as f32 / 2.0);
    if r < 30.0 { return p.stat('\u{efd8}', "Wind", &format!("{:.0} {unit}", w.wind), &format!("from {dir}")); }
    let (cx, cy) = (pw as f32 / 2.0, r);
    p.c.arc(cx, cy, r, 2.0, 0.0, 1.0, 16);
    for i in 0..16 { let a = i as f32 / 16.0 * std::f32::consts::TAU; let l = if i % 4 == 0 { 7.0 } else { 4.0 }; p.c.line(cx + a.sin() * (r - 3.0), cy - a.cos() * (r - 3.0), cx + a.sin() * (r - 3.0 - l), cy - a.cos() * (r - 3.0 - l), 2.0); }
    // Marker sits on the side the wind comes from, pointing in.
    let a = w.wind_dir.to_radians();
    let q = |d: f32, o: f32| (cx + a.sin() * d + a.cos() * o, cy - a.cos() * d + a.sin() * o);
    for i in 0..=14 { let k = i as f32 / 14.0; let (x0, y0) = q(r - 1.0 - k * 14.0, -(1.0 - k) * 8.0); let (x1, y1) = q(r - 1.0 - k * 14.0, (1.0 - k) * 8.0); p.c.line(x0, y0, x1, y1, 2.0); }
    let px = Canvas::fit("88", (r * 1.0) as i32, (r * 0.6) as i32, 12.0, 60.0, Bold);
    p.c.text_in(&format!("{:.0}", w.wind), ((cx - r) as i32, cy as i32 - 20, (r * 2.0) as i32, 34), px, Bold, Center);
    p.c.text_in(&format!("{unit} {dir}"), (0, h - 17, pw, 17), 13.0, Semi, Center);
}
fn rain(p: &mut P) {
    let Some(w) = p.weather() else { return };
    let v: Vec<f32> = w.hours.iter().take(12).map(|h| h.rain).collect();
    let max = v.iter().cloned().fold(0.0, f32::max);
    let (pw, h) = (p.w, p.h);
    if h < 60 || v.is_empty() { return p.stat('\u{eb3e}', "Rain", &format!("{max:.0}%"), "next 12 h"); }
    p.head('\u{eb3e}', "Rain, next 12 h");
    let s = format!("{max:.0}%");
    let tw = Canvas::text_width(&s, 16.0, Bold) as i32 + 1;
    if pw > 190 { p.c.text_in(&s, (pw - tw, 0, tw, 18), 16.0, Bold, Right); }
    let n = v.len() as i32;
    let gh = h - 26;
    for (i, x) in v.iter().enumerate() {
        let (x0, x1) = (i as i32 * pw / n, (i as i32 + 1) * pw / n - 3);
        let bh = ((gh - 3) as f32 * x / 100.0).round() as i32;
        p.c.shade(x0, 26, x1 - x0, gh, 1);
        p.c.rect(x0, h - bh - 2, x1 - x0, bh + 2, true);
    }
}
fn air(p: &mut P) {
    let Some(q) = air_query(p.cx.set) else { return p.empty('\u{ea35}', "Set your city in Settings") };
    let Some(Out::Air(a, pm25, _)) = p.job(Job::Air(q)) else { return };
    let word = match *a as i32 { ..=50 => "Good", 51..=100 => "Moderate", 101..=150 => "Sensitive groups", 151..=200 => "Unhealthy", 201..=300 => "Very unhealthy", _ => "Hazardous" };
    p.stat('\u{ea35}', "Air quality", &format!("{a:.0}"), &format!("{word} · PM2.5 {pm25:.0}"));
}

// ---- computer --------------------------------------------------------------------------------------
fn cores(p: &mut P) {
    if !p.sys_ready() { return; }
    let v = &p.cx.snap.sys.cores;
    let (w, h) = (p.w, p.h);
    p.head('\u{e9b0}', "CPU cores");
    let n = v.len().max(1) as i32;
    let gap = if w / n > 6 { 3 } else { 1 };
    for (i, c) in v.iter().enumerate() {
        let (a, b) = (i as i32 * w / n, (i as i32 + 1) * w / n - gap);
        let bh = ((h - 26) as f32 * c.clamp(0.0, 100.0) / 100.0).round() as i32;
        p.c.shade(a, 24, b - a, h - 24, 2);
        p.c.rect(a, h - bh - 2, b - a, bh + 2, true);
    }
}
fn disk(p: &mut P) {
    if !p.sys_ready() { return; }
    let m = p.get("mount");
    let d = &p.cx.snap.sys.disks;
    let f = if m.is_empty() { d.iter().find(|d| d.mount == "/" || d.mount.starts_with("C:")).or(d.first()) } else { d.iter().find(|d| d.mount.to_lowercase().trim_end_matches(['/', '\\']) == m.to_lowercase().trim_end_matches(['/', '\\'])) };
    let Some(d) = f else { return p.empty('\u{e1db}', "Drive not found") };
    let name = if m.is_empty() { "Disk".to_string() } else { d.mount.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or(&d.mount).to_string() };
    p.meter(&name, &format!("{} free", bytes(d.free as f64)), 1.0 - d.free as f32 / d.total.max(1) as f32);
}
fn net(p: &mut P) {
    if !p.sys_ready() { return; }
    let s = &p.cx.snap.sys;
    let half = p.h / 2;
    for (i, (ic, v)) in [('\u{e5db}', s.down), ('\u{e5d8}', s.up)].into_iter().enumerate() {
        let (y, k) = (i as i32 * half, half.min(26));
        p.c.icon(ic, 0, y + (half - k) / 2, k, true);
        let t = format!("{}/s", bytes(v));
        let px = Canvas::fit("888.8 MB/s", p.w - k - 6, half - 2, 10.0, 40.0, Bold);
        p.c.text_in(&t, (k + 6, y, p.w - k - 6, half), px, Bold, Right);
    }
}
fn net_graph(p: &mut P) {
    if !p.sys_ready() { return; }
    let s = &p.cx.snap.sys;
    let (l, v, h) = if p.get("dir") == "upload" { ("Upload", s.up, &s.h_up) } else { ("Download", s.down, &s.h_down) };
    let h: Vec<f32> = h.iter().copied().collect();
    let top = h.iter().cloned().fold(10_240.0, f32::max);
    p.graph(l, &format!("{}/s", bytes(v)), &h, Some((0.0, top)));
}
fn deg(p: &P, c: f32) -> String { p.cx.set.pc_temp(c) }
fn temps(p: &mut P) {
    if !p.sys_ready() { return; }
    let t = &p.cx.snap.sys.temps;
    if t.is_empty() { return p.empty('\u{e1ff}', "No sensors available on this system"); }
    let r: Vec<_> = t.iter().map(|(n, v)| (n.clone(), deg(p, *v))).collect();
    p.rows("Temperatures", &r);
}
/// The names a "Sensors" field holds.
pub fn chosen(v: &str) -> Vec<&str> { v.lines().map(str::trim).filter(|s| !s.is_empty()).collect() }
fn temp_pick(p: &mut P) {
    if !p.sys_ready() { return; }
    let names = chosen(p.get("sensors"));
    if names.is_empty() { return p.empty('\u{e1ff}', "Pick sensors in the panel on the right"); }
    let t = &p.cx.snap.sys.temps;
    let r: Vec<_> = names.iter().map(|n| (n.to_string(), t.iter().find(|t| t.0 == *n).map_or("–".into(), |t| deg(p, t.1)))).collect();
    let title = p.get("title").to_string();
    p.rows(&title, &r);
}
fn temp(p: &mut P) {
    if !p.sys_ready() { return; }
    let q = p.get("sensor").to_lowercase();
    match p.cx.snap.sys.temps.iter().find(|t| q.is_empty() || t.0.to_lowercase().contains(&q)) {
        Some((n, v)) => { let v = deg(p, *v); p.stat('\u{f076}', if q.is_empty() { "Hottest" } else { n }, &v, if q.is_empty() { n } else { "" }) }
        None => p.empty('\u{f076}', "No such sensor on this system"),
    }
}
fn gpu_w(p: &mut P) {
    if !p.sys_ready() { return; }
    match p.cx.snap.sys.gpu { Some(v) => p.gauge('\u{e333}', "GPU", &format!("{v:.0}%"), v / 100.0), None => p.empty('\u{e333}', "GPU load is not available here") }
}
fn battery(p: &mut P) {
    if !p.sys_ready() { return; }
    let Some((v, plug)) = p.cx.snap.sys.battery else { return p.empty('\u{e1a4}', "No battery") };
    let (w, h) = (p.w, p.h);
    let s = format!("{v:.0}%");
    let bw = (h * 2).min(w * 55 / 100).min(90);
    let bh = (bw / 2).min(h);
    let y = (h - bh) / 2;
    p.c.stroke_round(0, y, bw - 4, bh, 5, 2);
    p.c.rect(bw - 4, y + bh / 3, 4, bh / 3, true);
    let f = ((bw - 12) as f32 * v / 100.0) as i32;
    p.c.round_rect(4, y + 4, f, bh - 8, 2, true);
    if plug && bh > 16 {
        let k = bh - 6;
        for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-2, 0), (2, 0)] { p.c.icon('\u{ea0b}', (bw - 4 - k) / 2 + dx, y + 3 + dy, k, false); }
        p.c.icon('\u{ea0b}', (bw - 4 - k) / 2, y + 3, k, true);
    }
    let px = Canvas::fit("100%", w - bw - 8, h, 10.0, 48.0, Bold);
    p.c.text_in(&s, (bw + 6, 0, w - bw - 6, h), px, Bold, Right);
}
fn processes(p: &mut P) {
    if !p.sys_ready() { return; }
    let mem = p.get("by") == "memory";
    let mut v = p.cx.snap.sys.procs.clone();
    v.sort_by(|a, b| if mem { b.2.cmp(&a.2) } else { b.1.total_cmp(&a.1) });
    let r: Vec<_> = v.into_iter().take(12).map(|(n, c, m)| (n, if mem { bytes(m as f64) } else { format!("{c:.0}%") })).collect();
    p.rows(if mem { "Top memory" } else { "Top CPU" }, &r);
}
fn load(p: &mut P) {
    if !p.sys_ready() { return; }
    match p.cx.snap.sys.load { Some(l) => p.stat('\u{e8e5}', "Load", &format!("{:.1}  {:.1}  {:.1}", l[0], l[1], l[2]), ""), None => p.empty('\u{e8e5}', "Windows has no load average") }
}
fn system_info(p: &mut P) {
    if !p.sys_ready() { return; }
    let s = &p.cx.snap.sys;
    let r = [("Name", s.host.trim_end_matches(".local").to_string()), ("OS", s.os.clone()), ("CPU", s.cpu_name.clone()), ("RAM", bytes(s.mem_total as f64)), ("GPU", s.gpu_name.clone())];
    let r: Vec<_> = r.into_iter().filter(|r| !r.1.is_empty()).map(|(a, b)| (a.to_string(), b)).collect();
    p.rows("", &r);
}

// ---- music -----------------------------------------------------------------------------------------
fn mmss(s: f64) -> String { let s = s as u64; if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) } }
fn now_playing(p: &mut P) {
    let Some(m) = &p.cx.snap.media else { return p.empty('\u{e405}', "Nothing playing") };
    let (w, h) = (p.w, p.h);
    let mut x = 0;
    if p.get("art") != "off" && w >= h + 90 {
        match &m.art { Some(a) => p.c.picture(a, 0, 0, h, h, true), None => { p.c.stroke_round(0, 0, h, h, 6, 2); let i = h / 2; p.c.icon('\u{e405}', (h - i) / 2, (h - i) / 2, i, true); } }
        x = h + 12;
    }
    let tw = w - x;
    if h < 60 {
        let two = h >= 36 && !m.artist.is_empty();
        let a = if two { h * 55 / 100 } else { h };
        p.c.text_in(&m.title, (x, 0, tw, a), (a as f32 * 0.75).clamp(11.0, 22.0), Bold, Left);
        if two { p.c.text_in(&m.artist, (x, a, tw, h - a), ((h - a) as f32 * 0.75).clamp(10.0, 17.0), Medium, Left); }
        return;
    }
    let foot = if m.duration > 0.0 && h >= 84 { 24 } else { 0 };
    let sub = ((h - foot) / 4).clamp(18, 34);
    let album = h - foot >= 100 && !m.album.is_empty();
    let th = h - foot - sub - if album { sub } else { 0 };
    p.c.paragraph(&m.title, (x, 0, tw, th), 15.0, (th as f32 * 0.6).clamp(16.0, 44.0), Bold, Left);
    p.c.text_in(&m.artist, (x, th, tw, sub), sub as f32 * 0.7, Semi, Left);
    if album { p.c.text_in(&m.album, (x, th + sub, tw, sub), sub as f32 * 0.62, Medium, Left); }
    if foot > 0 {
        p.c.icon(if m.playing { '\u{e037}' } else { '\u{e034}' }, x - 3, h - 19, 20, true);
        p.c.bar(x + 20, h - 14, tw - 20, 10, (m.position() / m.duration) as f32);
    }
}
fn track_progress(p: &mut P) {
    let Some(m) = &p.cx.snap.media else { return p.empty('\u{e405}', "Nothing playing") };
    if m.duration <= 0.0 { return p.stat(if m.playing { '\u{e037}' } else { '\u{e034}' }, "Playing", &mmss(m.position()), ""); }
    p.meter(&mmss(m.position()), &mmss(m.duration), (m.position() / m.duration) as f32);
}
fn album_art(p: &mut P) {
    let (w, h) = (p.w, p.h);
    match p.cx.snap.media.as_ref().and_then(|m| m.art.clone()) {
        Some(a) => p.c.picture(&a, 0, 0, w, h, p.get("fit") == "cover"),
        None => { p.c.stroke_round(0, 0, w, h, 10, 2); let i = w.min(h) / 2; p.c.icon('\u{e019}', (w - i) / 2, (h - i) / 2, i, true); }
    }
}

// ---- home assistant --------------------------------------------------------------------------------
fn pretty(s: &str) -> String {
    if let Ok(v) = s.parse::<f64>() { return if v.fract() == 0.0 { format!("{v:.0}") } else if v.abs() >= 100.0 { format!("{v:.0}") } else { format!("{v:.1}") }; }
    let s = s.replace('_', " ");
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}
fn unit_sep(u: &str) -> &'static str { if u.starts_with(['°', '%']) || u.is_empty() { "" } else { " " } }
fn ha_label(p: &P, e: &HaState) -> String { let l = p.get("label"); if l.is_empty() { e.name.clone() } else { l.into() } }
fn ha_icon(id: &str, e: &HaState) -> char {
    let class = e.attrs["device_class"].as_str().unwrap_or("");
    match (id.split('.').next().unwrap_or(""), class) {
        (_, "temperature") => '\u{f076}', (_, "humidity" | "moisture") => '\u{e798}', (_, "power" | "energy") => '\u{ea0b}', (_, "battery") => '\u{e1a4}',
        (_, "door" | "garage_door" | "opening") => '\u{f011}', (_, "motion" | "occupancy") => '\u{e51e}',
        ("light", _) => '\u{e0f0}', ("switch" | "input_boolean", _) => '\u{e63c}', ("lock", _) => '\u{e897}', ("climate", _) => '\u{e1ff}', ("person" | "device_tracker", _) => '\u{e7fd}', _ => '\u{e88a}',
    }
}
/// Scenes and buttons have no state worth showing, only the time they last ran.
fn runs(id: &str) -> bool { matches!(id.split('.').next(), Some("scene" | "button" | "input_button")) }
fn ha_sensor(p: &mut P) {
    let id = p.get("entity"); let Some(e) = p.entity(id) else { return };
    let l = ha_label(p, e);
    p.stat(ha_icon(id, e), &l, &format!("{}{}{}", pretty(&e.state), unit_sep(&e.unit), e.unit), "");
}
fn ha_gauge(p: &mut P) {
    let id = p.get("entity"); let Some(e) = p.entity(id) else { return };
    let l = ha_label(p, e);
    let (a, b): (f32, f32) = (p.get("min").parse().unwrap_or(0.0), p.get("max").parse().unwrap_or(100.0));
    match e.state.parse::<f32>() {
        Ok(v) => p.gauge(ha_icon(id, e), &l, &format!("{}{}", pretty(&e.state), if e.unit.chars().count() <= 2 { &e.unit } else { "" }), (v - a) / if b == a { 1.0 } else { b - a }),
        Err(_) => p.stat(ha_icon(id, e), &l, &pretty(&e.state), ""),
    }
}
fn ha_graph(p: &mut P) {
    let id = p.get("entity"); let Some(e) = p.entity(id) else { return };
    let l = ha_label(p, e);
    let Some(Out::Series(s)) = p.job(Job::HaHistory(id.into())) else { return };
    p.graph(&l, &format!("{}{}{}", pretty(&e.state), unit_sep(&e.unit), e.unit), s, None);
}
fn ha_state(p: &mut P) {
    let id = p.get("entity"); let Some(e) = p.entity(id) else { return };
    let l = ha_label(p, e);
    let on = matches!(e.state.as_str(), "on" | "open" | "unlocked" | "home" | "playing" | "heat" | "cool");
    let word = if runs(id) { "Run".into() } else { match (e.attrs["device_class"].as_str().unwrap_or(""), e.state.as_str()) { ("door" | "window" | "garage_door" | "opening", "on") => "Open".into(), ("door" | "window" | "garage_door" | "opening", "off") => "Closed".into(), (_, s) => pretty(s) } };
    let (w, h) = (p.w, p.h);
    if h < 60 { return p.stat(ha_icon(id, e), &l, &word, ""); }
    let k = (h - 38).min(w).min(64);
    let (x, ic) = ((w - k) / 2, ha_icon(id, e));
    if on { p.c.disc(w as f32 / 2.0, k as f32 / 2.0, k as f32 / 2.0, true); } else { p.c.arc(w as f32 / 2.0, k as f32 / 2.0, k as f32 / 2.0, 2.0, 0.0, 1.0, 16); }
    let g = k * 6 / 10;
    p.c.icon(ic, x + (k - g) / 2, (k - g) / 2, g, !on);
    p.c.text_in(&l, (0, h - 36, w, 18), 13.0, Medium, Center);
    p.c.text_in(&word, (0, h - 18, w, 18), 15.0, Bold, Center);
}
fn ha_climate(p: &mut P) {
    let id = p.get("entity"); let Some(e) = p.entity(id) else { return };
    let l = ha_label(p, e);
    let n = |k: &str| e.attrs[k].as_f64().map(|v| pretty(&v.to_string()) + "°");
    let cur = n("current_temperature").unwrap_or_else(|| pretty(&e.state));
    let sub = match n("temperature") { Some(t) => format!("{} to {t}", pretty(&e.state)), None => pretty(&e.state) };
    p.stat('\u{e1ff}', &l, &cur, &sub);
}
fn ha_list(p: &mut P) {
    let ids = entities(p.get("entities"));
    if p.entity(ids.first().copied().unwrap_or("")).is_none() && (ids.is_empty() || !matches!(p.cx.snap.out.get(&Job::Ha), Some(Out::Ha(_)))) { return; }
    let Some(Out::Ha(m)) = p.cx.snap.out.get(&Job::Ha) else { return };
    p.c = Canvas::new(p.w, p.h);
    let r: Vec<_> = ids.iter().map(|id| match m.get(*id) { Some(e) => (e.name.clone(), if runs(id) { "Run".into() } else { format!("{}{}{}", pretty(&e.state), unit_sep(&e.unit), e.unit) }), None => (id.to_string(), "?".into()) }).collect();
    let t = p.get("title");
    p.rows(t, &r);
}

// ---- web -------------------------------------------------------------------------------------------
fn rss(p: &mut P) {
    let u = p.get("url");
    if u.is_empty() { return p.empty('\u{e0e5}', "Add a feed address"); }
    let Some(Out::Lines(l)) = p.job(Job::Feed(u.into())) else { return };
    let (w, h) = (p.w, p.h);
    let t = p.get("title");
    let mut y = 0;
    if !t.is_empty() && h >= 60 { p.c.text_in(t, (0, 0, w, 18), 14.0, Bold, Left); p.c.rect(0, 20, w, 2, true); y = 25; }
    for s in l {
        let lines = Canvas::wrap(s, w - 12, 14.0, Medium);
        let n = lines.len().min(2);
        if y + n as i32 * 17 > h { break; }
        p.c.disc(3.5, y as f32 + 8.0, 2.6, true);
        for (i, s) in lines.iter().take(n).enumerate() {
            let s = if i == 1 && lines.len() > 2 { Canvas::ellipsize(&format!("{s} {}", lines[2]), (w - 12) as f32, 14.0, Medium) } else { s.clone() };
            p.c.text_in(&s, (12, y, w - 12, 17), 14.0, Medium, Left);
            y += 17;
        }
        y += 4;
    }
}
fn crypto(p: &mut P) {
    let c = p.get("coin").to_lowercase();
    if c.is_empty() { return p.empty('\u{ebc5}', "Add a coin"); }
    let Some(Out::Coin(v, d)) = p.job(Job::Coin(c.clone())) else { return };
    let s = if *v >= 1000.0 { let n = v.round() as u64; if n >= 1_000_000 { format!("${},{:03},{:03}", n / 1_000_000, n / 1000 % 1000, n % 1000) } else { format!("${},{:03}", n / 1000, n % 1000) } } else if *v >= 1.0 { format!("${v:.2}") } else { format!("${v:.5}") };
    p.stat('\u{ebc5}', &pretty(&c.replace('-', " ")), &s, &format!("{} {:.1}% today", if *d >= 0.0 { "Up" } else { "Down" }, d.abs()));
}
fn kilo(n: u64) -> String { if n >= 1000 { format!("{:.1}k", n as f64 / 1000.0) } else { n.to_string() } }
fn github(p: &mut P) {
    let r = p.get("repo");
    if r.is_empty() { return p.empty('\u{e86f}', "Add owner/name"); }
    let Some(Out::Repo(s, f, i)) = p.job(Job::Repo(r.into())) else { return };
    p.stat('\u{e838}', r.rsplit('/').next().unwrap_or(r), &kilo(*s), &format!("{} forks · {} open", kilo(*f), kilo(*i)));
}
fn ping(p: &mut P) {
    let h = p.get("host");
    if h.is_empty() { return p.empty('\u{ebca}', "Add a host"); }
    let j = Job::Ping(h.into());
    if let Some(e) = p.cx.snap.err.get(&j) { return p.stat('\u{e000}', h, "Down", e); }
    let Some(Out::Ping(ms)) = p.job(j) else { return };
    p.stat('\u{ebca}', h, &format!("{ms:.0} ms"), "");
}
fn json(p: &mut P) {
    let u = p.get("url");
    if u.is_empty() { return p.empty('\u{ead3}', "Add an address"); }
    let Some(Out::Json(v)) = p.job(Job::Json(u.into())) else { return };
    let mut cur = v;
    for k in p.get("path").split('.').filter(|k| !k.is_empty()) { cur = match k.parse::<usize>() { Ok(i) if cur.is_array() => &cur[i], _ => &cur[k] }; }
    if cur.is_null() { return p.empty('\u{ead3}', "Nothing at that path"); }
    let s = match cur { serde_json::Value::String(s) => s.clone(), v => v.to_string() };
    let unit = p.get("unit");
    p.stat('\u{ead3}', p.get("label"), &format!("{}{}{unit}", if s.len() > 8 && s.parse::<f64>().is_ok() { s.parse::<f64>().map(|v| format!("{v:.3}").trim_end_matches('0').trim_end_matches('.').to_string()).unwrap_or(s) } else { s }, unit_sep(unit)), "");
}

// ---- custom ----------------------------------------------------------------------------------------
fn command(p: &mut P) {
    let c = p.get("command");
    if c.is_empty() { return p.empty('\u{eb8e}', "Add a command"); }
    let Some(Out::Text(s)) = p.job(Job::Cmd(c.into())) else { return };
    let l = p.get("label");
    if !s.contains('\n') && s.len() < 24 { return p.stat('\u{eb8e}', l, s, ""); }
    let top = if l.is_empty() || p.h < 60 { 0 } else { p.head('\u{eb8e}', l) };
    let b = (0, top, p.w, p.h - top);
    p.c.paragraph(s, b, 11.0, 18.0, Medium, Left);
}
fn align(s: &str) -> crate::canvas::Align { match s { "center" => Center, "right" => Right, _ => Left } }
fn note(p: &mut P) {
    let (lo, hi) = match p.get("size") { "small" => (13.0, 13.0), "medium" => (18.0, 18.0), "large" => (28.0, 28.0), _ => (11.0, 60.0) };
    let b = (0, 0, p.w, p.h);
    p.c.paragraph(&p.get("text").replace("\\n", "\n"), b, lo, hi, Semi, align(p.get("align")));
}
fn todo(p: &mut P) {
    let (w, h) = (p.w, p.h);
    let t = p.get("title");
    let mut y = 0;
    if !t.is_empty() && h >= 60 { p.c.text_in(t, (0, 0, w, 18), 15.0, Bold, Left); p.c.rect(0, 20, w, 2, true); y = 25; }
    for it in p.get("items").split(';').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if y + 19 > h { break; }
        let (done, s) = match it.strip_prefix("x ") { Some(s) => (true, s), None => (false, it) };
        p.c.icon(if done { '\u{e834}' } else { '\u{e835}' }, 0, y, 19, true);
        p.c.text_in(s, (24, y, w - 24, 19), 15.0, Medium, Left);
        if done { let l = (Canvas::text_width(s, 15.0, Medium) as i32).min(w - 24); p.c.rect(24, y + 10, l, 1, true); }
        y += 22;
    }
}
const PROVERBS: &[&str] = &["Well begun is half done.", "Many hands make light work.", "Fortune favours the bold.", "A stitch in time saves nine.", "Actions speak louder than words.",
    "Slow and steady wins the race.", "Practice makes perfect.", "Look before you leap.", "Every cloud has a silver lining.", "Little strokes fell great oaks.", "Where there's a will, there's a way.",
    "Better late than never.", "Still waters run deep.", "The early bird catches the worm.", "Rome wasn't built in a day.", "Measure twice, cut once.", "Fall seven times, stand up eight.",
    "A journey of a thousand miles begins with a single step.", "Constant dripping wears away the stone.", "No rain, no flowers.", "Make hay while the sun shines.", "Two heads are better than one.",
    "When in doubt, leave it out.", "What's done is done.", "All good things take time.", "Least said, soonest mended.", "Strike while the iron is hot.", "You reap what you sow."];
fn quote(p: &mut P) {
    let q = PROVERBS[p.cx.now.date_naive().num_days_from_ce() as usize % PROVERBS.len()];
    let i = (p.h / 2).min(32);
    p.c.icon('\u{e244}', -4, 0, i, true);
    let b = (i + 4, 0, p.w - i - 4, p.h);
    p.c.paragraph(q, b, 12.0, 30.0, Semi, Left);
}
type Pics = std::sync::Mutex<std::collections::HashMap<String, (Option<std::time::SystemTime>, Option<std::sync::Arc<image::GrayImage>>)>>;
static PICS: std::sync::LazyLock<Pics> = std::sync::LazyLock::new(Default::default);
fn picture(p: &mut P) {
    let f = p.get("path");
    let (w, h) = (p.w, p.h);
    let mut box_ = |m: &str| { p.c.stroke_round(0, 0, w, h, 8, 2); p.c.paragraph(m, (6, 4, w - 12, h - 8), 10.0, 14.0, Medium, Center); };
    if f.is_empty() { return box_("Choose a picture"); }
    let stamp = std::fs::metadata(f).and_then(|m| m.modified()).ok();
    let img = {
        let mut c = PICS.lock().unwrap();
        if c.get(f).is_none_or(|e| e.0 != stamp) {
            if c.len() > 32 { c.clear(); }
            let i = image::ImageReader::open(f).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.decode().ok()).map(|i| {
                // Flatten transparency onto white.
                let i = i.thumbnail(1584, 1584).to_rgba8();
                std::sync::Arc::new(image::GrayImage::from_fn(i.width(), i.height(), |x, y| { let q = i.get_pixel(x, y); let l = 0.299 * q[0] as f32 + 0.587 * q[1] as f32 + 0.114 * q[2] as f32; let a = q[3] as f32 / 255.0; image::Luma([(l * a + 255.0 * (1.0 - a)) as u8]) }))
            });
            c.insert(f.into(), (stamp, i));
        }
        c[f].1.clone()
    };
    match img { Some(i) => p.c.picture(&i, 0, 0, w, h, p.get("fit") == "cover"), None => box_("Cannot open this picture") }
}
fn qr(p: &mut P) {
    let Ok(q) = qrcode::QrCode::with_error_correction_level(p.get("text"), qrcode::EcLevel::L) else { return p.empty('\u{ef6b}', "Too much text for a QR code") };
    let n = q.width() as i32;
    let k = p.w.min(p.h) / (n + 4);       // two modules of quiet zone on each side
    if k < 1 { return p.empty('\u{ef6b}', "Make this bigger"); }
    let (ox, oy) = ((p.w - n * k) / 2, (p.h - n * k) / 2);
    for (i, c) in q.to_colors().iter().enumerate() { if *c == qrcode::Color::Dark { p.c.rect(ox + i as i32 % n * k, oy + i as i32 / n * k, k, k, true); } }
}
fn label(p: &mut P) {
    let s = p.get("text");
    let (w, h) = (p.w, p.h);
    // Tails (g, p, y) hang about a fifth of the text size below the baseline; keep them inside the box.
    let px = Canvas::fit(s, w - 2, h * 3 / 4, 9.0, 220.0, Bold);
    let tail = if s.contains(['g', 'j', 'p', 'q', 'y', ',', 'Q']) { (px * 0.13) as i32 } else { 0 };
    p.c.text_in(s, (0, 0, w, h - tail), px, Bold, align(p.get("align")));
}
fn divider(p: &mut P) {
    let (w, h) = (p.w, p.h);
    let horiz = w >= h;
    let t = (if horiz { h } else { w }).min(if p.get("style") == "dotted" { 4 } else { 3 }).max(1);
    let (len, o) = if horiz { (w, (h - t) / 2) } else { (h, (w - t) / 2) };
    if p.get("style") == "dotted" { for i in (0..len).step_by(t as usize * 2) { if horiz { p.c.rect(i, o, t, t, true) } else { p.c.rect(o, i, t, t, true) } } }
    else if horiz { p.c.rect(0, o, w, t, true) } else { p.c.rect(o, 0, t, h, true) }
}
fn shape(p: &mut P) {
    let (w, h) = (p.w, p.h);
    match p.get("style") {
        "black" => p.c.round_rect(0, 0, w, h, 10, true),
        s => { if s == "shaded" { p.c.shade(3, 3, w - 6, h - 6, 2); } p.c.stroke_round(0, 0, w, h, 10, 2); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Project;

    #[test] fn catalogue_is_consistent() {
        assert!(DEFS.len() >= 40, "{} widgets", DEFS.len());
        let mut k: Vec<_> = DEFS.iter().map(|d| d.kind).collect();
        k.sort(); k.dedup();
        assert_eq!(k.len(), DEFS.len());
        for d in DEFS {
            assert!(CATEGORIES.contains(&d.category), "{}", d.kind);
            assert!(d.min.0 <= d.size.0 && d.min.1 <= d.size.1 && d.size.0 <= crate::W && d.size.1 <= crate::H, "{}", d.kind);
        }
    }
    /// Every widget at many sizes, with no data, full data and failing data: nothing may panic.
    #[test] fn every_widget_survives_every_size() {
        let demo = crate::data::demo();
        let mut broken = Snapshot::default();
        broken.sys.ready = true;
        let mut p = Project::default();
        let now = Local.with_ymd_and_hms(2026, 12, 31, 23, 59, 0).unwrap();
        for (snap, set) in [(&Snapshot::default(), Settings::default()), (&broken, demo.1.clone()), (&demo.0, demo.1.clone())] {
            let cx = Cx { snap, set: &set, now };
            for d in DEFS { for size in [d.min, d.size, (d.min.0, 272), (792, d.min.1), (792, 272)] {
                let mut w = p.make(d.kind, 0, 0);
                (w.w, w.h) = size;
                crate::data::demo_props(&mut w);
                for f in ["outline", "none", "filled"] { w.props.insert("frame".into(), f.into()); let c = render(&w, &cx); assert_eq!((c.w, c.h), size); }
                // Junk in every field must be harmless too.
                for f in d.fields { w.props.insert(f.key.into(), "é💥 ;;,, 99".into()); }
                render(&w, &cx);
            } }
        }
    }
    #[test] fn controls_are_found_in_reading_order() {
        let (snap, set) = crate::data::demo();
        let cx = Cx { snap: &snap, set: &set, now: Local::now() };
        let mut p = Project::default();
        let mut add = |k: &str, x, y, key: &str, v: &str| { let mut w = p.make(k, x, y); w.props.insert(key.into(), v.into()); w };
        let widgets = vec![
            add("ha_state", 300, 140, "entity", "climate.hall"), add("ha_list", 8, 8, "entities", "sensor.living, light.desk, lock.front, light.gone"),
            add("ha_state", 300, 8, "entity", "light.desk"), add("ha_sensor", 500, 8, "entity", "light.desk"), add("ha_state", 500, 140, "entity", "sensor.living"),
        ];
        let mut scenes = vec![Scene { name: String::new(), widgets: vec![] }, Scene { name: String::new(), widgets }];
        let c = controls(&scenes, &cx);
        assert_eq!(c.iter().map(|c| (c.entity.as_str(), c.spot.scene, c.spot.invert)).collect::<Vec<_>>(), [("light.desk", 1, true), ("lock.front", 1, true), ("light.desk", 1, false), ("climate.hall", 1, false)]);
        assert_eq!(c[2].spot.rect, (300, 8, 128, 96));
        // List rows sit exactly under each other, inside the widget.
        assert_eq!(c[0].spot.rect.1 + c[0].spot.rect.3, c[1].spot.rect.1);
        assert!(c[1].spot.rect.1 + c[1].spot.rect.3 <= 8 + 128);
        let mut ids: Vec<_> = c.iter().map(|c| c.spot.id).collect(); ids.sort(); ids.dedup();
        assert_eq!(ids.len(), 4);
        // Moving keeps the id; opting out removes it.
        scenes[1].widgets[2].x = 400;
        assert_eq!(controls(&scenes, &cx)[2].spot.id, c[2].spot.id);
        scenes[1].widgets[2].props.insert("dial".into(), "off".into());
        assert_eq!(controls(&scenes, &cx).len(), 3);
    }
    #[test] fn moon_matches_known_full_moon() {
        let a = moon_age(chrono::Utc.with_ymd_and_hms(2024, 1, 25, 17, 54, 0).unwrap().with_timezone(&Local));
        assert!((a - 0.5).abs() < 0.025, "{a}");
    }
}
