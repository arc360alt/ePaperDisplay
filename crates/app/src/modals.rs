//! Setup wizard and settings.
use crate::{studio::Studio, ui::*};
use gpui::{prelude::*, *};
use inkdeck_core::{data, device::{Cmd, Event, Net, Status}, flash::{self, Port}, session::{sleep_screen, target}};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub enum Step { Pick, Firmware, Wifi, Done }

pub struct Setup {
    pub step: Step, ports: Vec<Port>, scanned: Option<Instant>, port: Option<String>,
    checking: Option<Instant>, progress: Option<(f32, String)>, nets: Option<Vec<Net>>, ssid: Option<String>, joining: bool, error: Option<String>,
}
#[derive(Default)]
pub struct Prefs { places: Vec<(String, f64, f64)>, place_note: String, ha_note: Option<(String, bool)> }

pub enum Modal { Setup(Setup), Settings(Prefs) }

impl Studio {
    pub fn open_setup(&mut self, cx: &mut Context<Self>) {
        self.forget_fields("wifi");
        self.modal = Some(Modal::Setup(Setup { step: Step::Pick, ports: flash::ports(), scanned: Some(Instant::now()), port: None, checking: None, progress: None, nets: None, ssid: None, joining: false, error: None }));
        cx.notify();
    }
    fn setup(&mut self) -> Option<&mut Setup> { match &mut self.modal { Some(Modal::Setup(s)) => Some(s), _ => None } }
    fn busy(&self) -> bool { matches!(&self.modal, Some(Modal::Setup(s)) if s.progress.is_some()) }
    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        if self.busy() { return; }       // never abandon a firmware write half way
        let was_setup = matches!(self.modal, Some(Modal::Setup(_)));
        self.modal = None;
        self.forget_fields("wifi"); self.forget_fields("set:");
        if was_setup { self.link.send(Cmd::Target(target(&self.project.settings))); }
        cx.notify();
    }

    pub fn setup_tick(&mut self) -> bool {
        let Some(s) = self.setup() else { return false };
        if s.step == Step::Pick && s.scanned.is_none_or(|t| t.elapsed().as_secs() >= 2) {
            s.scanned = Some(Instant::now());
            let p = flash::ports();
            if p != s.ports { s.ports = p; return true; }
        }
        // No Inkdeck reply within this time means other firmware is on the board.
        if s.checking.is_some_and(|t| t.elapsed().as_secs() >= 7) { s.checking = None; return true; }
        false
    }
    pub fn setup_status(&mut self) {
        let ok = matches!(self.status, Status::Usb(_));
        if let Some(s) = self.setup() && ok { s.checking = None; }
    }
    pub fn setup_event(&mut self, e: Event, cx: &mut Context<Self>) {
        let info = self.status.info().cloned();
        let Some(s) = self.setup() else { return };
        match e {
            Event::Progress(f, m) => s.progress = Some((f, m)),
            Event::Flashed(r) => {
                s.progress = None;
                match r { Ok(()) => { s.error = None; self.enter_wifi(cx) } Err(m) => s.error = Some(m) }
            }
            Event::Nets(n) => s.nets = Some(n),
            Event::Joined(Ok(addr)) => {
                s.joining = false; s.step = Step::Done; s.error = None;
                let port = s.port.clone().unwrap_or_default();
                let p = &mut self.project.settings;
                p.device_addr = addr; p.usb_port = port; p.setup_done = true;
                if let Some(i) = info { p.device_id = i.id; }
                self.forget_fields("wifi");
                self.save_soon();
                self.link.send(Cmd::Target(target(&self.project.settings)));
            }
            Event::Joined(Err(m)) => { s.joining = false; s.error = Some(m); }
            _ => {}
        }
    }
    fn choose_port(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(s) = self.setup() else { return };
        s.port = Some(name.clone()); s.step = Step::Firmware; s.checking = Some(Instant::now()); s.error = None;
        let mut t = target(&self.project.settings);
        (t.usb_port, t.id, t.addr) = (name, String::new(), String::new());     // talk over the cable while setting up
        self.link.send(Cmd::Target(t));
        cx.notify();
    }
    fn enter_wifi(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.setup() { s.step = Step::Wifi; s.nets = None; s.error = None; }
        self.link.send(Cmd::Scan);
        cx.notify();
    }
    fn join(&mut self, cx: &mut Context<Self>) {
        let pass = self.typed("wifi-pass", cx);
        let typed = self.typed("wifi-name", cx);
        let token = self.project.settings.token.clone();
        let Some(s) = self.setup() else { return };
        if s.joining { return; }
        let ssid = s.ssid.clone().unwrap_or(typed);
        if ssid.trim().is_empty() { s.error = Some("Choose or type a network name.".into()); return cx.notify(); }
        s.joining = true; s.error = None;
        self.link.send(Cmd::Join { ssid, pass, token });
        cx.notify();
    }
    fn usb_only(&mut self, cx: &mut Context<Self>) {
        let info = self.status.info().cloned();
        let Some(s) = self.setup() else { return };
        s.step = Step::Done;
        let port = s.port.clone().unwrap_or_default();
        let p = &mut self.project.settings;
        p.usb_port = port; p.setup_done = true; p.device_addr.clear();
        p.device_id.clear();
        let _ = info;
        self.save_soon();
        self.link.send(Cmd::Target(target(&self.project.settings)));
        cx.notify();
    }

    pub fn render_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (title, body) = match self.modal.take()? {
            Modal::Setup(s) => { let b = self.setup_view(&s, window, cx); self.modal = Some(Modal::Setup(s)); ("Set up your display", b) }
            Modal::Settings(p) => { let b = self.settings_view(&p, window, cx); self.modal = Some(Modal::Settings(p)); ("Settings", b) }
        };
        let busy = self.busy();
        Some(div().absolute().size_full().top_0().left_0().bg(rgba(0x1d1d2066)).flex().items_center().justify_center().occlude()
            .child(div().w(px(560.)).max_h(relative(0.9)).flex().flex_col().rounded(px(12.)).bg(rgb(PANEL)).shadow_xl()
                .child(div().flex().items_center().px(px(22.)).pt(px(18.)).pb(px(10.)).child(div().flex_1().text_size(px(18.)).font_weight(FontWeight::BOLD).child(title))
                    .when(!busy, |d| d.child(icon_button("close", '\u{e5cd}', "Close").on_click(cx.listener(|t, _, _, cx| t.close_modal(cx))))))
                .child(div().id("modal-body").overflow_y_scroll().px(px(22.)).pb(px(22.)).child(body)))
            .into_any_element())
    }

    fn setup_view(&mut self, s: &Setup, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let steps = [("Choose", Step::Pick), ("Firmware", Step::Firmware), ("Wi-Fi", Step::Wifi), ("Ready", Step::Done)];
        let mut bar = div().flex().gap(px(6.)).mb(px(8.));
        for (n, st) in steps { let on = s.step >= st; bar = bar.child(div().flex_1().flex().flex_col().gap(px(5.)).child(div().h(px(3.)).rounded(px(2.)).bg(rgb(if on { ACCENT } else { LINE }))).child(caption(n).when(on, |d| d.text_color(rgb(INK))))); }
        let p = |t: &str| div().text_size(px(14.)).line_height(px(20.)).child(t.to_string());
        let err = s.error.as_ref().map(|e| div().p(px(10.)).rounded(px(7.)).bg(rgb(0xfbeceb)).text_color(rgb(BAD)).text_size(px(13.)).line_height(px(18.)).child(e.clone()));
        let col = div().flex().flex_col().gap(px(12.)).child(bar);
        match s.step {
            Step::Pick => {
                let mut col = col.child(p("Plug the CrowPanel 5.79\" into this computer with a USB-C data cable, then choose it here."));
                if s.ports.is_empty() { col = col.child(caption("No USB serial device found yet. This list updates by itself. If the display is plugged in, try another cable: many only carry power.")); }
                for (i, q) in s.ports.iter().enumerate() {
                    let name = q.name.clone();
                    col = col.child(div().id(("port", i)).flex().items_center().gap(px(12.)).p(px(12.)).rounded(px(8.)).border_1().border_color(rgb(if q.likely { ACCENT } else { LINE })).bg(rgb(0xffffff)).cursor_pointer().hover(|s| s.bg(rgb(HOVER)))
                        .child(icon('\u{e1e0}', 20.)).child(div().flex_1().min_w(px(0.)).child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(q.name.clone())).child(caption(&q.detail)))
                        .on_click(cx.listener(move |t, _, _, cx| t.choose_port(name.clone(), cx))));
                }
                col.into_any_element()
            }
            Step::Firmware => {
                let port = s.port.clone().unwrap_or_default();
                let have = match &self.status { Status::Usb(i) => Some(i.version.clone()), _ => None };
                let mut col = col.child(caption(&port));
                if let Some((f, m)) = &s.progress {
                    return col.child(p(&format!("{m}  {:.0}%", f * 100.))).child(div().h(px(8.)).rounded(px(4.)).bg(rgb(LINE)).child(div().h_full().rounded(px(4.)).bg(rgb(ACCENT)).w(relative(f.clamp(0.02, 1.))))).child(caption("Keep the cable connected. This takes about a minute.")).into_any_element();
                }
                let flash = { let port = port.clone(); move |t: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| { if let Some(s) = t.setup() { s.error = None; s.progress = Some((0., "Connecting".into())); } t.link.send(Cmd::Flash(port.clone())); cx.notify(); } };
                let back = button("back", "Back", Look::Plain).on_click(cx.listener(|t, _, _, cx| { if let Some(s) = t.setup() { s.step = Step::Pick; s.error = None; } cx.notify() }));
                col = col.children(err);
                match have {
                    _ if s.checking.is_some() && have.is_none() => col.child(p("Checking what is on the display…")).child(div().flex().child(back)),
                    Some(v) => {
                        let current = v == flash::FIRMWARE_VERSION;
                        col.child(p(&if current { format!("Inkdeck firmware {v} is already installed.") } else { format!("Inkdeck firmware {v} is installed. This app comes with {}.", flash::FIRMWARE_VERSION) }))
                            .child(div().flex().gap(px(8.)).child(back).child(button("flash", if current { "Reinstall" } else { "Update" }, if current { Look::Plain } else { Look::Primary }).on_click(cx.listener(flash)))
                                .child(button("next", "Continue", if current { Look::Primary } else { Look::Plain }).on_click(cx.listener(|t, _, _, cx| t.enter_wifi(cx)))))
                    }
                    None => col.child(p("The display needs the Inkdeck firmware. It replaces what is on the board now, such as Elecrow's demo. The board is checked first, and nothing is written if it is not a CrowPanel-type ESP32-S3."))
                        .child(div().flex().gap(px(8.)).child(back).child(button("flash", "Install firmware", Look::Primary).on_click(cx.listener(flash)))),
                }.into_any_element()
            }
            Step::Wifi => {
                let mut col = col.child(p("Join the display to the same network as this computer. It only supports 2.4 GHz Wi-Fi."));
                match &s.nets {
                    None => col = col.child(caption("Looking for networks…")),
                    Some(n) => {
                        let mut l = div().id("nets").max_h(px(190.)).overflow_y_scroll().rounded(px(8.)).border_1().border_color(rgb(LINE)).bg(rgb(0xffffff));
                        for (i, w) in n.iter().enumerate() {
                            let (on, name) = (s.ssid.as_ref() == Some(&w.ssid), w.ssid.clone());
                            l = l.child(div().id(("net", i)).flex().items_center().gap(px(10.)).px(px(12.)).h(px(34.)).cursor_pointer().text_size(px(13.)).when(on, |d| d.bg(rgb(0xe3eafb))).when(!on, |d| d.hover(|s| s.bg(rgb(HOVER))))
                                .child(icon('\u{e63e}', 16.)).child(div().flex_1().truncate().child(w.ssid.clone())).when(!w.open, |d| d.child(icon('\u{e897}', 14.))).child(caption(match w.rssi { -60.. => "Strong", -75.. => "Fair", _ => "Weak" }))
                                .on_click(cx.listener(move |t, _, _, cx| { if let Some(s) = t.setup() { s.ssid = Some(name.clone()); s.error = None; } cx.notify() })));
                        }
                        if n.is_empty() { col = col.child(caption("No networks found. You can type the name below.")); } else { col = col.child(l); }
                    }
                }
                if s.ssid.is_none() { let f = self.field("wifi-name", None, "Network name", false, window, cx, |_, _, _, _| {}); col = col.child(f); }
                let f = self.field("wifi-pass", None, "Password", true, window, cx, |_, _, _, _| {});
                let label = if s.joining { "Joining…" } else { "Join network" };
                col.child(f).children(err).child(caption("The password is stored on the display, not on this computer."))
                    .child(div().flex().gap(px(8.)).child(button("rescan", "Scan again", Look::Plain).on_click(cx.listener(|t, _, _, cx| t.enter_wifi(cx)))).child(button("usb-only", "Use USB only", Look::Plain).on_click(cx.listener(|t, _, _, cx| t.usb_only(cx)))).child(div().flex_1())
                        .child(button("join", label, Look::Primary).when(s.joining, |b| b.opacity(0.6)).on_click(cx.listener(|t, _, _, cx| t.join(cx))))).into_any_element()
            }
            Step::Done => {
                let st = match &self.status { Status::Wifi(_) => "Connected over Wi-Fi. You can unplug the cable and power the display from anything.", Status::Usb(_) => "Connected over USB.", _ => "Connecting to the display…" };
                col.child(p(st)).child(p("Keep Inkdeck open while you want live data. The display keeps its last pages, and the dial still works, when this computer is off."))
                    .child(div().flex().gap(px(8.)).child(button("ident", "Flash the screen", Look::Plain).on_click(cx.listener(|t, _, _, _| t.link.send(Cmd::Identify))))
                        .child(button("to-settings", "Set city and Home Assistant", Look::Plain).on_click(cx.listener(|t, _, _, cx| { t.close_modal(cx); t.modal = Some(Modal::Settings(Default::default())); })))
                        .child(div().flex_1()).child(button("finish", "Start designing", Look::Primary).on_click(cx.listener(|t, _, _, cx| t.close_modal(cx))))).into_any_element()
            }
        }
    }

    fn choice<T: PartialEq + Copy + 'static>(&self, id: &'static str, opts: &[(&str, T)], cur: T, cx: &mut Context<Self>, f: impl Fn(&mut Self, T) + Copy + 'static) -> Div {
        let mut d = div().flex().gap(px(4.));
        for (i, (l, v)) in opts.iter().enumerate() {
            let (on, v) = (*v == cur, *v);
            d = d.child(div().id((id, i)).px(px(10.)).py(px(5.)).rounded(px(6.)).text_size(px(12.)).cursor_pointer().border_1().border_color(rgb(if on { INK } else { LINE })).bg(rgb(if on { INK } else { 0xffffff })).text_color(rgb(if on { 0xffffff } else { INK })).child(l.to_string())
                .on_click(cx.listener(move |t, _, _, cx| { f(t, v); let s = &t.project.settings; t.link.send(Cmd::Settings { full_every: s.full_every, flip: s.flip }); t.changed(cx) })));
        }
        d
    }
    fn find_city(&mut self, cx: &mut Context<Self>) {
        let q = self.typed("set:city", cx);
        if q.trim().is_empty() { return; }
        if let Some(Modal::Settings(p)) = &mut self.modal { p.place_note = "Searching…".into(); p.places.clear(); }
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { data::find_places(&q) }).await;
            let _ = this.update(cx, |t, cx| { if let Some(Modal::Settings(p)) = &mut t.modal { match r {
                Ok(v) => { p.place_note = if v.is_empty() { "No place with that name.".into() } else { String::new() }; p.places = v.into_iter().map(|p| (p.label, p.lat, p.lon)).collect(); }
                Err(e) => p.place_note = format!("Search failed: {e}"),
            } } cx.notify() });
        }).detach();
        cx.notify();
    }
    fn test_ha(&mut self, cx: &mut Context<Self>) {
        let (u, k) = (self.typed("set:ha-url", cx), self.typed("set:ha-token", cx));
        (self.project.settings.ha_url, self.project.settings.ha_token) = (u.trim().into(), k.trim().into());
        if let Some(Modal::Settings(p)) = &mut self.modal { p.ha_note = Some(("Connecting…".into(), false)); }
        self.changed(cx);
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { data::ha_states(&u, &k) }).await;
            let _ = this.update(cx, |t, cx| { if let Some(Modal::Settings(p)) = &mut t.modal { p.ha_note = Some(match r { Ok(m) => (format!("Connected. {} entities available.", m.len()), false), Err(e) => (format!("{e:#}"), true) }); } cx.notify() });
        }).detach();
    }

    fn settings_view(&mut self, p: &Prefs, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let s = self.project.settings.clone();
        let row = |l: &str, d: Div| div().flex().items_center().gap(px(12.)).child(div().w(px(150.)).flex_none().text_size(px(13.)).child(l.to_string())).child(d);
        let rule = || div().h(px(1.)).my(px(4.)).bg(rgb(LINE));
        let city = self.field("set:city", None, if s.city.is_empty() { "City name" } else { "Search for another city" }, false, window, cx, |t, _, done, cx| if done { t.find_city(cx) });
        let mut col = div().flex().flex_col().gap(px(10.)).child(heading("Weather"))
            .when(!s.city.is_empty(), |d| d.child(div().text_size(px(13.)).child(s.city.clone())))
            .child(div().flex().gap(px(8.)).child(div().flex_1().child(city)).child(button("find", "Search", Look::Plain).on_click(cx.listener(|t, _, _, cx| t.find_city(cx)))));
        if !p.place_note.is_empty() { col = col.child(caption(&p.place_note)); }
        for (i, (l, a, o)) in p.places.iter().cloned().enumerate() {
            col = col.child(div().id(("place", i)).px(px(10.)).py(px(6.)).rounded(px(6.)).bg(rgb(0xffffff)).border_1().border_color(rgb(LINE)).cursor_pointer().hover(|s| s.bg(rgb(HOVER))).text_size(px(13.)).child(l.clone())
                .on_click(cx.listener(move |t, _, _, cx| { let s = &mut t.project.settings; (s.city, s.lat, s.lon) = (l.clone(), Some(a), Some(o)); if let Some(Modal::Settings(p)) = &mut t.modal { p.places.clear(); } t.forget_fields("set:city"); t.changed(cx) })));
        }
        let units = self.choice("units", &[("°C, km/h", false), ("°F, mph", true)], s.imperial, cx, |t, v| t.project.settings.imperial = v);
        let pc_units = self.choice("pc-units", &[("°C", false), ("°F", true)], s.pc_fahrenheit, cx, |t, v| t.project.settings.pc_fahrenheit = v);
        let clock = self.choice("clock", &[("24-hour", true), ("12-hour", false)], s.clock24, cx, |t, v| t.project.settings.clock24 = v);
        let every = self.choice("every", &[("15 s", 15), ("30 s", 30), ("1 min", 60), ("5 min", 300), ("15 min", 900)], s.interval, cx, |t, v| t.project.settings.interval = v);
        let full = self.choice("full", &[("20", 20), ("40", 40), ("80", 80), ("200", 200)], s.full_every, cx, |t, v| t.project.settings.full_every = v);
        let flip = self.choice("flip", &[("Normal", false), ("Upside down", true)], s.flip, cx, |t, v| t.project.settings.flip = v);
        let url = self.field("set:ha-url", Some(&s.ha_url), "http://homeassistant.local:8123", false, window, cx, |_, _, _, _| {});
        let tok = self.field("set:ha-token", Some(&s.ha_token), "Long-lived access token", true, window, cx, |_, _, _, _| {});
        col.child(row("Units", units)).child(row("Clock", clock)).child(rule())
            .child(heading("Computer")).child(row("Temperatures", pc_units)).child(caption("For the Computer widgets' sensor readings. Weather uses the units above.")).child(rule())
            .child(heading("Home Assistant")).child(url).child(tok)
            .child(caption("Create the token in Home Assistant: your profile, Security, Long-lived access tokens. It is saved in your user folder on this computer and sent only to that address."))
            .child(div().flex().items_center().gap(px(10.)).child(button("ha", "Save and test", Look::Plain).on_click(cx.listener(|t, _, _, cx| t.test_ha(cx)))).children(p.ha_note.as_ref().map(|(m, bad)| div().flex_1().text_size(px(13.)).text_color(rgb(if *bad { BAD } else { INK })).child(m.clone()))))
            .child(rule()).child(heading("Display"))
            .child(row("Update data every", every)).child(caption("E-paper wears slightly with each refresh. One minute suits everyday use. Edits and new songs always appear right away."))
            .child(row("Full refresh after", full)).child(caption("Number of quick updates before a flashing refresh clears faint leftovers."))
            .child(row("Orientation", flip)).child(caption("Turn the display around if the charging port is in the way. The dial direction follows."))
            .child(rule()).child(heading("Power")).child(self.power_view(cx)).into_any_element()
    }
    fn power_view(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(asleep) = self.status.info().map(|i| i.asleep) else { return div().child(caption("Connect the display to hibernate it or turn it on.")) };
        let off = |b: Stateful<Div>, dim: bool| b.when(dim, |b| b.opacity(0.4).cursor_default());
        div().flex().flex_col().gap(px(8.))
            .child(div().flex().gap(px(8.))
                .child(off(button("hibernate", "Hibernate", Look::Plain), asleep).on_click(cx.listener(|t, _, _, cx| t.hibernate(true, cx))))
                .child(off(button("wake", "Turn on", if asleep { Look::Primary } else { Look::Plain }), !asleep).on_click(cx.listener(|t, _, _, cx| t.hibernate(false, cx)))))
            .child(caption(if asleep { "Hibernating. The screen is off and the display only listens for Turn on, or for any button on it." }
                else { "Switches the screen off and leaves the display waiting for a signal to turn back on, so it uses very little battery. Any button on the display wakes it too." }))
    }
    pub fn hibernate(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(asleep) = self.status.info().map(|i| i.asleep) else { return };
        if on == asleep { return; }
        self.link.send(if on { Cmd::Hibernate(sleep_screen().pack()) } else { Cmd::Wake });
        if !on { self.pusher.force(false); }      // bring the pages up to date
        cx.notify();
    }
}
