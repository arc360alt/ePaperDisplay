//! One background thread owns the display. It keeps a connection up over Wi-Fi or USB, and
//! brings the panel's stored scenes in line with whatever frames it was last given.
use crate::{flash, protocol::{Decoder, Packet, Spot, controls_body, encode, frame_body, msg, proof, read_control, sleep_body}};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    io::{ErrorKind, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::mpsc::{Receiver, Sender, channel},
    time::{Duration, Instant},
};

pub const USB_BAUD: u32 = 230_400;

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Info { pub id: String, pub name: String, pub version: String, pub ip: String, pub ssid: String, pub rssi: i32, pub display_ok: bool, pub paired: bool, pub scene: usize, pub scenes: usize, pub refreshes: u64, pub proto: u64,
    /// Hibernating: the panel is off and the display only waits to be woken.
    pub asleep: bool }
impl Info {
    fn parse(b: &[u8]) -> Result<Self> {
        let v: Value = serde_json::from_slice(b)?;
        if v["product"] != "inkdeck" { bail!("not an Inkdeck display"); }
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        Ok(Info { id: s("id"), name: s("name"), version: s("version"), ip: s("ip"), ssid: s("ssid"), rssi: v["rssi"].as_i64().unwrap_or(0) as i32, display_ok: v["display_ok"].as_bool().unwrap_or(false),
            paired: v["paired"].as_bool().unwrap_or(false), scene: v["scene"].as_u64().unwrap_or(0) as usize, scenes: v["scenes"].as_u64().unwrap_or(0) as usize, refreshes: v["refreshes"].as_u64().unwrap_or(0), proto: v["proto"].as_u64().unwrap_or(1), asleep: v["asleep"].as_bool().unwrap_or(false) })
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Status { #[default] Offline, Connecting(String), Usb(Info), Wifi(Info) }
impl Status { pub fn info(&self) -> Option<&Info> { match self { Status::Usb(i) | Status::Wifi(i) => Some(i), _ => None } } }

#[derive(Clone, Debug, PartialEq)]
pub struct Net { pub ssid: String, pub rssi: i32, pub open: bool }

#[derive(Clone, Default, Debug)]
pub struct Target { pub addr: String, pub id: String, pub token: String, pub usb_port: String }

pub enum Cmd {
    Target(Target),
    /// Finished 1-bit images for every scene; `full` forces a flashing refresh of the visible one.
    /// `spots` are the things on them the dial can select and switch.
    Frames { frames: Vec<Vec<u8>>, spots: Vec<Spot>, full: bool },
    Show(usize),
    Settings { full_every: u32, flip: bool },
    Identify,
    /// Leave this image on the panel, switch it off and wait, using as little power as possible.
    Hibernate(Vec<u8>),
    Wake,
    Scan,
    Join { ssid: String, pass: String, token: String },
    Forget,
    Flash(String),
}
#[derive(Clone, Debug)]
pub enum Event {
    Status(Status), Scene(usize), Key(String), /** A control was switched on or off at the display. */ Control { id: u32, on: bool }, Nets(Vec<Net>), Joined(Result<String, String>),
    Progress(f32, String), Flashed(Result<(), String>), Synced, Found { addr: String }, Error(String),
}

trait Pipe: Read + Write + Send {}
impl<T: Read + Write + Send> Pipe for T {}

pub struct Conn { io: Box<dyn Pipe>, dec: Decoder, inbox: VecDeque<Packet>, seq: u8, pub usb: bool, pub info: Info }

impl Conn {
    pub fn usb(port: &str) -> Result<Self> {
        let mut p = serialport::new(port, USB_BAUD).timeout(Duration::from_millis(20)).open().map_err(|e| flash::port_error(port, &e))?;
        // Release RTS before DTR: the other order pulses the board's reset line.
        let _ = p.write_request_to_send(false);
        let _ = p.write_data_terminal_ready(false);
        let mut c = Conn { io: Box::new(p), dec: Decoder::default(), inbox: VecDeque::new(), seq: 0, usb: true, info: Info::default() };
        for _ in 0..8 {
            if let Ok(p) = c.request(msg::GET_INFO, &[], msg::INFO, Duration::from_millis(700)) { c.info = Info::parse(&p.body)?; return Ok(c); }
        }
        bail!("The display is plugged in but is not running Inkdeck firmware yet.")
    }
    pub fn tcp(addr: &str, token: &str) -> Result<Self> {
        let a = addr.to_socket_addrs()?.next().context("bad address")?;
        let s = TcpStream::connect_timeout(&a, Duration::from_secs(3))?;
        s.set_nodelay(true)?;
        s.set_read_timeout(Some(Duration::from_millis(20)))?;
        s.set_write_timeout(Some(Duration::from_secs(5)))?;
        let mut c = Conn { io: Box::new(s), dec: Decoder::default(), inbox: VecDeque::new(), seq: 0, usb: false, info: Info::default() };
        let nonce = c.wait(Duration::from_secs(3), |p| p.kind == msg::CHALLENGE)?.body;
        let p = c.request(msg::HELLO, &proof(token, &nonce), msg::INFO, Duration::from_secs(3)).context("The display did not accept this computer. Run setup again over USB to pair it.")?;
        c.info = Info::parse(&p.body)?;
        Ok(c)
    }
    fn pump(&mut self) -> Result<()> {
        let mut b = [0u8; 4096];
        match self.io.read(&mut b) {
            Ok(0) if !self.usb => bail!("connection closed"),
            Ok(n) => self.dec.push(&b[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            Err(e) => return Err(e.into()),
        }
        while let Some(p) = self.dec.next() { self.inbox.push_back(p); }
        Ok(())
    }
    pub fn wait(&mut self, t: Duration, want: impl Fn(&Packet) -> bool) -> Result<Packet> {
        let end = Instant::now() + t;
        loop {
            if let Some(i) = self.inbox.iter().position(&want) { return Ok(self.inbox.remove(i).unwrap()); }
            if Instant::now() > end { bail!("no answer from the display"); }
            self.pump()?;
        }
    }
    fn write(&mut self, kind: u8, body: &[u8]) -> Result<u8> {
        self.seq = self.seq.wrapping_add(1).max(1);
        let s = self.seq;
        self.io.write_all(&encode(kind, s, body))?;
        self.io.flush()?;
        Ok(s)
    }
    /// Send and wait for `reply` (or an ACK carrying a status).
    pub fn request(&mut self, kind: u8, body: &[u8], reply: u8, t: Duration) -> Result<Packet> {
        let s = self.write(kind, body)?;
        let p = self.wait(t, |p| p.seq == s && (p.kind == reply || p.kind == msg::ACK))?;
        if p.kind == msg::ACK && p.body.get(1) != Some(&0) {
            match p.body.get(1) { Some(2) => bail!("damaged in transit"), Some(3) => bail!("not allowed over Wi-Fi"), _ => bail!("the display rejected a message") }
        }
        Ok(p)
    }
    /// Like `request`, but repeats: every message is safe to send twice.
    pub fn send(&mut self, kind: u8, body: &[u8]) -> Result<()> {
        // Allow for the wire time of a full frame at the USB speed.
        let t = Duration::from_millis(1200 + body.len() as u64 / 15);
        let mut last = anyhow!("no answer");
        for _ in 0..4 { match self.request(kind, body, msg::ACK, t) { Ok(_) => return Ok(()), Err(e) => last = e } }
        Err(last)
    }
}

/// Looks for a display on the local network. `id` empty accepts any.
pub fn discover(id: &str, t: Duration) -> Option<String> {
    let d = mdns_sd::ServiceDaemon::new().ok()?;
    let rx = d.browse("_inkdeck._tcp.local.").ok()?;
    let end = Instant::now() + t;
    let mut hit = None;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(mdns_sd::ServiceEvent::ServiceResolved(s)) => {
                if !id.is_empty() && !s.get_fullname().starts_with(id) { continue; }
                if let Some(ip) = s.get_addresses_v4().iter().next() { hit = Some(format!("{ip}:{}", s.get_port())); break; }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = d.shutdown();
    hit
}

pub struct Link { tx: Sender<Cmd>, pub rx: Receiver<Event> }
impl Link {
    pub fn start() -> Self {
        let (tx, crx) = channel();
        let (etx, rx) = channel();
        std::thread::spawn(move || Worker { rx: crx, tx: etx, target: Target::default(), conn: None, frames: vec![], sent: vec![], spots: vec![], sent_spots: None, challenge: [0; 16], presses: 0, full: false, last_ping: Instant::now(), next_try: Instant::now(), fails: 0, settings: None, scanning: None, joining: None, status: Status::Offline }.run());
        Link { tx, rx }
    }
    pub fn send(&self, c: Cmd) { let _ = self.tx.send(c); }
}

struct Worker {
    rx: Receiver<Cmd>, tx: Sender<Event>, target: Target, conn: Option<Conn>, frames: Vec<Vec<u8>>, sent: Vec<Option<Vec<u8>>>, full: bool,
    spots: Vec<Spot>, sent_spots: Option<Vec<Spot>>, challenge: [u8; 16], presses: u32,
    last_ping: Instant, next_try: Instant, fails: u32, settings: Option<(u32, bool)>, scanning: Option<Instant>, joining: Option<Instant>, status: Status,
}

impl Worker {
    fn emit(&self, e: Event) -> bool { self.tx.send(e).is_ok() }
    fn status(&mut self, s: Status) { if s != self.status { self.status = s.clone(); self.emit(Event::Status(s)); } }
    fn show_info(&mut self) { if let Some(c) = &self.conn { let i = c.info.clone(); let s = if c.usb { Status::Usb(i) } else { Status::Wifi(i) }; self.status(s); } }
    fn drop_conn(&mut self) { self.conn = None; self.sent.clear(); self.next_try = Instant::now() + Duration::from_secs(1); self.status(Status::Offline); }

    fn run(mut self) {
        loop {
            loop {
                match self.rx.try_recv() {
                    Ok(c) => if let Err(e) = self.command(c) { self.emit(Event::Error(format!("{e:#}"))); },
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(_) => return,
                }
            }
            if self.conn.is_none() {
                if Instant::now() >= self.next_try && (!self.target.usb_port.is_empty() || !self.target.id.is_empty()) { self.connect(); }
                if self.conn.is_none() { std::thread::sleep(Duration::from_millis(50)); continue; }
            }
            if self.service().is_err() { self.drop_conn(); }
        }
    }

    fn connect(&mut self) {
        self.status(Status::Connecting("Looking for the display".into()));
        let t = self.target.clone();
        let mut got = None;
        if !t.id.is_empty() && !t.token.is_empty() {
            if !t.addr.is_empty() { got = Conn::tcp(&t.addr, &t.token).ok(); }
            // The router may have handed out a new address.
            if got.is_none() && self.fails % 3 == 0 && let Some(a) = discover(&t.id, Duration::from_secs(3)) {
                got = Conn::tcp(&a, &t.token).ok();
                if got.is_some() { self.target.addr = a.clone(); self.emit(Event::Found { addr: a }); }
            }
        }
        if got.is_none() && !t.usb_port.is_empty() && flash::ports().iter().any(|p| p.name == t.usb_port) { got = Conn::usb(&t.usb_port).ok(); }
        match got {
            Some(c) => {
                self.fails = 0; self.sent.clear(); self.last_ping = Instant::now();
                self.emit(Event::Scene(c.info.scene));
                self.conn = Some(c);
                self.show_info();
                if let Some((f, r)) = self.settings { let _ = self.push_settings(f, r); }
            }
            None => { self.fails += 1; self.next_try = Instant::now() + Duration::from_secs((3 * self.fails as u64).min(20)); self.status(Status::Offline); }
        }
    }
    fn push_settings(&mut self, full_every: u32, flip: bool) -> Result<()> {
        if let Some(c) = &mut self.conn { c.send(msg::SETTINGS, json!({"full_every": full_every, "flip": flip}).to_string().as_bytes())?; }
        Ok(())
    }
    fn need(&mut self) -> Result<&mut Conn> { self.conn.as_mut().context("The display is not connected") }

    fn command(&mut self, c: Cmd) -> Result<()> {
        match c {
            Cmd::Target(t) => {
                let same = t.id == self.target.id && t.token == self.target.token && t.usb_port == self.target.usb_port;
                self.target = t;
                if !same { self.conn = None; self.sent.clear(); self.fails = 0; self.next_try = Instant::now(); self.status(Status::Offline); }
            }
            Cmd::Frames { frames, spots, full } => { self.frames = frames; self.spots = spots; self.full |= full; }
            Cmd::Show(i) => { let c = self.need()?; c.send(msg::SHOW, &[i as u8, 0])?; c.info.scene = i; }
            Cmd::Settings { full_every, flip } => { self.settings = Some((full_every, flip)); self.push_settings(full_every, flip)?; }
            Cmd::Identify => self.need()?.send(msg::IDENTIFY, &[])?,
            Cmd::Hibernate(bits) => {
                let c = self.need()?;
                if c.info.proto < 3 { bail!("This display's firmware is too old to hibernate. Connect it with USB and run setup to update it."); }
                c.send(msg::SLEEP, &sleep_body(Some(&bits)))?;
                c.info.asleep = true;
                self.show_info();
            }
            Cmd::Wake => {
                let c = self.need()?;
                c.send(msg::SLEEP, &sleep_body(None))?;
                c.info.asleep = false;
                self.show_info();
            }
            Cmd::Scan => {
                let r = self.usb_conn().and_then(|c| c.write(msg::WIFI_SCAN, &[]));
                match r { Ok(_) => self.scanning = Some(Instant::now()), Err(e) => { self.emit(Event::Nets(vec![])); return Err(e); } }
            }
            Cmd::Join { ssid, pass, token } => {
                let r = self.usb_conn().and_then(|c| c.write(msg::WIFI_SET, json!({"ssid": ssid, "pass": pass, "token": token}).to_string().as_bytes()));
                match r { Ok(_) => self.joining = Some(Instant::now()), Err(e) => { self.emit(Event::Joined(Err(format!("{e:#}")))); } }
            }
            Cmd::Forget => self.usb_conn()?.send(msg::WIFI_FORGET, &[])?,
            Cmd::Flash(port) => {
                self.conn = None; self.sent.clear();
                self.status(Status::Connecting("Installing firmware".into()));
                let tx = self.tx.clone();
                let r = flash::flash(&port, &mut |f, s| { let _ = tx.send(Event::Progress(f, s.to_string())); });
                let r = r.and_then(|_| {
                    let _ = self.tx.send(Event::Progress(1.0, "Starting the display".into()));
                    let c = Conn::usb(&port).context("The firmware was written but the display did not start")?;
                    self.target.usb_port = port.clone();
                    self.conn = Some(c);
                    Ok(())
                });
                self.show_info();
                if self.conn.is_none() { self.status(Status::Offline); }
                self.emit(Event::Flashed(r.map_err(|e| format!("{e:#}"))));
            }
        }
        Ok(())
    }
    /// Pairing and Wi-Fi changes are only accepted over the cable.
    fn usb_conn(&mut self) -> Result<&mut Conn> {
        if !self.conn.as_ref().is_some_and(|c| c.usb) {
            if self.target.usb_port.is_empty() { bail!("Choose the display's USB port first"); }
            self.conn = Some(Conn::usb(&self.target.usb_port)?);
            self.sent.clear();
            self.show_info();
        }
        Ok(self.conn.as_mut().unwrap())
    }

    fn service(&mut self) -> Result<()> {
        let c = self.conn.as_mut().unwrap();
        let was_asleep = c.info.asleep;
        c.pump()?;
        while let Some(p) = c.inbox.pop_front() {
            match p.kind {
                msg::EVENT => if let Ok(v) = serde_json::from_slice::<Value>(&p.body) {
                    if let Some(s) = v["scene"].as_u64() { c.info.scene = s as usize; let _ = self.tx.send(Event::Scene(s as usize)); }
                    if let Some(k) = v["key"].as_str() { let _ = self.tx.send(Event::Key(k.into())); }
                    if let Some(a) = v["asleep"].as_bool() { c.info.asleep = a; }   // woken by a key on the display
                },
                msg::CONTROL => {
                    let token = if c.usb { None } else { Some(self.target.token.as_str()) };
                    // The press number only ever grows, so a recorded press cannot be played back.
                    if let Some((id, on, n)) = read_control(&p.body, &self.challenge, token) && n > self.presses {
                        self.presses = n;
                        let _ = self.tx.send(Event::Control { id, on });
                    }
                }
                msg::SCAN_RESULT => {
                    self.scanning = None;
                    let v: Value = serde_json::from_slice(&p.body).unwrap_or_default();
                    let mut n: Vec<Net> = v.as_array().into_iter().flatten().filter_map(|e| Some(Net { ssid: e["ssid"].as_str().filter(|s| !s.is_empty())?.into(), rssi: e["rssi"].as_i64()? as i32, open: e["open"].as_bool().unwrap_or(false) })).collect();
                    n.sort_by_key(|n| -n.rssi);
                    let mut seen = std::collections::HashSet::new();
                    n.retain(|n| seen.insert(n.ssid.clone()));
                    let _ = self.tx.send(Event::Nets(n));
                }
                msg::WIFI_RESULT => {
                    self.joining = None;
                    let v: Value = serde_json::from_slice(&p.body).unwrap_or_default();
                    let r = if v["ok"] == true { let a = format!("{}:{}", v["ip"].as_str().unwrap_or(""), v["port"].as_u64().unwrap_or(7979)); c.info.ip = v["ip"].as_str().unwrap_or("").into(); Ok(a) }
                        else { Err(match v["status"].as_i64() { Some(1) => "Network not found. The display only supports 2.4 GHz Wi-Fi.", Some(4) => "The network refused the connection. Check the password.", _ => "Could not join. Check the password, and that the network is 2.4 GHz." }.to_string()) };
                    let _ = self.tx.send(Event::Joined(r));
                }
                _ => {}
            }
        }
        if self.scanning.is_some_and(|t| t.elapsed() > Duration::from_secs(20)) { self.scanning = None; let _ = self.tx.send(Event::Nets(vec![])); }
        if self.joining.is_some_and(|t| t.elapsed() > Duration::from_secs(35)) { self.joining = None; let _ = self.tx.send(Event::Joined(Err("The display did not answer.".into()))); }

        // Nothing goes out while it hibernates: every message wakes its radio.
        if !self.frames.is_empty() && !c.info.asleep {
            if self.sent.len() != self.frames.len() {
                c.send(msg::SCENES, &[self.frames.len() as u8])?;
                self.sent.resize(self.frames.len(), None);
                self.sent_spots = None;
            }
            // Firmware before 1.1 does not know about controls.
            if c.info.proto >= 2 && self.sent_spots.as_ref() != Some(&self.spots) {
                if self.sent_spots.is_none() {       // a new connection, or the display restarted
                    getrandom::fill(&mut self.challenge).map_err(|e| anyhow!("no random source: {e}"))?;
                    self.presses = 0;
                }
                c.send(msg::CONTROLS, &controls_body(&self.challenge, &self.spots))?;
                self.sent_spots = Some(self.spots.clone());
            }
            // The visible scene first, so what you look at updates soonest.
            let first = c.info.scene.min(self.frames.len() - 1);
            let order = std::iter::once(first).chain((0..self.frames.len()).filter(|i| *i != first));
            let next = order.into_iter().find(|i| self.sent[*i].as_ref() != Some(&self.frames[*i]) || (self.full && *i == first));
            if let Some(i) = next {
                let full = self.full && i == first;
                c.send(msg::FRAME, &frame_body(i as u8, full, &self.frames[i]))?;
                if full { self.full = false; }
                self.sent[i] = Some(self.frames[i].clone());
                if self.sent.iter().zip(&self.frames).all(|(a, b)| a.as_ref() == Some(b)) { let _ = self.tx.send(Event::Synced); }
                self.last_ping = Instant::now();
            }
        }
        if self.last_ping.elapsed() > Duration::from_secs(if c.info.asleep { 30 } else { 8 }) {
            self.last_ping = Instant::now();
            let p = c.request(msg::PING, &[], msg::PONG, Duration::from_secs(2)).or_else(|_| c.request(msg::PING, &[], msg::PONG, Duration::from_secs(4)))?;
            let v: Value = serde_json::from_slice(&p.body)?;
            // Fewer scenes than we sent means it restarted and lost them.
            if v["scenes"].as_u64().unwrap_or(0) as usize != self.sent.len() { self.sent.clear(); }
            c.info.rssi = v["rssi"].as_i64().unwrap_or(0) as i32;
            c.info.ip = v["ip"].as_str().unwrap_or("").into();
            c.info.display_ok = v["display_ok"].as_bool().unwrap_or(false);
            c.info.refreshes = v["refreshes"].as_u64().unwrap_or(0);
            c.info.asleep = v["asleep"].as_bool().unwrap_or(false);
            let s = v["scene"].as_u64().unwrap_or(0) as usize;
            if s != c.info.scene { c.info.scene = s; let _ = self.tx.send(Event::Scene(s)); }
            self.show_info();
        }
        if self.conn.as_ref().is_some_and(|c| c.info.asleep != was_asleep) { self.show_info(); }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Speaks the firmware's side of the Wi-Fi handshake and frame exchange.
    fn fake(token: &'static str) -> (String, std::thread::JoinHandle<Vec<Packet>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let nonce = [9u8; 16];
            s.write_all(&encode(msg::CHALLENGE, 0, &nonce)).unwrap();
            let (mut d, mut got, mut authed, mut b) = (Decoder::default(), vec![], false, [0u8; 2048]);
            while let Ok(n) = s.read(&mut b) {
                if n == 0 { break; }
                d.push(&b[..n]);
                while let Some(p) = d.next() {
                    if !authed {
                        authed = p.kind == msg::HELLO && p.body == proof(token, &nonce);
                        let r = if authed { encode(msg::INFO, p.seq, br#"{"product":"inkdeck","id":"inkdeck-1","version":"1.1.0","proto":2,"display_ok":true}"#) } else { encode(msg::ACK, p.seq, &[p.kind, 3]) };
                        s.write_all(&r).unwrap();
                        if !authed { return got; }
                        continue;
                    }
                    // Pretend the first frame was damaged, to exercise the retry.
                    let bad = p.kind == msg::FRAME && got.iter().all(|g: &Packet| g.kind != msg::FRAME);
                    let r = if p.kind == msg::PING { encode(msg::PONG, p.seq, br#"{"scene":0,"scenes":2,"display_ok":true}"#) } else { encode(msg::ACK, p.seq, &[p.kind, if bad { 2 } else { 0 }]) };
                    s.write_all(&r).unwrap();
                    if p.kind == msg::CONTROLS {
                        let press = |key: &str, id: u32, n: u32| {
                            let mut b = id.to_le_bytes().to_vec(); b.push(1); b.extend(n.to_le_bytes());
                            let m = proof(key, &[&p.body[..16], &b].concat());
                            encode(msg::CONTROL, 0, &[b, m].concat())
                        };
                        // Forged, genuine, the same one replayed, genuine again.
                        for m in [press("guess", 1, 1), press(token, 2, 1), press(token, 2, 1), press(token, 3, 2)] { s.write_all(&m).unwrap(); }
                    }
                    got.push(p);
                }
            }
            got
        });
        (addr, h)
    }

    #[test] fn wrong_token_is_refused() {
        let (a, h) = fake("right");
        assert!(Conn::tcp(&a, "wrong").is_err());
        h.join().unwrap();
    }
    #[test] fn frames_reach_a_paired_display_once_and_survive_damage() {
        let (addr, h) = fake("secret");
        let link = Link::start();
        link.send(Cmd::Target(Target { addr, id: "inkdeck-1".into(), token: "secret".into(), usb_port: String::new() }));
        let frames = vec![vec![0xFF; 26928], vec![0x0F; 26928]];
        let spots = vec![Spot { scene: 0, invert: false, id: 2, rect: (8, 8, 128, 96) }];
        link.send(Cmd::Frames { frames: frames.clone(), spots: spots.clone(), full: false });
        link.send(Cmd::Frames { frames, spots, full: false });      // unchanged: must not be sent again
        let (mut wifi, mut pressed) = (false, vec![]);
        loop { match link.rx.recv_timeout(Duration::from_secs(8)).expect("synced") { Event::Status(Status::Wifi(i)) => wifi = i.id == "inkdeck-1", Event::Synced => break, Event::Control { id, on } => pressed.push((id, on)), _ => {} } }
        assert!(wifi);
        assert_eq!(pressed, [(2, true), (3, true)]);
        drop(link);
        let got = h.join().unwrap();
        let sent: Vec<u8> = got.iter().filter(|p| p.kind == msg::FRAME).map(|p| p.body[0]).collect();
        assert_eq!(sent, [0, 0, 1]);
        let c: Vec<_> = got.iter().filter(|p| p.kind == msg::CONTROLS).collect();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].body[16..], [1, 0, 0, 2, 0, 0, 0, 8, 0, 8, 0, 128, 0, 96, 0]);
    }
}
