//! Developer check of the wire link: timings, dropped frames and scene switching over USB.
use inkdeck_core::{canvas::Canvas, data, device::Conn, model::{Project, Scene, render_scene}, protocol::{controls_body, frame_body, msg, read_control}, widgets::{Cx, controls}};
use std::time::{Duration, Instant};
fn main() -> anyhow::Result<()> {
    let port = std::env::args().nth(1).expect("usage: linktest <port>");
    let t = Instant::now();
    let mut c = Conn::usb(&port)?;
    println!("connected in {:?}", t.elapsed());
    if std::env::args().nth(2).as_deref() == Some("controls") { return dial(c); }
    let (snap, set) = data::demo();
    let cx = Cx { snap: &snap, set: &set, now: chrono::Local::now() };
    let p = Project::default();
    c.send(msg::SCENES, &[p.scenes.len() as u8])?;
    for (i, s) in p.scenes.iter().enumerate() {
        let b = frame_body(i as u8, i == 0, &render_scene(s, &cx).pack());
        let t = Instant::now();
        c.send(msg::FRAME, &b)?;
        println!("scene {i}: {} bytes in {:?}", b.len(), t.elapsed());
    }
    // Worst case: noise that does not compress.
    let mut n = Canvas::new(792, 272);
    let mut r = 1u32;
    for y in 0..272 { for x in 0..792 { r = r.wrapping_mul(1664525).wrapping_add(1013904223); n.set(x, y, r >> 31 == 1); } }
    let b = frame_body(15, false, &n.pack());
    let t = Instant::now();
    let mut bad = 0;
    for _ in 0..8 { if c.request(msg::FRAME, &b, msg::ACK, Duration::from_secs(5)).is_err() { bad += 1; } }
    println!("8 incompressible frames of {} bytes: {bad} failed, {:?} each", b.len(), t.elapsed() / 8);
    c.send(msg::SCENES, &[p.scenes.len() as u8])?;
    for i in [1u8, 2, 0] {
        let q = |c: &mut Conn| -> anyhow::Result<serde_json::Value> { Ok(serde_json::from_slice(&c.request(msg::PING, &[], msg::PONG, Duration::from_secs(3))?.body)?) };
        std::thread::sleep(Duration::from_millis(3500));
        let before = q(&mut c)?["refreshes"].as_u64().unwrap();
        let t = Instant::now();
        c.send(msg::SHOW, &[i, 0])?;
        while q(&mut c)?["refreshes"].as_u64().unwrap() == before { if t.elapsed().as_secs() > 8 { anyhow::bail!("panel never refreshed"); } }
        println!("switched to scene {i} in {:?}, {}", t.elapsed(), q(&mut c)?);
    }
    Ok(())
}

/// Works the display's own keys over the cable and checks that control mode behaves. Takes 100 s, for the two timeouts.
fn dial(mut c: Conn) -> anyhow::Result<()> {
    const HOME: u8 = 0; const EXIT: u8 = 1; const PREV: u8 = 2; const NEXT: u8 = 3; const OK: u8 = 4;
    let (snap, set) = data::demo();
    let cx = Cx { snap: &snap, set: &set, now: chrono::Local::now() };
    let p = demo_scenes();
    let ctl = controls(&p.scenes, &cx);
    let spots: Vec<_> = ctl.iter().map(|c| c.spot.clone()).collect();
    let ids: Vec<u64> = spots.iter().map(|s| s.id as u64).collect();
    assert_eq!(ids.len(), 4);
    let key = [7u8; 16];
    c.send(msg::SCENES, &[2])?;
    for (i, s) in p.scenes.iter().enumerate() { c.send(msg::FRAME, &frame_body(i as u8, i == 0, &render_scene(s, &cx).pack()))?; }
    c.send(msg::CONTROLS, &controls_body(&key, &spots))?;
    c.send(msg::SHOW, &[0, 0])?;
    let press = |c: &mut Conn, k: u8| c.request(msg::KEY, &[k], msg::ACK, Duration::from_secs(2)).map(|_| ());
    let state = |c: &mut Conn| -> anyhow::Result<(Option<u64>, u64, u64)> {
        let v: serde_json::Value = serde_json::from_slice(&c.request(msg::PING, &[], msg::PONG, Duration::from_secs(3))?.body)?;
        Ok((v["focus"].as_u64(), v["scene"].as_u64().unwrap(), v["refreshes"].as_u64().unwrap()))
    };
    anyhow::ensure!(state(&mut c)?.0.is_none(), "starts outside control mode");
    press(&mut c, OK)?;
    anyhow::ensure!(state(&mut c)?.0 == Some(ids[0]), "dial press selects the first control");
    for want in [1, 2, 3, 0] { press(&mut c, NEXT)?; let s = state(&mut c)?; anyhow::ensure!(s.0 == Some(ids[want]) && s.1 == 0, "turning moves the selection, not the scene"); }
    press(&mut c, PREV)?;
    anyhow::ensure!(state(&mut c)?.0 == Some(ids[3]), "and back");
    // The display signs with the token it was paired with, or an empty one.
    let token = if c.info.paired { Project::load().0.settings.token } else { String::new() };
    println!("wifi: {}", if c.info.ip.is_empty() { "not connected" } else { "connected" });
    for (k, on, n) in [(HOME, true, 1u32), (EXIT, false, 2)] {
        press(&mut c, k)?;
        let b = c.wait(Duration::from_secs(2), |p| p.kind == msg::CONTROL)?.body;
        let Some((id, o, num)) = read_control(&b, &key, Some(&token)) else { anyhow::bail!("bad signature, or paired with another computer") };
        anyhow::ensure!(id as u64 == ids[3] && o == on && num >= n, "button reports the selected control");
    }
    println!("select, move, wrap, on, off, signature: ok");
    // A refresh takes about half a second; the panel must have drawn the highlight.
    let before = state(&mut c)?.2;
    press(&mut c, PREV)?; std::thread::sleep(Duration::from_millis(1500));
    anyhow::ensure!(state(&mut c)?.2 > before, "the panel redraws when the selection moves");
    // The selected control disappears: fall back to another, then to none.
    c.send(msg::CONTROLS, &controls_body(&key, &spots[..1]))?;
    anyhow::ensure!(state(&mut c)?.0 == Some(ids[0]), "falls back to a remaining control");
    c.send(msg::CONTROLS, &controls_body(&key, &[]))?;
    anyhow::ensure!(state(&mut c)?.0.is_none(), "leaves when nothing is left");
    press(&mut c, OK)?;
    anyhow::ensure!(state(&mut c)?.0.is_none(), "no control mode without controls");
    c.send(msg::CONTROLS, &controls_body(&key, &spots))?;
    press(&mut c, OK)?; press(&mut c, OK)?;
    anyhow::ensure!(state(&mut c)?.0.is_none(), "second press leaves");
    press(&mut c, NEXT)?;
    anyhow::ensure!(state(&mut c)?.1 == 1, "dial switches scenes again");
    press(&mut c, OK)?;
    anyhow::ensure!(state(&mut c)?.0.is_none(), "a scene without controls has no control mode");
    press(&mut c, PREV)?;
    println!("losing controls, leaving, scene switching: ok");
    press(&mut c, OK)?;
    std::thread::sleep(Duration::from_secs(27));
    anyhow::ensure!(state(&mut c)?.0.is_none(), "leaves when the computer has gone quiet");
    press(&mut c, OK)?;
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(55) { anyhow::ensure!(state(&mut c)?.0.is_some(), "stays while in use"); std::thread::sleep(Duration::from_secs(5)); }
    std::thread::sleep(Duration::from_secs(7));
    anyhow::ensure!(state(&mut c)?.0.is_none(), "leaves after a minute without a key");
    println!("both timeouts: ok");
    Ok(())
}
fn demo_scenes() -> Project {
    let mut p = Project::default();
    let mut ws = vec![];
    for (k, x, y, w, h, key, v) in [("ha_state", 8, 8, 176, 256, "entity", "light.desk"), ("ha_list", 192, 8, 296, 128, "entities", "sensor.living, light.desk, lock.front"), ("ha_climate", 192, 144, 296, 120, "entity", "climate.hall"), ("clock", 496, 8, 288, 256, "format", "24h")] {
        let mut d = p.make(k, x, y); (d.w, d.h) = (w, h); d.props.insert(key.into(), v.into()); ws.push(d);
    }
    p.scenes = vec![Scene { name: "Home".into(), widgets: ws }, p.scenes[0].clone()];
    p
}
