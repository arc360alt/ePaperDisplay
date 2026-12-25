//! Inkdeck without a window: keeps the display updated, and does setup from a terminal.
use anyhow::{Result, bail};
use inkdeck_core::{canvas::{Align, Canvas, Weight}, data::{self, Engine}, device::{Cmd, Conn, Event, Link}, flash, model::{Project, Scene, render_scene}, session::{Pusher, target}, widgets::{self, Cx}};
use std::{path::Path, time::Duration};

const HELP: &str = "inkdeck-cli <command>
  run                      keep the display updated using the layout saved by the app
  ports                    list USB serial ports
  info <port>              show the display's status over USB
  flash <port>             install the Inkdeck firmware
  wifi <port> <ssid>       join Wi-Fi and pair (password from INKDECK_WIFI_PASSWORD)
  render <dir>             save every scene as PNG, using live data
  sheet <file.png>         picture of every widget with demo data
  boot-image <file.h>      regenerate the firmware's start screen";

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| a.get(i).cloned().ok_or_else(|| anyhow::anyhow!("{HELP}"));
    match a.first().map(|s| s.as_str()) {
        Some("ports") => for p in flash::ports() { println!("{} {}  {}", if p.likely { "*" } else { " " }, p.name, p.detail); },
        Some("info") => println!("{:#?}", Conn::usb(&arg(1)?)?.info),
        Some("flash") => { flash::flash(&arg(1)?, &mut |f, s| eprint!("\r{s}: {:.0}%   ", f * 100.0))?; eprintln!("\nDone. {:#?}", Conn::usb(&arg(1)?)?.info); }
        Some("wifi") => {
            let (mut p, _) = Project::load();
            p.settings.usb_port = arg(1)?;
            let link = Link::start();
            link.send(Cmd::Target(target(&p.settings)));
            link.send(Cmd::Join { ssid: arg(2)?, pass: std::env::var("INKDECK_WIFI_PASSWORD").unwrap_or_default(), token: p.settings.token.clone() });
            for e in link.rx.iter() { match e {
                Event::Status(s) => if let Some(i) = s.info() { p.settings.device_id = i.id.clone(); },
                Event::Joined(Ok(addr)) => { println!("Joined, at {addr}"); p.settings.device_addr = addr; p.settings.setup_done = true; p.save()?; break; }
                Event::Joined(Err(e)) => bail!(e),
                _ => {}
            } }
        }
        Some("run") => run()?,
        Some("render") => {
            let (p, _) = Project::load();
            let dir = arg(1)?; std::fs::create_dir_all(&dir)?;
            let e = Engine::start(); e.want(&p);
            std::thread::sleep(Duration::from_secs(8));
            let snap = e.snap.read().unwrap();
            let cx = Cx { snap: &snap, set: &p.settings, now: chrono::Local::now() };
            for (i, s) in p.scenes.iter().enumerate() { render_scene(s, &cx).to_png(&Path::new(&dir).join(format!("scene-{}.png", i + 1)))?; }
            for (j, e) in &snap.err { eprintln!("{j:?}: {e}"); }
        }
        Some("sheet") => sheet(Path::new(&arg(1)?))?,
        Some("boot-image") => boot_image(Path::new(&arg(1)?))?,
        _ => println!("{HELP}"),
    }
    Ok(())
}

fn run() -> Result<()> {
    let (mut p, warn) = Project::load();
    if let Some(w) = warn { eprintln!("{w}"); }
    if p.settings.usb_port.is_empty() && p.settings.device_id.is_empty() { bail!("No display is set up yet. Run the Inkdeck app, or `inkdeck-cli flash` and `wifi`."); }
    let (e, link, mut push) = (Engine::start(), Link::start(), Pusher::default());
    e.want(&p);
    link.send(Cmd::Target(target(&p.settings)));
    link.send(Cmd::Settings { full_every: p.settings.full_every, flip: p.settings.flip });
    let stamp = || std::fs::metadata(Project::path()).and_then(|m| m.modified()).ok();
    let mut seen = stamp();
    loop {
        while let Ok(ev) = link.rx.try_recv() { match ev {
            Event::Key(k) if k == "ok" => { e.refresh_all(); push.force(true); }
            Event::Control { id, on } => push.control(&p, &e, id, on),
            Event::Error(m) => eprintln!("{m}"),
            Event::Status(_) | Event::Scene(_) | Event::Synced | Event::Key(_) => println!("{ev:?}"),
            _ => {}
        } }
        if stamp() != seen { seen = stamp(); p = Project::load().0; e.want(&p); link.send(Cmd::Target(target(&p.settings))); push.force(false); }
        push.tick(&p, &e, &link);
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn sheet(out: &Path) -> Result<()> {
    use chrono::TimeZone;
    let (snap, set) = data::demo();
    let cx = Cx { snap: &snap, set: &set, now: chrono::Local.with_ymd_and_hms(2026, 12, 31, 10, 42, 0).unwrap() };
    let mut p = Project::default();
    let (w, mut x, mut y, mut row) = (1300, 10, 10, 0);
    let mut placed = vec![];
    for d in widgets::DEFS {
        let mut wd = p.make(d.kind, 0, 0);
        data::demo_props(&mut wd);
        if x + wd.w > w - 10 { x = 10; y += row + 30; row = 0; }
        placed.push((d.name, x, y, widgets::render(&wd, &cx)));
        x += wd.w + 14; row = row.max(wd.h);
    }
    let mut c = Canvas::new(w, y + row + 30);
    for (n, x, y, s) in placed { c.blit(&s, x, y); c.text_in(n, (x, y + s.h + 3, s.w.max(90), 16), 12.0, Weight::Medium, Align::Left); }
    c.to_png(out)
}

fn boot_image(out: &Path) -> Result<()> {
    let mut p = Project::default();
    let (snap, set) = data::demo();
    let cx = Cx { snap: &snap, set: &set, now: chrono::Local::now() };
    let mut s = Scene { name: String::new(), widgets: vec![] };
    for (k, t, x, y, w, h) in [("label", "Inkdeck", 60, 78, 400, 70), ("label", "Open Inkdeck on your computer to set up this display.", 60, 156, 672, 28)] {
        let mut w_ = p.make(k, x, y); (w_.w, w_.h) = (w, h); w_.props.insert("text".into(), t.into()); s.widgets.push(w_);
    }
    let bits = render_scene(&s, &cx).pack();
    let mut o = String::from("// Generated by `inkdeck-cli boot-image`. 792x272, 1 = white.\n#pragma once\n#include <stdint.h>\nstatic const uint8_t BOOT_IMAGE[26928] = {\n");
    for r in bits.chunks(33) { o += &r.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(","); o += ",\n"; }
    o += "};\n";
    std::fs::write(out, o)?;
    Ok(())
}
