use crate::{H, W, canvas::Canvas, widgets};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

pub type Props = BTreeMap<String, String>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Widget {
    pub id: u64,
    pub kind: String,
    pub x: i32, pub y: i32, pub w: i32, pub h: i32,
    #[serde(default)] pub locked: bool,
    #[serde(default)] pub props: Props,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene { pub name: String, #[serde(default)] pub widgets: Vec<Widget> }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub city: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// Weather units.
    pub imperial: bool,
    /// This computer's own temperatures, separately from the weather.
    pub pc_fahrenheit: bool,
    pub clock24: bool,
    pub ha_url: String,
    pub ha_token: String,
    /// Seconds between routine panel updates. Track changes and edits go out immediately.
    pub interval: u64,
    /// Partial refreshes before an automatic full refresh.
    pub full_every: u32,
    pub flip: bool,
    /// Pairing secret shared with the display over USB.
    pub token: String,
    pub device_id: String,
    pub device_addr: String,
    /// Only this serial port is ever opened automatically.
    pub usb_port: String,
    pub setup_done: bool,
}
impl Settings {
    /// A computer sensor reading, in the unit chosen for those.
    pub fn pc_temp(&self, c: f32) -> String { if self.pc_fahrenheit { format!("{:.0}°F", c * 1.8 + 32.0) } else { format!("{c:.0}°C") } }
}
impl Default for Settings {
    fn default() -> Self {
        Self { city: String::new(), lat: None, lon: None, imperial: false, pc_fahrenheit: false, clock24: true, ha_url: String::new(), ha_token: String::new(),
            interval: 60, full_every: 40, flip: false, token: String::new(), device_id: String::new(), device_addr: String::new(), usb_port: String::new(), setup_done: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    #[serde(default)] pub settings: Settings,
    #[serde(default = "starter_scenes")] pub scenes: Vec<Scene>,
    #[serde(default)] pub next_id: u64,
}

fn starter_scenes() -> Vec<Scene> { Project::default().scenes }

impl Default for Project {
    fn default() -> Self {
        let mut p = Project { settings: Settings::default(), scenes: vec![], next_id: 1 };
        let mut scene = |name: &str, items: &[(&str, i32, i32, i32, i32)]| {
            let mut s = Scene { name: name.into(), widgets: vec![] };
            for &(k, x, y, w, h) in items {
                let mut wd = p.make(k, x, y);
                (wd.w, wd.h) = (w, h);
                s.widgets.push(wd);
            }
            p.scenes.push(s);
        };
        scene("Home", &[("clock", 8, 8, 304, 128), ("date", 8, 144, 144, 120), ("month", 160, 144, 152, 120),
            ("weather", 320, 8, 224, 128), ("forecast", 320, 144, 224, 120), ("now_playing", 552, 8, 232, 128),
            ("cpu", 552, 144, 112, 120), ("memory", 672, 144, 112, 120)]);
        scene("Computer", &[("cpu_graph", 8, 8, 280, 128), ("net_graph", 8, 144, 280, 120), ("cpu", 296, 8, 120, 128),
            ("memory", 424, 8, 120, 128), ("disk", 296, 144, 248, 56), ("uptime", 296, 208, 248, 56),
            ("processes", 552, 8, 232, 128), ("temps", 552, 144, 232, 120)]);
        scene("Music", &[("album_art", 8, 8, 256, 256), ("now_playing", 272, 8, 512, 184), ("track_progress", 272, 200, 512, 64)]);
        for w in p.scenes.iter_mut().flat_map(|s| &mut s.widgets) {
            if w.kind == "now_playing" && w.w > 400 { w.props.insert("art".into(), "off".into()); }
        }
        p
    }
}

impl Project {
    pub fn make(&mut self, kind: &str, x: i32, y: i32) -> Widget {
        let d = widgets::def(kind);
        let (w, h) = d.map(|d| d.size).unwrap_or((120, 80));
        let id = self.next_id;
        self.next_id += 1;
        Widget { id, kind: kind.into(), x, y, w, h, locked: false, props: Props::new() }
    }

    /// Repair anything a hand-edited or damaged file could contain that the UI relies on.
    pub fn sanitize(&mut self) {
        self.scenes.truncate(crate::MAX_SCENES);
        if self.scenes.is_empty() { self.scenes.push(Scene { name: "Scene 1".into(), widgets: vec![] }); }
        self.settings.interval = self.settings.interval.clamp(5, 3600);
        self.settings.full_every = self.settings.full_every.clamp(1, 500);
        let mut seen = std::collections::HashSet::new();
        let mut next = self.scenes.iter().flat_map(|s| &s.widgets).map(|w| w.id).max().unwrap_or(0).saturating_add(1).max(self.next_id);
        for w in self.scenes.iter_mut().flat_map(|s| &mut s.widgets) {
            if !seen.insert(w.id) { w.id = next; next += 1; seen.insert(w.id); }
            w.w = w.w.clamp(8, W); w.h = w.h.clamp(2, H);
            w.x = w.x.clamp(0, W - w.w); w.y = w.y.clamp(0, H - w.h);
        }
        self.next_id = next;
        if self.settings.token.is_empty() {
            let mut b = [0u8; 24];
            getrandom::fill(&mut b).expect("system random source");
            self.settings.token = b.iter().map(|b| format!("{b:02x}")).collect();
        }
    }

    pub fn path() -> PathBuf {
        if let Ok(p) = std::env::var("INKDECK_CONFIG") { return p.into(); }
        dirs::config_dir().unwrap_or_else(|| ".".into()).join("inkdeck").join("project.json")
    }
    /// Loads the saved project. An unreadable file is set aside, never overwritten.
    pub fn load() -> (Self, Option<String>) {
        let path = Self::path();
        let (mut p, warn) = match std::fs::read(&path) {
            Ok(b) => match serde_json::from_slice::<Project>(&b) {
                Ok(p) => (p, None),
                Err(e) => {
                    let bad = path.with_extension(format!("broken-{}.json", chrono::Local::now().format("%Y%m%d-%H%M%S")));
                    let _ = std::fs::rename(&path, &bad);
                    (Project::default(), Some(format!("Your saved layout could not be read ({e}). It was kept as {}.", bad.display())))
                }
            },
            Err(_) => (Project::default(), None),
        };
        p.sanitize();
        (p, warn)
    }
    pub fn save(&self) -> anyhow::Result<()> {
        let path = Self::path();
        if let Some(d) = path.parent() { std::fs::create_dir_all(d)?; }
        let tmp = path.with_extension("tmp");
        {
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(true);
            // Holds the Home Assistant token, so keep other accounts out.
            #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); }
            use std::io::Write;
            let mut f = o.open(&tmp)?;
            f.write_all(&serde_json::to_vec_pretty(self)?)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }
}

pub fn render_scene(scene: &Scene, cx: &widgets::Cx) -> Canvas {
    let mut c = Canvas::new(W, H);
    for w in &scene.widgets { c.blit(&widgets::render(w, cx), w.x, w.y); }
    c
}
