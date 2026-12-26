//! Everything widgets can show. Local readings are sampled by one thread; network lookups run as
//! independent jobs, and only the ones some widget on some scene actually needs.
use crate::{media::Media, model::Project};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::Read,
    process::{Command, Stdio},
    sync::{Arc, Mutex, RwLock, atomic::{AtomicBool, Ordering}, mpsc::{Receiver, Sender, channel}},
    time::{Duration, Instant},
};

pub const HISTORY: usize = 180;

#[derive(Clone, Default)]
pub struct Disk { pub mount: String, pub total: u64, pub free: u64 }

#[derive(Clone, Default)]
pub struct Sys {
    pub ready: bool,
    pub cpu: f32, pub cores: Vec<f32>, pub cpu_name: String,
    pub mem_used: u64, pub mem_total: u64, pub swap_used: u64, pub swap_total: u64,
    pub disks: Vec<Disk>,
    pub down: f64, pub up: f64,
    pub temps: Vec<(String, f32)>,
    pub gpu: Option<f32>, pub gpu_name: String,
    pub battery: Option<(f32, bool)>,
    pub uptime: u64, pub load: Option<[f64; 3]>,
    pub procs: Vec<(String, f32, u64)>,
    pub os: String, pub host: String, pub ip: String,
    pub h_cpu: VecDeque<f32>, pub h_mem: VecDeque<f32>, pub h_down: VecDeque<f32>, pub h_up: VecDeque<f32>, pub h_gpu: VecDeque<f32>,
}

#[derive(Clone, Default, Debug)]
pub struct Hour { pub time: String, pub temp: f32, pub code: u32, pub rain: f32, pub day: bool }
#[derive(Clone, Default, Debug)]
pub struct Day { pub date: String, pub code: u32, pub hi: f32, pub lo: f32, pub rain: f32, pub sunrise: String, pub sunset: String, pub uv: f32 }
#[derive(Clone, Default, Debug)]
pub struct Weather {
    pub temp: f32, pub feels: f32, pub humidity: f32, pub code: u32, pub day: bool, pub wind: f32, pub wind_dir: f32, pub pressure: f32, pub uv: f32,
    pub hours: Vec<Hour>, pub days: Vec<Day>,
}
#[derive(Clone, Default, Debug)]
pub struct HaState { pub state: String, pub name: String, pub unit: String, pub attrs: Value }

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Job { Weather(String), Air(String), Ha, HaHistory(String), Feed(String), Coin(String), Repo(String), Ping(String), Json(String), Cmd(String) }

#[derive(Clone, Debug)]
pub enum Out { Weather(Weather), Air(f32, f32, f32), Ha(HashMap<String, HaState>), Series(Vec<f32>), Lines(Vec<String>), Coin(f64, f64), Repo(u64, u64, u64), Ping(f32), Json(Value), Text(String) }

#[derive(Clone, Default)]
pub struct Snapshot { pub sys: Sys, pub media: Option<Media>, pub out: HashMap<Job, Out>, pub err: HashMap<Job, String>,
    /// A control pressed on this scene did not work, and why.
    pub note: Option<(usize, String, Instant)> }

pub fn weather_query(s: &crate::model::Settings) -> Option<String> {
    let (lat, lon) = (s.lat?, s.lon?);
    let u = if s.imperial { "&temperature_unit=fahrenheit&wind_speed_unit=mph" } else { "" };
    Some(format!("latitude={lat:.4}&longitude={lon:.4}{u}"))
}
pub fn air_query(s: &crate::model::Settings) -> Option<String> { Some(format!("latitude={:.4}&longitude={:.4}", s.lat?, s.lon?)) }

impl Job {
    fn every(&self) -> u64 {
        match self { Job::Weather(_) => 600, Job::Air(_) => 1800, Job::Ha => 10, Job::HaHistory(_) => 300, Job::Feed(_) => 900,
            Job::Coin(_) => 300, Job::Repo(_) => 1800, Job::Ping(_) => 20, Job::Json(_) => 60, Job::Cmd(_) => 30 }
    }
    fn run(&self, ha: &(String, String)) -> Result<Out> {
        Ok(match self {
            Job::Weather(q) => Out::Weather(parse_weather(&get_json(&format!("https://api.open-meteo.com/v1/forecast?{q}&current=temperature_2m,relative_humidity_2m,apparent_temperature,is_day,weather_code,wind_speed_10m,wind_direction_10m,surface_pressure&hourly=temperature_2m,precipitation_probability,weather_code,is_day,uv_index&daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,uv_index_max,precipitation_probability_max&timezone=auto&forecast_days=7"), None)?)?),
            Job::Air(q) => {
                let v = get_json(&format!("https://air-quality-api.open-meteo.com/v1/air-quality?{q}&current=us_aqi,pm2_5,pm10"), None)?;
                let f = |k: &str| v["current"][k].as_f64().map(|x| x as f32).context("no air quality data here");
                Out::Air(f("us_aqi")?, f("pm2_5")?, f("pm10")?)
            }
            Job::Ha => Out::Ha(ha_states(&ha.0, &ha.1)?),
            Job::HaHistory(id) => {
                let from = (chrono::Utc::now() - chrono::Duration::hours(24)).format("%Y-%m-%dT%H:%M:%SZ");
                let v = get_json(&format!("{}/api/history/period/{from}?filter_entity_id={}&minimal_response&no_attributes", ha_base(&ha.0)?, enc(id)), Some(&ha.1))?;
                let pts: Vec<(f64, f32)> = v[0].as_array().into_iter().flatten().filter_map(|p| {
                    let t = chrono::DateTime::parse_from_rfc3339(p["last_changed"].as_str()?).ok()?.timestamp() as f64;
                    Some((t, p["state"].as_str()?.parse().ok()?))
                }).collect();
                if pts.is_empty() { bail!("no numeric history for {id}"); }
                // Resample to an even grid so time, not update frequency, is the x axis.
                let end = chrono::Utc::now().timestamp() as f64;
                let t0 = pts[0].0.min(end - 1.0);
                let mut i = 0;
                Out::Series((0..120).map(|k| { let t = t0 + (end - t0) * k as f64 / 119.0; while i + 1 < pts.len() && pts[i + 1].0 <= t { i += 1; } pts[i].1 }).collect())
            }
            Job::Feed(u) => { let l = feed_titles(&String::from_utf8_lossy(&get_bytes(&with_scheme(u))?)); if l.is_empty() { bail!("no headlines in this feed"); } Out::Lines(l) }
            Job::Coin(id) => {
                let v = get_json(&format!("https://api.coingecko.com/api/v3/simple/price?ids={}&vs_currencies=usd&include_24hr_change=true", enc(id)), None)?;
                Out::Coin(v[id]["usd"].as_f64().with_context(|| format!("unknown coin “{id}”"))?, v[id]["usd_24h_change"].as_f64().unwrap_or(0.0))
            }
            Job::Repo(r) => {
                if r.split('/').count() != 2 { bail!("use owner/name"); }
                let v = get_json(&format!("https://api.github.com/repos/{r}"), None)?;
                let f = |k: &str| v[k].as_u64().unwrap_or(0);
                Out::Repo(f("stargazers_count"), f("forks_count"), f("open_issues_count"))
            }
            Job::Ping(h) => {
                use std::net::{TcpStream, ToSocketAddrs};
                let h = h.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/');
                let target = if h.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) { h.to_string() } else { format!("{h}:443") };
                let addr = target.to_socket_addrs().ok().and_then(|mut a| a.next()).context("host not found")?;
                let t = Instant::now();
                TcpStream::connect_timeout(&addr, Duration::from_secs(4)).map_err(|_| anyhow!("no answer"))?;
                Out::Ping(t.elapsed().as_secs_f32() * 1000.0)
            }
            Job::Json(u) => Out::Json(get_json(&with_scheme(u), None)?),
            Job::Cmd(c) => Out::Text(run_command(c)?),
        })
    }
}

fn with_scheme(u: &str) -> String { let u = u.trim(); if u.contains("://") { u.into() } else { format!("https://{u}") } }
pub fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut o, mut i) = (vec![], 0);
    while i < b.len() {
        if b[i] == b'%' && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) { o.push(v); i += 3; } else { o.push(b[i]); i += 1; }
    }
    String::from_utf8_lossy(&o).into_owned()
}
fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    // The operating system's TLS, so certificates it already trusts (a home server's, say) work here.
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
    ureq::Agent::config_builder().tls_config(tls).timeout_global(Some(Duration::from_secs(15))).user_agent("inkdeck").build().into()
}
pub fn get_bytes(url: &str) -> Result<Vec<u8>> {
    Ok(agent().get(url).call().map_err(nice)?.body_mut().with_config().limit(8 << 20).read_to_vec()?)
}
fn nice(e: ureq::Error) -> anyhow::Error {
    match e {
        ureq::Error::StatusCode(401) => anyhow!("not authorised – check the token"),
        ureq::Error::StatusCode(404) => anyhow!("not found (404)"),
        ureq::Error::StatusCode(429) => anyhow!("rate limited, will retry"),
        ureq::Error::StatusCode(c) => anyhow!("server said {c}"),
        ureq::Error::HostNotFound => anyhow!("host not found"),
        ureq::Error::Timeout(_) => anyhow!("timed out"),
        e => anyhow!("{e}"),
    }
}
fn get_json(url: &str, bearer: Option<&str>) -> Result<Value> {
    let mut r = agent().get(url).header("Accept", "application/json");
    if let Some(t) = bearer { r = r.header("Authorization", format!("Bearer {}", t.trim())); }
    r.call().map_err(nice)?.body_mut().with_config().limit(16 << 20).read_json().map_err(|_| anyhow!("reply was not JSON"))
}

pub struct Place { pub label: String, pub lat: f64, pub lon: f64 }
pub fn find_places(q: &str) -> Result<Vec<Place>> {
    let v = get_json(&format!("https://geocoding-api.open-meteo.com/v1/search?name={}&count=6", enc(q.trim())), None)?;
    Ok(v["results"].as_array().into_iter().flatten().filter_map(|r| {
        let parts: Vec<&str> = [&r["name"], &r["admin1"], &r["country"]].iter().filter_map(|v| v.as_str()).collect();
        Some(Place { label: parts.join(", "), lat: r["latitude"].as_f64()?, lon: r["longitude"].as_f64()? })
    }).collect())
}

fn ha_base(url: &str) -> Result<String> {
    let u = url.trim().trim_end_matches('/');
    if u.is_empty() { bail!("add your Home Assistant address in Settings"); }
    Ok(if u.contains("://") { u.into() } else { format!("http://{u}") })
}
pub fn ha_states(url: &str, token: &str) -> Result<HashMap<String, HaState>> {
    let base = ha_base(url)?;
    if token.trim().is_empty() { bail!("add a Home Assistant token in Settings"); }
    let v = get_json(&format!("{base}/api/states"), Some(token))?;
    Ok(v.as_array().context("unexpected reply")?.iter().filter_map(|e| {
        let a = &e["attributes"];
        let id = e["entity_id"].as_str()?.to_string();
        Some((id.clone(), HaState { state: e["state"].as_str()?.into(), name: a["friendly_name"].as_str().unwrap_or(&id).into(),
            unit: a["unit_of_measurement"].as_str().unwrap_or("").into(), attrs: a.clone() }))
    }).collect())
}

pub fn controllable(id: &str) -> bool {
    matches!(id.split('.').next().unwrap_or(""), "light" | "switch" | "input_boolean" | "fan" | "automation" | "siren" | "humidifier" | "group" | "remote" | "script" | "scene" | "button" | "input_button"
        | "lock" | "cover" | "valve" | "media_player" | "vacuum" | "climate" | "number" | "input_number")
}
#[derive(Debug, PartialEq)]
struct Call { domain: String, service: &'static str, value: Option<(&'static str, f64)> }
/// What the display's two buttons mean for an entity: `on` is the upper one. None when it does nothing.
fn ha_call(id: &str, e: &HaState, on: bool, recent: Option<f64>) -> Result<Option<Call>> {
    let domain = id.split('.').next().unwrap_or("");
    if e.state == "unavailable" { bail!("not available right now"); }
    let pick = |a, b| if on { a } else { b };
    let plain = |d: &str, service| Ok(Some(Call { domain: d.into(), service, value: None }));
    match domain {
        "scene" => if on { plain(domain, "turn_on") } else { Ok(None) },
        "button" | "input_button" => if on { plain(domain, "press") } else { Ok(None) },
        "lock" => plain(domain, pick("unlock", "lock")),
        "cover" => plain(domain, pick("open_cover", "close_cover")),
        "valve" => plain(domain, pick("open_valve", "close_valve")),
        "media_player" => plain(domain, pick("media_play", "media_pause")),
        "vacuum" => plain(domain, pick("start", "return_to_base")),
        "climate" | "number" | "input_number" => {
            let n = |k: &str| e.attrs[k].as_f64();
            let heat = domain == "climate";
            let now = recent.or(if heat { n("temperature") } else { e.state.parse().ok() }).with_context(|| if heat && e.state == "off" { "is off" } else { "has no single value to change" })?;
            let step = n(if heat { "target_temp_step" } else { "step" }).filter(|s| *s > 0.0).unwrap_or(if heat { 0.5 } else { 1.0 });
            let mut v = now + if on { step } else { -step };
            if let Some(lo) = n(if heat { "min_temp" } else { "min" }) { v = v.max(lo); }
            if let Some(hi) = n(if heat { "max_temp" } else { "max" }) { v = v.min(hi); }
            let v = (v * 1000.0).round() / 1000.0;
            Ok(Some(if heat { Call { domain: domain.into(), service: "set_temperature", value: Some(("temperature", v)) } } else { Call { domain: domain.into(), service: "set_value", value: Some(("value", v)) } }))
        }
        _ => plain("homeassistant", pick("turn_on", "turn_off")),
    }
}
fn ha_service(url: &str, token: &str, id: &str, c: &Call) -> Result<()> {
    let mut body = serde_json::json!({ "entity_id": id });
    if let Some((k, v)) = c.value { body[k] = v.into(); }
    agent().post(&format!("{}/api/services/{}/{}", ha_base(url)?, c.domain, c.service)).header("Authorization", format!("Bearer {}", token.trim())).send_json(body).map_err(nice)?;
    Ok(())
}

fn parse_weather(v: &Value) -> Result<Weather> {
    let n = |x: &Value| x.as_f64().unwrap_or(0.0) as f32;
    let s = |x: &Value| x.as_str().unwrap_or("").to_string();
    let c = &v["current"];
    c["temperature_2m"].as_f64().context("no weather for this place")?;
    let now = s(&c["time"]);
    let (h, d) = (&v["hourly"], &v["daily"]);
    // ISO strings in one time zone compare correctly as text; keep the hour we are in onwards.
    let start = h["time"].as_array().map_or(0, |t| t.iter().take_while(|t| t.as_str().unwrap_or("").get(..13) < now.get(..13)).count());
    Ok(Weather {
        temp: n(&c["temperature_2m"]), feels: n(&c["apparent_temperature"]), humidity: n(&c["relative_humidity_2m"]), code: n(&c["weather_code"]) as u32,
        day: n(&c["is_day"]) > 0.0, wind: n(&c["wind_speed_10m"]), wind_dir: n(&c["wind_direction_10m"]), pressure: n(&c["surface_pressure"]), uv: n(&h["uv_index"][start]),
        hours: (start..h["time"].as_array().map_or(0, |a| a.len()).min(start + 24)).map(|i| Hour { time: s(&h["time"][i]), temp: n(&h["temperature_2m"][i]),
            code: n(&h["weather_code"][i]) as u32, rain: n(&h["precipitation_probability"][i]), day: n(&h["is_day"][i]) > 0.0 }).collect(),
        days: (0..d["time"].as_array().map_or(0, |a| a.len())).map(|i| Day { date: s(&d["time"][i]), code: n(&d["weather_code"][i]) as u32, hi: n(&d["temperature_2m_max"][i]),
            lo: n(&d["temperature_2m_min"][i]), rain: n(&d["precipitation_probability_max"][i]), sunrise: s(&d["sunrise"][i]), sunset: s(&d["sunset"][i]), uv: n(&d["uv_index_max"][i]) }).collect(),
    })
}

fn unescape(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix("<![CDATA[").and_then(|s| s.strip_suffix("]]>")).unwrap_or(s);
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|e| *e < 10) else { out.push('&'); rest = &rest[1..]; continue };
        let e = &rest[1..end];
        let ch = match e { "amp" => Some('&'), "lt" => Some('<'), "gt" => Some('>'), "quot" => Some('"'), "apos" => Some('\''), "nbsp" => Some(' '),
            _ => e.strip_prefix("#x").and_then(|h| u32::from_str_radix(h, 16).ok()).or_else(|| e.strip_prefix('#').and_then(|d| d.parse().ok())).and_then(char::from_u32) };
        match ch { Some(c) => { out.push(c); rest = &rest[end + 1..]; } None => { out.push('&'); rest = &rest[1..]; } }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
pub fn feed_titles(xml: &str) -> Vec<String> {
    let tag = if xml.contains("<item") { "<item" } else { "<entry" };
    xml.split(tag).skip(1).take(20).filter_map(|it| {
        let a = it.find("<title")?;
        let a = a + it[a..].find('>')? + 1;
        let b = a + it[a..].find("</title>")?;
        Some(unescape(&it[a..b])).filter(|t| !t.is_empty())
    }).collect()
}

pub fn run_command(c: &str) -> Result<String> {
    #[cfg(windows)] let mut cmd = { use std::os::windows::process::CommandExt; let mut k = Command::new("cmd"); k.args(["/C", c]).creation_flags(0x0800_0000); k };
    #[cfg(not(windows))] let mut cmd = { let mut k = Command::new("/bin/sh"); k.args(["-c", c]); k };
    let mut ch = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let mut so = ch.stdout.take().unwrap();
    let reader = std::thread::spawn(move || { let mut b = vec![]; let _ = so.by_ref().take(16384).read_to_end(&mut b); b });
    let t = Instant::now();
    let st = loop {
        if let Some(s) = ch.try_wait()? { break s; }
        if t.elapsed() > Duration::from_secs(10) { let _ = ch.kill(); let _ = ch.wait(); bail!("took longer than 10 s"); }
        std::thread::sleep(Duration::from_millis(40));
    };
    if !st.success() { bail!("command failed ({})", st.code().unwrap_or(-1)); }
    Ok(String::from_utf8_lossy(&reader.join().unwrap_or_default()).trim().to_string())
}

/// Output of a helper program, without flashing a console window on Windows.
fn quiet(prog: &str, args: &[&str]) -> Option<String> {
    let mut c = Command::new(prog);
    c.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)] { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    c.output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
}

fn gpu() -> Option<(f32, String)> {
    #[cfg(target_os = "macos")]
    if let Some(s) = quiet("/usr/sbin/ioreg", &["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"]) {
        let u = s.split("\"Device Utilization %\"=").nth(1)?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
        let name = s.split("\"model\" = \"").nth(1).and_then(|m| m.split('"').next()).unwrap_or("GPU").to_string();
        return Some((u, name));
    }
    #[cfg(target_os = "linux")]
    for i in 0..4 {
        if let Ok(s) = std::fs::read_to_string(format!("/sys/class/drm/card{i}/device/gpu_busy_percent")) && let Ok(v) = s.trim().parse() { return Some((v, "GPU".into())); }
    }
    let s = quiet("nvidia-smi", &["--query-gpu=utilization.gpu,name", "--format=csv,noheader,nounits"])?;
    let (u, n) = s.lines().next()?.split_once(',')?;
    Some((u.trim().parse().ok()?, n.trim().replace("NVIDIA ", "")))
}

fn local_ip() -> String {
    // Connecting a UDP socket sends nothing; it only asks the OS which address it would use.
    std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| { s.connect("192.0.2.1:9")?; s.local_addr() }).map(|a| a.ip().to_string()).unwrap_or_default()
}

fn push(h: &mut VecDeque<f32>, v: f32) { if h.len() >= HISTORY { h.pop_front(); } h.push_back(v); }

fn sample_system(snap: Arc<RwLock<Snapshot>>, stop: Arc<AtomicBool>) {
    use sysinfo::{Components, Disks, Networks, ProcessesToUpdate, System};
    let Ok(mut sys) = System::new_all() else { return };
    // Any of these may be missing (containers, locked-down machines); the rest still work.
    let mut nets = Networks::new_with_refreshed_list().ok();
    let mut disks = Disks::new_with_refreshed_list().ok();
    let mut comps = Components::new_with_refreshed_list().ok();
    let mut gpus = sysinfo::Gpus::new_with_refreshed_list().ok();
    let bat = starship_battery::Manager::new().ok();
    let mut last = Instant::now();
    let (mut gpu_now, mut bat_now, mut tick) = (None, None, 0u32);
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_secs(2));
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        if let Some(n) = &mut nets { n.refresh(true); }
        let dt = last.elapsed().as_secs_f64().max(0.1);
        last = Instant::now();
        let fresh = tick % 3 == 0;
        if fresh {
            sys.refresh_processes(ProcessesToUpdate::All, true);
            if let Some(c) = &mut comps { c.refresh(true); }
            // Busiest adapter first, so an idle integrated GPU does not hide the real one.
            gpu_now = gpus.as_mut().and_then(|g| {
                g.refresh(true);
                g.iter().filter_map(|g| Some((g.usage()?, g.model().unwrap_or("GPU").to_string()))).max_by(|a, b| a.0.total_cmp(&b.0))
            }).or_else(gpu);
        }
        if tick % 15 == 0 {
            if let Some(d) = &mut disks { d.refresh(true); }
            bat_now = bat.as_ref().and_then(|m| m.batteries().ok()?.next()?.ok()).map(|b| {
                let pct = b.state_of_charge().value * 100.0;
                (pct, matches!(b.state(), starship_battery::State::Charging | starship_battery::State::Full))
            });
        }
        tick = tick.wrapping_add(1);
        let real = |n: &str| !(n.starts_with("lo") || n.starts_with("utun") || n.starts_with("awdl") || n.starts_with("llw") || n.starts_with("bridge") || n.starts_with("docker") || n.starts_with("veth") || n.starts_with("br-"));
        let (mut down, mut up) = (0u64, 0u64);
        for (_, d) in nets.iter().flat_map(|n| n.iter()).filter(|(n, _)| real(&n.to_string_lossy())) { down += d.received(); up += d.transmitted(); }
        let cores = sys.cpus().len().max(1) as f32;
        let mut g = snap.write().unwrap();
        let s = &mut g.sys;
        s.ready = true;
        s.cpu = sys.global_cpu_usage();
        s.cores = sys.cpus().iter().map(|c| c.usage()).collect();
        s.cpu_name = sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default();
        (s.mem_used, s.mem_total, s.swap_used, s.swap_total) = (sys.used_memory(), sys.total_memory(), sys.used_swap(), sys.total_swap());
        (s.down, s.up) = (down as f64 / dt, up as f64 / dt);
        s.uptime = System::uptime().unwrap_or(0);
        s.load = if cfg!(windows) { None } else { System::load_average().ok().map(|l| [l.one, l.five, l.fifteen]) };
        s.gpu = gpu_now.as_ref().map(|g| g.0);
        if let Some((_, n)) = &gpu_now { s.gpu_name = n.clone(); }
        s.battery = bat_now;
        if fresh {
            s.disks = disks.iter().flat_map(|d| d.iter()).map(|d| Disk { mount: d.mount_point().to_string_lossy().into(), total: d.total_space(), free: d.available_space() }).collect();
            let mut t: Vec<(String, f32)> = comps.iter().flat_map(|c| c.iter()).filter_map(|c| Some((c.label().to_string(), c.temperature()?))).filter(|t| t.1 > 1.0 && t.1 < 150.0).collect();
            t.sort_by(|a, b| b.1.total_cmp(&a.1));
            s.temps = t;
            let mut by: HashMap<String, (f32, u64)> = HashMap::new();
            for p in sys.processes().values().filter(|p| p.thread_kind().is_none()) {
                let e = by.entry(p.name().to_string_lossy().into()).or_default();
                e.0 += p.cpu_usage() / cores; e.1 += p.memory();
            }
            s.procs = by.into_iter().map(|(n, (c, m))| (n, c, m)).collect();
            s.os = System::long_os_version().unwrap_or_default();
            s.host = System::host_name().unwrap_or_default();
            s.ip = local_ip();
        }
        let (c, m, d, u) = (s.cpu, s.mem_used as f32 / s.mem_total.max(1) as f32 * 100.0, s.down as f32, s.up as f32);
        push(&mut s.h_cpu, c); push(&mut s.h_mem, m); push(&mut s.h_down, d); push(&mut s.h_up, u);
        if let Some(v) = s.gpu { push(&mut s.h_gpu, v); }
    }
}

#[derive(Default)]
struct Wanted { jobs: HashSet<Job>, ha: (String, String) }
#[derive(Default)]
struct Sched { due: HashMap<Job, Instant>, busy: HashSet<Job>, fails: HashMap<Job, u32>, /** Follow Home Assistant closely until then. */ hurry: Option<Instant> }

/// Owns the background threads. Dropping it stops them.
pub struct Engine { pub snap: Arc<RwLock<Snapshot>>, wanted: Arc<Mutex<Wanted>>, sched: Arc<Mutex<Sched>>, stop: Arc<AtomicBool>, presses: Sender<Press> }

struct Press { scene: usize, entity: String, on: bool }

impl Engine {
    pub fn start() -> Self {
        let (presses, rx) = channel();
        let e = Engine { snap: Default::default(), wanted: Default::default(), sched: Default::default(), stop: Default::default(), presses };
        { let (s, w, d) = (e.snap.clone(), e.wanted.clone(), e.sched.clone()); std::thread::spawn(move || switch(rx, s, w, d)); }
        { let (s, x) = (e.snap.clone(), e.stop.clone()); std::thread::spawn(move || sample_system(s, x)); }
        { let (s, x) = (e.snap.clone(), e.stop.clone()); std::thread::spawn(move || {
            let mut src = crate::media::Source::new();
            while !x.load(Ordering::Relaxed) { let m = src.poll(); s.write().unwrap().media = m; std::thread::sleep(Duration::from_millis(1500)); }
        }); }
        { let (s, w, d, x) = (e.snap.clone(), e.wanted.clone(), e.sched.clone(), e.stop.clone()); std::thread::spawn(move || {
            while !x.load(Ordering::Relaxed) { launch(&s, &w, &d); std::thread::sleep(Duration::from_millis(400)); }
        }); }
        e
    }
    pub fn want(&self, p: &Project) {
        let ha = (p.settings.ha_url.clone(), p.settings.ha_token.clone());
        let jobs = needs(p);
        let mut w = self.wanted.lock().unwrap();
        if w.ha != ha {
            let mut s = self.sched.lock().unwrap();
            s.due.retain(|j, _| !matches!(j, Job::Ha | Job::HaHistory(_)));
            let mut n = self.snap.write().unwrap();
            n.out.retain(|j, _| !matches!(j, Job::Ha | Job::HaHistory(_)));
            n.err.retain(|j, _| !matches!(j, Job::Ha | Job::HaHistory(_)));
        }
        *w = Wanted { jobs, ha };
    }
    /// Switch a Home Assistant entity. Returns at once; a failure shows up in `Snapshot::note`.
    pub fn control(&self, scene: usize, entity: &str, on: bool) { let _ = self.presses.send(Press { scene, entity: entity.into(), on }); }
    /// Ask for everything again now (the display's OK button).
    pub fn refresh_all(&self) { self.sched.lock().unwrap().due.clear(); }
}
impl Drop for Engine { fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); } }

/// Carries out presses one at a time, in order.
fn switch(rx: Receiver<Press>, snap: Arc<RwLock<Snapshot>>, wanted: Arc<Mutex<Wanted>>, sched: Arc<Mutex<Sched>>) {
    // What we last asked for, so quick presses on a thermostat add up before its state catches up.
    let mut asked: HashMap<String, (f64, Instant)> = HashMap::new();
    for p in rx {
        let ha = wanted.lock().unwrap().ha.clone();
        let state = match snap.read().unwrap().out.get(&Job::Ha) { Some(Out::Ha(m)) => m.get(&p.entity).cloned(), _ => None };
        let Some(state) = state else { continue };
        let recent = asked.get(&p.entity).filter(|a| a.1.elapsed() < Duration::from_secs(10)).map(|a| a.0);
        let r = ha_call(&p.entity, &state, p.on, recent).and_then(|c| match c {
            Some(c) => ha_service(&ha.0, &ha.1, &p.entity, &c).map(|_| if let Some((_, v)) = c.value { asked.insert(p.entity.clone(), (v, Instant::now())); }),
            None => Ok(()),
        });
        snap.write().unwrap().note = r.err().map(|e| (p.scene, format!("{}: {e}", state.name), Instant::now()));
        let mut s = sched.lock().unwrap();
        s.due.remove(&Job::Ha);
        s.hurry = Some(Instant::now() + Duration::from_secs(20));
    }
}

fn launch(snap: &Arc<RwLock<Snapshot>>, wanted: &Arc<Mutex<Wanted>>, sched: &Arc<Mutex<Sched>>) {
    let (jobs, ha) = { let w = wanted.lock().unwrap(); (w.jobs.clone(), w.ha.clone()) };
    let now = Instant::now();
    {
        let mut n = snap.write().unwrap();
        n.out.retain(|j, _| jobs.contains(j));
        n.err.retain(|j, _| jobs.contains(j));
        sched.lock().unwrap().due.retain(|j, _| jobs.contains(j));
    }
    for job in jobs {
        {
            let mut s = sched.lock().unwrap();
            if s.busy.len() >= 8 { return; }
            if s.busy.contains(&job) || s.due.get(&job).is_some_and(|d| *d > now) { continue; }
            s.busy.insert(job.clone());
        }
        let (snap, sched, wanted, ha) = (snap.clone(), sched.clone(), wanted.clone(), ha.clone());
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(|| job.run(&ha)).unwrap_or_else(|_| Err(anyhow!("internal error")));
            let still = wanted.lock().unwrap().ha == ha || !matches!(job, Job::Ha | Job::HaHistory(_));
            let mut s = sched.lock().unwrap();
            s.busy.remove(&job);
            if !still { return; }
            let mut wait = job.every();
            if job == Job::Ha && s.hurry.is_some_and(|t| t > Instant::now()) { wait = 2; }
            {
                let mut n = snap.write().unwrap();
                match r {
                    Ok(v) => { s.fails.remove(&job); n.err.remove(&job); n.out.insert(job.clone(), v); }
                    Err(e) => {
                        let f = s.fails.entry(job.clone()).or_default();
                        *f += 1;
                        // Ride out a blip on the last good value, then show the problem instead of stale data.
                        if *f >= 3 || matches!(job, Job::Ping(_)) { n.out.remove(&job); }
                        n.err.insert(job.clone(), e.to_string());
                        wait = wait.min(20 * 2u64.pow((*f).min(5)));
                    }
                }
            }
            s.due.insert(job, Instant::now() + Duration::from_secs(wait));
        });
    }
}

pub fn needs(p: &Project) -> HashSet<Job> {
    let mut j = HashSet::new();
    let ha_on = !p.settings.ha_url.trim().is_empty() && !p.settings.ha_token.trim().is_empty();
    if ha_on { j.insert(Job::Ha); }          // also feeds the entity picker
    for w in p.scenes.iter().flat_map(|s| &s.widgets) { if let Some(d) = crate::widgets::def(&w.kind) {
        let f = |k: &str| crate::widgets::prop(d, &w.props, k).trim().to_string();
        let mut add = |v: String, mk: fn(String) -> Job| if !v.is_empty() { j.insert(mk(v)); };
        match w.kind.as_str() {
            "air" => { if let Some(q) = air_query(&p.settings) { j.insert(Job::Air(q)); } }
            "ha_graph" => if ha_on { add(f("entity"), Job::HaHistory) },
            "rss" => add(f("url"), Job::Feed),
            "crypto" => add(f("coin").to_lowercase(), Job::Coin),
            "github" => add(f("repo"), Job::Repo),
            "ping" => add(f("host"), Job::Ping),
            "json" => add(f("url"), Job::Json),
            "command" => add(f("command"), Job::Cmd),
            _ if d.category == "Weather" => { if let Some(q) = weather_query(&p.settings) { j.insert(Job::Weather(q)); } }
            _ => {}
        }
    } }
    j
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn feeds() {
        let rss = "<rss><title>Site</title><item><title><![CDATA[A & B]]></title></item><item><title>Caf&#233; &amp; co &bogus; x</title></item></rss>";
        assert_eq!(feed_titles(rss), ["A & B", "Café & co &bogus; x"]);
        assert_eq!(feed_titles("<feed><entry><title type=\"html\">Hi</title></entry></feed>"), ["Hi"]);
        assert!(feed_titles("<html>").is_empty());
    }
    #[test] fn buttons_map_to_services() {
        let st = |s: &str, a: Value| HaState { state: s.into(), name: "X".into(), unit: String::new(), attrs: a };
        let call = |id: &str, e: &HaState, on, r| ha_call(id, e, on, r).unwrap().map(|c| (format!("{}.{}", c.domain, c.service), c.value.map(|v| v.1)));
        let off = st("off", Value::Null);
        assert_eq!(call("light.a", &off, true, None), Some(("homeassistant.turn_on".into(), None)));
        assert_eq!(call("switch.a", &off, false, None), Some(("homeassistant.turn_off".into(), None)));
        assert_eq!(call("lock.a", &off, false, None), Some(("lock.lock".into(), None)));
        assert_eq!(call("cover.a", &off, true, None), Some(("cover.open_cover".into(), None)));
        assert_eq!(call("scene.a", &off, false, None), None);
        let c = st("heat", serde_json::json!({"temperature": 21, "target_temp_step": 0.5, "max_temp": 22}));
        assert_eq!(call("climate.a", &c, true, None).unwrap().1, Some(21.5));
        assert_eq!(call("climate.a", &c, true, Some(22.0)).unwrap().1, Some(22.0));      // stops at the limit
        assert_eq!(call("climate.a", &c, false, Some(21.5)).unwrap().1, Some(21.0));
        assert!(ha_call("climate.a", &off, true, None).is_err());
        assert!(ha_call("light.a", &st("unavailable", Value::Null), true, None).is_err());
        assert!(!controllable("sensor.a") && !controllable("binary_sensor.door"));
    }
    /// A press goes out as the right request, the new state comes back quickly, and failures are reported.
    #[test] fn presses_reach_home_assistant() {
        use std::io::{BufRead, BufReader, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let calls: Arc<Mutex<Vec<String>>> = Default::default();
        let log = calls.clone();
        std::thread::spawn(move || {
            let mut on = false;
            for s in l.incoming() {
                let Ok(s) = s else { break };
                let mut r = BufReader::new(s);
                let (mut head, mut auth, mut len) = (String::new(), false, 0);
                r.read_line(&mut head).unwrap();
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap_or(0) < 3 { break; }
                    let h = h.trim().to_lowercase();
                    if h == "authorization: bearer tok" { auth = true; }
                    if let Some(n) = h.strip_prefix("content-length: ") { len = n.parse().unwrap(); }
                }
                let mut b = vec![0; len];
                r.read_exact(&mut b).unwrap();
                let (mut code, mut out) = ("200 OK", "[]".to_string());
                if !auth { code = "401 Unauthorized"; }
                else if head.starts_with("POST") {
                    let path = head.split(' ').nth(1).unwrap().to_string();
                    if path.contains("lock") { code = "500 Internal Server Error"; } else { on = path.ends_with("turn_on"); }
                    log.lock().unwrap().push(format!("{path} {}", String::from_utf8_lossy(&b).split_whitespace().collect::<String>()));
                } else { out = format!(r#"[{{"entity_id":"light.a","state":"{}","attributes":{{"friendly_name":"Lamp"}}}},{{"entity_id":"lock.b","state":"locked","attributes":{{"friendly_name":"Door"}}}}]"#, if on { "on" } else { "off" }); }
                let _ = write!(r.get_mut(), "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
            }
        });
        let e = Engine::start();
        let mut p = Project::default();
        (p.settings.ha_url, p.settings.ha_token) = (url, "tok".into());
        e.want(&p);
        let until = |what: &str, f: &dyn Fn(&Snapshot) -> bool| {
            let t = Instant::now();
            while !f(&e.snap.read().unwrap()) { assert!(t.elapsed() < Duration::from_secs(8), "{what}"); std::thread::sleep(Duration::from_millis(20)); }
        };
        let lamp = |s: &Snapshot, want: &str| matches!(s.out.get(&Job::Ha), Some(Out::Ha(m)) if m["light.a"].state == want);
        until("first state", &|s| lamp(s, "off"));
        e.control(0, "light.a", true);
        until("lamp on, well before the usual 10 s", &|s| lamp(s, "on"));
        e.control(2, "lock.b", false);
        until("failure is reported", &|s| s.note.as_ref().is_some_and(|n| n.0 == 2 && n.1 == "Door: server said 500"));
        e.control(0, "light.a", false);
        until("lamp off", &|s| lamp(s, "off") && s.note.is_none());
        assert_eq!(*calls.lock().unwrap(), [r#"/api/services/homeassistant/turn_on {"entity_id":"light.a"}"#, r#"/api/services/lock/lock {"entity_id":"lock.b"}"#, r#"/api/services/homeassistant/turn_off {"entity_id":"light.a"}"#]);
    }
    #[test] fn encoding() { assert_eq!(percent_decode(&enc("São Paulo/ü%")), "São Paulo/ü%"); }
    #[test] #[cfg(unix)] fn commands() {
        assert_eq!(run_command("echo hi").unwrap(), "hi");
        assert!(run_command("exit 3").is_err());
    }
}

/// Made-up but plausible data: used by tests and by `inkdeck --sheet`.
pub fn demo() -> (Snapshot, crate::model::Settings) {
    let set = crate::model::Settings { city: "Demo".into(), lat: Some(52.52), lon: Some(13.41), ha_url: "http://demo".into(), ha_token: "demo".into(), ..Default::default() };
    let mut s = Snapshot::default();
    let wave = |a: f32, b: f32, k: f32| (0..HISTORY).map(|i| a + b * ((i as f32 / k).sin() + (i as f32 / 5.3).cos() * 0.4)).collect::<VecDeque<f32>>();
    s.sys = Sys { ready: true, cpu: 37.0, cores: vec![62.0, 41.0, 88.0, 12.0, 30.0, 7.0, 54.0, 23.0], cpu_name: "Apple M2".into(), mem_used: 11 << 30, mem_total: 16 << 30, swap_used: 1 << 30, swap_total: 4 << 30,
        disks: vec![Disk { mount: "/".into(), total: 494 << 30, free: 181 << 30 }], down: 3_400_000.0, up: 220_000.0,
        temps: vec![("CPU die".into(), 61.0), ("GPU".into(), 54.0), ("SSD".into(), 41.0), ("Battery".into(), 31.0)], gpu: Some(22.0), gpu_name: "Apple M2".into(), battery: Some((76.0, true)),
        uptime: 356_000, load: Some([2.1, 1.8, 1.5]), procs: vec![("Zed".into(), 14.0, 900 << 20), ("Firefox".into(), 9.0, 2100 << 20), ("WindowServer".into(), 6.0, 700 << 20), ("Music".into(), 2.0, 300 << 20)],
        os: "macOS 27.3".into(), host: "studio".into(), ip: "192.168.1.20".into(), h_cpu: wave(40.0, 20.0, 13.0), h_mem: wave(66.0, 4.0, 30.0), h_down: wave(2e6, 1e6, 9.0), h_up: wave(2e5, 1e5, 7.0), h_gpu: wave(20.0, 9.0, 8.0) };
    let art = image::GrayImage::from_fn(300, 300, |x, y| { let d = (((x as f32 - 190.0).powi(2) + (y as f32 - 110.0).powi(2)).sqrt() / 1.2) as u32; image::Luma([if d < 62 { 250 } else { (40 + (x + y) / 4 + d / 4).min(235) as u8 }]) });
    s.media = Some(Media { title: "A Long Walk Through Quiet Streets".into(), artist: "The Example Band".into(), album: "Placeholder".into(), app: "Music".into(), playing: true, elapsed: 83.0, duration: 241.0, at: None, art: Some(Arc::new(art)) });
    let codes = [2, 61, 3, 0, 71, 95, 45];
    let w = Weather { temp: 7.4, feels: 4.0, humidity: 71.0, code: 2, day: true, wind: 18.0, wind_dir: 235.0, pressure: 1014.0, uv: 3.0,
        hours: (0..24).map(|i| Hour { time: format!("2026-12-31T{i:02}:00"), temp: 7.0 - i as f32 / 5.0, code: codes[i / 2 % 7], rain: ((i * 37) % 100) as f32, day: (8..17).contains(&i) }).collect(),
        days: (0..7).map(|i| Day { date: (chrono::NaiveDate::from_ymd_opt(2026, 12, 31).unwrap() + chrono::Days::new(i)).to_string(), code: codes[i as usize], hi: 8.0 - i as f32, lo: 1.0 - i as f32, rain: 40.0, sunrise: "2026-12-31T08:17".into(), sunset: "2026-12-31T16:02".into(), uv: 1.0 }).collect() };
    s.out.insert(Job::Weather(weather_query(&set).unwrap()), Out::Weather(w));
    s.out.insert(Job::Air(air_query(&set).unwrap()), Out::Air(42.0, 9.0, 15.0));
    let e = |st: &str, n: &str, u: &str, a: Value| HaState { state: st.into(), name: n.into(), unit: u.into(), attrs: a };
    s.out.insert(Job::Ha, Out::Ha([
        ("sensor.living".to_string(), e("21.4", "Living room", "°C", serde_json::json!({"device_class": "temperature"}))), ("sensor.power".into(), e("412", "House power", "W", serde_json::json!({"device_class": "power"}))),
        ("light.desk".into(), e("on", "Desk lamp", "", Value::Null)), ("lock.front".into(), e("locked", "Front door", "", Value::Null)),
        ("climate.hall".into(), e("heat", "Hallway", "", serde_json::json!({"current_temperature": 19.5, "temperature": 21})))].into()));
    s.out.insert(Job::HaHistory("sensor.living".into()), Out::Series(wave(21.0, 0.8, 17.0).into()));
    s.out.insert(Job::Feed("https://feeds.bbci.co.uk/news/rss.xml".into()), Out::Lines(vec!["Example headline that is long enough to need a second line on the display".into(), "Short headline".into(), "Another example story".into(), "One more".into()]));
    s.out.insert(Job::Coin("bitcoin".into()), Out::Coin(98123.0, 1.8));
    s.out.insert(Job::Repo("zed-industries/gpui".into()), Out::Repo(12840, 910, 214));
    s.out.insert(Job::Ping("1.1.1.1".into()), Out::Ping(12.0));
    s.out.insert(Job::Json("demo".into()), Out::Json(serde_json::json!({"data": [{"price": 3.1415}]})));
    s.out.insert(Job::Cmd("demo".into()), Out::Text("42 widgets".into()));
    (s, set)
}
pub fn demo_props(w: &mut crate::model::Widget) {
    let set: &[(&str, &str)] = match w.kind.as_str() { "ha_sensor" | "ha_gauge" | "ha_graph" => &[("entity", "sensor.living"), ("max", "30")], "ha_state" => &[("entity", "light.desk")], "ha_climate" => &[("entity", "climate.hall")],
        "ha_list" => &[("entities", "sensor.living, sensor.power, light.desk, lock.front")], "json" => &[("url", "demo"), ("path", "data.0.price"), ("label", "Pi")], "command" => &[("command", "demo"), ("label", "Shell")], "temp_pick" => &[("sensors", "GPU\nCPU die\nGone")], _ => &[] };
    for (k, v) in set { w.props.insert(k.to_string(), v.to_string()); }
}
