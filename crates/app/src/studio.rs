use crate::{input::{InputEvent, TextInput}, modals::Modal, ui::*};
use gpui::{prelude::*, *};
use inkdeck_core::{H, MAX_SCENES, W, canvas::Canvas, data::{Engine, Job, Out}, device::{Cmd, Event, Link, Status}, model::{Project, Scene, Widget}, session::{Pusher, target}, snap::{Guide, Handle, Rect, snap_move, snap_resize}, widgets::{self, CATEGORIES, Cx, DEFS, Def, FRAME, Field, FieldKind}};
use std::{cell::Cell, collections::HashMap, rc::Rc, sync::Arc, time::{Duration, Instant}};

actions!(studio, [Undo, Redo, Duplicate, DeleteWidget, CopyWidget, PasteWidget, Deselect, NudgeLeft, NudgeRight, NudgeUp, NudgeDown, JumpLeft, JumpRight, JumpUp, JumpDown, Raise, Lower]);

pub fn bind(cx: &mut App) {
    let (s, c) = (Some("Studio"), Some("Board"));
    cx.bind_keys([
        KeyBinding::new(crate::key!("z"), Undo, s), KeyBinding::new(crate::key!("shift-z"), Redo, s), KeyBinding::new(crate::key!("y"), Redo, s), KeyBinding::new("escape", Deselect, s),
        KeyBinding::new(crate::key!("d"), Duplicate, c), KeyBinding::new(crate::key!("c"), CopyWidget, c), KeyBinding::new(crate::key!("v"), PasteWidget, c),
        KeyBinding::new("backspace", DeleteWidget, c), KeyBinding::new("delete", DeleteWidget, c),
        KeyBinding::new("left", NudgeLeft, c), KeyBinding::new("right", NudgeRight, c), KeyBinding::new("up", NudgeUp, c), KeyBinding::new("down", NudgeDown, c),
        KeyBinding::new("shift-left", JumpLeft, c), KeyBinding::new("shift-right", JumpRight, c), KeyBinding::new("shift-up", JumpUp, c), KeyBinding::new("shift-down", JumpDown, c),
        KeyBinding::new("]", Raise, c), KeyBinding::new("[", Lower, c),
    ]);
}

#[derive(Clone, Copy)]
enum Drag {
    New { def: &'static Def, start: Point<Pixels>, moved: bool },
    Move { id: u64, start: Point<Pixels>, rect: Rect, fresh: Option<&'static Def>, moved: bool },
    Resize { id: u64, start: Point<Pixels>, rect: Rect, handle: Handle, moved: bool },
}

pub struct Studio {
    pub project: Project,
    pub engine: Engine,
    pub link: Link,
    pub status: Status,
    pub modal: Option<Modal>,
    pub inputs: HashMap<String, Entity<TextInput>>,
    subs: HashMap<String, Subscription>,
    pub pusher: Pusher,
    scene: usize,
    on_display: usize,
    selected: Option<u64>,
    drag: Option<Drag>,
    guides: Vec<Guide>,
    snapping: bool,
    grid: bool,
    category: usize,
    undo: Vec<Vec<Scene>>,
    redo: Vec<Vec<Scene>>,
    last_tag: Option<(String, Instant)>,
    clipboard: Option<Widget>,
    board: Rc<Cell<Bounds<Pixels>>>,
    zoom: f32,
    pic: Option<(Arc<RenderImage>, u32)>,
    pic_stale: bool,
    cache: HashMap<u64, (Widget, Canvas)>,
    last_data: Instant,
    save_at: Option<Instant>,
    push_at: Option<Instant>,
    pub toast: Option<(String, bool, Instant)>,
    synced: bool,
    focus: FocusHandle,
}

impl Studio {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (project, warn) = Project::load();
        let engine = Engine::start();
        engine.want(&project);
        let link = Link::start();
        link.send(Cmd::Settings { full_every: project.settings.full_every, flip: project.settings.flip });
        link.send(Cmd::Target(target(&project.settings)));
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            if this.update_in(cx, |t, w, cx| t.tick(w, cx)).is_err() { break; }
        }).detach();
        cx.on_app_quit(|t: &mut Self, _| { let _ = t.project.save(); async {} }).detach();
        let first = !project.settings.setup_done;
        let mut s = Studio { project, engine, link, status: Status::Offline, modal: None, inputs: HashMap::new(), subs: HashMap::new(), pusher: Pusher::default(), scene: 0, on_display: 0, selected: None, drag: None,
            guides: vec![], snapping: true, grid: false, category: 0, undo: vec![], redo: vec![], last_tag: None, clipboard: None, board: Default::default(), zoom: 1.0, pic: None, pic_stale: true, cache: HashMap::new(),
            last_data: Instant::now(), save_at: None, push_at: None, toast: warn.map(|w| (w, true, Instant::now())), synced: false, focus };
        if first { s.open_setup(cx); }
        s
    }

    pub fn say(&mut self, m: impl Into<String>, bad: bool) { self.toast = Some((m.into(), bad, Instant::now())); }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut touched = false;
        while let Ok(e) = self.link.rx.try_recv() {
            touched = true;
            match e {
                Event::Status(s) => { if s.info().is_none() { self.synced = false; } self.status = s; self.setup_status(); }
                Event::Scene(i) => self.on_display = i,
                Event::Key(k) if k == "ok" => { self.engine.refresh_all(); self.pusher.force(true); }
                Event::Control { id, on } => self.pusher.control(&self.project, &self.engine, id, on),
                Event::Synced => self.synced = true,
                Event::Found { addr } => { self.project.settings.device_addr = addr; self.save_soon(); }
                Event::Error(m) => self.say(m, true),
                Event::Key(_) => {}
                e => self.setup_event(e, cx),
            }
        }
        if self.setup_tick() { touched = true; }
        if self.toast.as_ref().is_some_and(|t| t.2.elapsed() > Duration::from_secs(if t.1 { 9 } else { 4 })) { self.toast = None; touched = true; }
        if self.save_at.is_some_and(|t| t <= Instant::now()) {
            self.save_at = None;
            if let Err(e) = self.project.save() { self.say(format!("Could not save: {e}"), true); touched = true; }
        }
        if self.drag.is_none() {
            if self.push_at.is_some_and(|t| t <= Instant::now()) { self.push_at = None; self.pusher.force(false); }
            if self.push_at.is_none() && self.pusher.tick(&self.project, &self.engine, &self.link) { self.synced = false; }
            if self.last_data.elapsed() > Duration::from_secs(1) { self.last_data = Instant::now(); self.cache.clear(); self.pic_stale = true; touched = true; }
        }
        let _ = window;
        if touched { cx.notify(); }
    }

    // ---- editing -----------------------------------------------------------------------------
    pub fn save_soon(&mut self) { self.save_at = Some(Instant::now() + Duration::from_millis(500)); }
    /// Call after any change to scenes or settings.
    pub fn changed(&mut self, cx: &mut Context<Self>) {
        self.engine.want(&self.project);
        self.save_soon();
        self.push_at = Some(Instant::now() + Duration::from_millis(700));
        self.pic_stale = true;
        cx.notify();
    }
    /// Remember the current state for undo. Repeats of one `tag` in quick succession count as one step.
    fn checkpoint(&mut self, tag: &str) {
        let same = !tag.is_empty() && self.last_tag.as_ref().is_some_and(|(t, at)| t == tag && at.elapsed() < Duration::from_millis(1500));
        self.last_tag = Some((tag.into(), Instant::now()));
        if same { return; }
        self.undo.push(self.project.scenes.clone());
        if self.undo.len() > 200 { self.undo.remove(0); }
        self.redo.clear();
    }
    fn restore(&mut self, s: Vec<Scene>, cx: &mut Context<Self>) {
        self.project.scenes = s;
        self.last_tag = None;
        self.scene = self.scene.min(self.project.scenes.len() - 1);
        if self.current().is_none() { self.selected = None; }
        self.changed(cx);
    }
    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) { if self.drag.is_none() && let Some(s) = self.undo.pop() { self.redo.push(self.project.scenes.clone()); self.restore(s, cx); } }
    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) { if self.drag.is_none() && let Some(s) = self.redo.pop() { self.undo.push(self.project.scenes.clone()); self.restore(s, cx); } }

    fn widgets(&mut self) -> &mut Vec<Widget> { &mut self.project.scenes[self.scene].widgets }
    fn find(&self, id: u64) -> Option<&Widget> { self.project.scenes[self.scene].widgets.iter().find(|w| w.id == id) }
    fn current(&self) -> Option<&Widget> { self.find(self.selected?) }
    fn current_mut(&mut self) -> Option<&mut Widget> { let id = self.selected?; self.widgets().iter_mut().find(|w| w.id == id) }
    fn others(&self, id: u64) -> Vec<Rect> { self.project.scenes[self.scene].widgets.iter().filter(|w| w.id != id).map(rect_of).collect() }

    fn edit(&mut self, tag: &str, cx: &mut Context<Self>, f: impl FnOnce(&mut Widget)) {
        if self.current().is_none() { return; }
        self.checkpoint(tag);
        if let Some(w) = self.current_mut() {
            f(w);
            let m = widgets::def(&w.kind).map_or((8, 8), |d| d.min);
            w.w = w.w.clamp(m.0, W); w.h = w.h.clamp(m.1, H);
            w.x = w.x.clamp(0, W - w.w); w.y = w.y.clamp(0, H - w.h);
        }
        self.changed(cx);
    }
    fn select(&mut self, id: Option<u64>, cx: &mut Context<Self>) { if self.selected != id { self.selected = id; self.last_tag = None; } cx.notify(); }
    fn nudge(&mut self, dx: i32, dy: i32, cx: &mut Context<Self>) { if self.current().is_some_and(|w| !w.locked) { self.edit("nudge", cx, |w| { w.x += dx; w.y += dy; }) } }
    fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        if self.current().is_none_or(|w| w.locked) { return; }
        self.checkpoint("");
        self.widgets().retain(|w| w.id != id);
        self.selected = None;
        self.changed(cx);
    }
    fn paste(&mut self, w: Widget, cx: &mut Context<Self>) {
        self.checkpoint("");
        let mut n = self.project.make(&w.kind, 0, 0);
        let id = n.id;
        n = Widget { id, locked: false, ..w };
        n.x = (n.x + 16).min(W - n.w); n.y = (n.y + 16).min(H - n.h);
        self.widgets().push(n);
        self.selected = Some(id);
        self.changed(cx);
    }
    fn order(&mut self, top: bool, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        let Some(i) = self.widgets().iter().position(|w| w.id == id) else { return };
        self.checkpoint("");
        let w = self.widgets().remove(i);
        if top { self.widgets().push(w) } else { self.widgets().insert(0, w) }
        self.changed(cx);
    }
    /// First gap a new widget fits in, scanning like text; falls back to the middle.
    fn free_spot(&self, w: i32, h: i32) -> (i32, i32) {
        let o = self.others(0);
        for y in (8..=H - 8 - h).step_by(8) { for x in (8..=W - 8 - w).step_by(8) {
            if o.iter().all(|r| x >= r.r() + 8 || x + w + 8 <= r.x || y >= r.b() + 8 || y + h + 8 <= r.y) { return (x, y); }
        } }
        ((W - w) / 2, (H - h) / 2)
    }
    fn add(&mut self, d: &'static Def, cx: &mut Context<Self>) {
        self.checkpoint("");
        let (x, y) = self.free_spot(d.size.0, d.size.1);
        let w = self.project.make(d.kind, x, y);
        self.selected = Some(w.id);
        self.widgets().push(w);
        self.changed(cx);
    }

    fn go_scene(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.project.scenes.len() { return; }
        self.scene = i; self.selected = None; self.pic_stale = true; self.cache.clear();
        if self.status.info().is_some() && i != self.on_display { self.link.send(Cmd::Show(i)); self.on_display = i; }
        cx.notify();
    }
    fn add_scene(&mut self, copy: bool, cx: &mut Context<Self>) {
        if self.project.scenes.len() >= MAX_SCENES { return self.say(format!("The display holds up to {MAX_SCENES} scenes."), true); }
        self.checkpoint("");
        let mut s = Scene { name: format!("Scene {}", self.project.scenes.len() + 1), widgets: vec![] };
        if copy {
            let src = self.project.scenes[self.scene].clone();
            s.name = format!("{} copy", src.name);
            for w in src.widgets { let id = self.project.make(&w.kind, 0, 0).id; s.widgets.push(Widget { id, ..w }); }
        }
        let at = self.scene + 1;
        self.project.scenes.insert(at, s);
        self.scene = at; self.selected = None;
        self.changed(cx);
    }
    fn remove_scene(&mut self, cx: &mut Context<Self>) {
        if self.project.scenes.len() < 2 { return; }
        self.checkpoint("");
        let i = self.scene;
        let s = self.project.scenes.remove(i);
        self.scene = i.min(self.project.scenes.len() - 1); self.selected = None;
        self.say(format!("Deleted “{}”. Undo brings it back.", s.name), false);
        self.changed(cx);
    }
    fn move_scene(&mut self, d: i32, cx: &mut Context<Self>) {
        let j = self.scene as i32 + d;
        if j < 0 || j as usize >= self.project.scenes.len() { return; }
        self.checkpoint("");
        self.project.scenes.swap(self.scene, j as usize);
        self.scene = j as usize;
        self.changed(cx);
    }

    // ---- dragging ------------------------------------------------------------------------------
    fn to_panel(&self, p: Point<Pixels>) -> (i32, i32) {
        let b = self.board.get();
        ((f32::from(p.x - b.left()) / self.zoom).floor() as i32, (f32::from(p.y - b.top()) / self.zoom).floor() as i32)
    }
    fn handles(r: Rect) -> Vec<(Handle, i32, i32)> {
        let mut v = vec![];
        for (dx, dy) in [(-1, -1), (1, -1), (-1, 1), (1, 1), (0, -1), (0, 1), (-1, 0), (1, 0)] {
            if (dx == 0 && r.w < 40) || (dy == 0 && r.h < 40) { continue; }
            v.push((Handle { dx, dy }, r.x + r.w * (dx + 1) / 2, r.y + r.h * (dy + 1) / 2));
        }
        v
    }
    fn board_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.clone().focus(window, cx);
        let (x, y) = self.to_panel(e.position);
        if let Some(w) = self.current().filter(|w| !w.locked) {
            let (id, r, reach) = (w.id, rect_of(w), (8.0 / self.zoom) as i32);
            if let Some((h, ..)) = Self::handles(r).into_iter().find(|(_, hx, hy)| (hx - x).abs() <= reach && (hy - y).abs() <= reach) {
                self.drag = Some(Drag::Resize { id, start: e.position, rect: r, handle: h, moved: false });
                return;
            }
        }
        // Give thin things like dividers a few pixels of extra reach.
        let hit = |w: &&Widget| { let p = if w.h < 12 || w.w < 12 { 5 } else { 0 }; x >= w.x - p && x < w.x + w.w + p && y >= w.y - p && y < w.y + w.h + p };
        let found = self.project.scenes[self.scene].widgets.iter().rev().find(hit).map(|w| (w.id, rect_of(w), w.locked));
        self.select(found.map(|f| f.0), cx);
        if let Some((id, rect, false)) = found { self.drag = Some(Drag::Move { id, start: e.position, rect, fresh: None, moved: false }); }
    }
    fn mouse_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.drag else { return };
        if e.pressed_button != Some(MouseButton::Left) { return self.finish_drag(cx); }
        let snap = self.snapping && !e.modifiers.secondary(cx) && !e.modifiers.alt;
        let tol = (7.0 / self.zoom).round().max(3.0) as i32;
        let far = |s: Point<Pixels>| f32::from(e.position.x - s.x).abs() + f32::from(e.position.y - s.y).abs() > 3.0;
        let z = self.zoom;
        let delta = |s: Point<Pixels>| ((f32::from(e.position.x - s.x) / z).round() as i32, (f32::from(e.position.y - s.y) / z).round() as i32);
        let b = self.board.get();
        let slack = px(if matches!(d, Drag::Move { .. }) { 48. } else { 0. });
        let over = e.position.x > b.left() - slack && e.position.x < b.right() + slack && e.position.y > b.top() - slack && e.position.y < b.bottom() + slack;
        match d {
            Drag::New { def, start, moved } => {
                let moved = moved || far(start);
                self.drag = Some(Drag::New { def, start, moved });
                if moved && over {
                    self.checkpoint("");
                    let (x, y) = self.to_panel(e.position);
                    let w = self.project.make(def.kind, x - def.size.0 / 2, y - def.size.1 / 2);
                    let (id, rect) = (w.id, rect_of(&w));
                    self.widgets().push(w);
                    self.selected = Some(id);
                    self.drag = Some(Drag::Move { id, start: e.position, rect, fresh: Some(def), moved: true });
                    return self.mouse_move(e, window, cx);
                }
            }
            Drag::Move { id, start, rect, fresh, moved } => {
                if !moved && !far(start) { return; }
                if let (Some(def), false) = (fresh, over) {      // dragged a new widget back out
                    self.widgets().retain(|w| w.id != id);
                    self.undo.pop();
                    self.selected = None; self.guides.clear();
                    self.drag = Some(Drag::New { def, start, moved: true });
                    self.pic_stale = true;
                    return cx.notify();
                }
                if !moved { self.checkpoint(""); }
                self.drag = Some(Drag::Move { id, start, rect, fresh, moved: true });
                let (mut dx, mut dy) = delta(start);
                if e.modifiers.shift && fresh.is_none() { if dx.abs() > dy.abs() { dy = 0 } else { dx = 0 } }
                let (r, g) = snap_move(Rect { x: rect.x + dx, y: rect.y + dy, ..rect }, &self.others(id), tol, snap);
                self.guides = g;
                self.place(id, r);
            }
            Drag::Resize { id, start, rect, handle, moved } => {
                if !moved && !far(start) { return; }
                if !moved { self.checkpoint(""); }
                self.drag = Some(Drag::Resize { id, start, rect, handle, moved: true });
                let (dx, dy) = delta(start);
                let min = self.find(id).and_then(|w| widgets::def(&w.kind)).map_or((8, 8), |d| d.min);
                let (r, g) = snap_resize(rect, dx, dy, handle, min, &self.others(id), tol, snap);
                self.guides = g;
                self.place(id, r);
            }
        }
        cx.notify();
    }
    fn place(&mut self, id: u64, r: Rect) { if let Some(w) = self.widgets().iter_mut().find(|w| w.id == id) { (w.x, w.y, w.w, w.h) = (r.x, r.y, r.w, r.h); } self.pic_stale = true; }
    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.drag.take() else { return };
        self.guides.clear();
        match d {
            Drag::New { def, moved: false, .. } => self.add(def, cx),
            Drag::New { .. } => cx.notify(),
            Drag::Move { moved, .. } | Drag::Resize { moved, .. } => if moved { self.changed(cx) } else { cx.notify() },
        }
    }

    // ---- inputs ----------------------------------------------------------------------------------
    /// A text field kept alive between frames under `key`.
    pub fn field(&mut self, key: &str, value: Option<&str>, hint: &str, masked: bool, window: &mut Window, cx: &mut Context<Self>, on: impl Fn(&mut Self, String, bool, &mut Context<Self>) + 'static) -> Entity<TextInput> {
        if !self.inputs.contains_key(key) {
            let i = cx.new(|cx| TextInput::new(value.unwrap_or(""), hint, masked, window, cx));
            let s = cx.subscribe(&i, move |t, i, e, cx| { let v = i.read(cx).text(); on(t, v, matches!(e, InputEvent::Commit), cx) });
            self.inputs.insert(key.into(), i);
            self.subs.insert(key.into(), s);
        }
        let i = self.inputs[key].clone();
        if let Some(v) = value { i.update(cx, |i, cx| i.set(v, window, cx)); }
        i
    }
    pub fn typed(&self, key: &str, cx: &App) -> String { self.inputs.get(key).map(|i| i.read(cx).text()).unwrap_or_default() }
    pub fn forget_fields(&mut self, prefix: &str) { self.inputs.retain(|k, _| !k.starts_with(prefix)); self.subs.retain(|k, _| !k.starts_with(prefix)); }

    // ---- picture of the panel --------------------------------------------------------------------
    fn picture(&mut self, k: u32, window: &mut Window, cx: &mut Context<Self>) -> Arc<RenderImage> {
        if let Some((p, pk)) = &self.pic && *pk == k && !self.pic_stale { return p.clone(); }
        self.pic_stale = false;
        let mut c = Canvas::new(W, H);
        {
            let snap = self.engine.snap.read().unwrap();
            let wx = Cx { snap: &snap, set: &self.project.settings, now: chrono::Local::now() };
            for w in &self.project.scenes[self.scene].widgets {
                let hit = self.cache.get(&w.id).is_some_and(|(o, _)| o.w == w.w && o.h == w.h && o.kind == w.kind && o.props == w.props);
                if !hit { self.cache.insert(w.id, (w.clone(), widgets::render(w, &wx))); }
                c.blit(&self.cache[&w.id].1, w.x, w.y);
            }
        }
        let img = Arc::new(RenderImage::new(vec![image::Frame::new(c.bgra(k))]));
        if let Some((old, _)) = self.pic.replace((img.clone(), k)) { cx.drop_image(old, Some(window)); }
        img
    }

    // ---- view: left --------------------------------------------------------------------------------
    fn palette(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let search = self.field("search", None, "Search widgets", false, window, cx, |_, _, _, cx| cx.notify());
        let q = search.read(cx).text().to_lowercase();
        let mut list = div().id("palette-list").flex_1().min_h(px(0.)).overflow_y_scroll().px(px(10.)).pb(px(12.));
        let mut any = false;
        for (ci, cat) in CATEGORIES.iter().enumerate() {
            if q.is_empty() && self.category != 0 && self.category != ci + 1 { continue; }
            let ds: Vec<_> = DEFS.iter().filter(|d| d.category == *cat && (q.is_empty() || format!("{} {} {}", d.name, d.about, d.category).to_lowercase().contains(&q))).collect();
            if ds.is_empty() { continue; }
            any = true;
            list = list.child(heading(cat).px(px(6.)).pt(px(12.)).pb(px(4.)));
            for d in ds {
                list = list.child(div().id(d.kind).debug_selector(|| format!("palette-{}", d.kind)).flex().items_center().gap(px(10.)).px(px(6.)).h(px(32.)).rounded(px(6.)).cursor(CursorStyle::OpenHand).hover(|s| s.bg(rgb(HOVER))).text_size(px(13.))
                    .child(icon(d.icon, 18.)).child(d.name).tooltip(tip(d.about))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |t, e: &MouseDownEvent, w, cx| { t.focus.clone().focus(w, cx); t.drag = Some(Drag::New { def: d, start: e.position, moved: false }); cx.notify(); })));
            }
        }
        if !any { list = list.child(caption("No widget matches that search.").p(px(6.))); }
        let mut tabs = div().flex().flex_wrap().gap(px(4.)).px(px(12.)).pb(px(6.));
        for (i, c) in std::iter::once("All").chain(CATEGORIES.iter().copied()).enumerate() {
            let on = self.category == i;
            tabs = tabs.child(div().id(("cat", i)).px(px(8.)).py(px(3.)).rounded(px(5.)).text_size(px(12.)).cursor_pointer().font_weight(FontWeight::SEMIBOLD)
                .bg(if on { rgb(INK) } else { rgb(HOVER) }).text_color(if on { rgb(0xffffff) } else { rgb(INK) }).child(if c == "Home Assistant" { "Home" } else { c })
                .on_click(cx.listener(move |t, _, _, cx| { t.category = i; cx.notify() })));
        }
        div().w(px(236.)).flex_none().min_h(px(0.)).flex().flex_col().bg(rgb(PANEL)).border_r_1().border_color(rgb(LINE))
            .child(div().p(px(12.)).child(search)).child(tabs).child(list)
    }

    // ---- view: middle ------------------------------------------------------------------------------
    fn toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (dot, text) = match &self.status {
            Status::Offline => (BAD, if self.project.settings.setup_done { "Display not connected" } else { "No display set up" }.to_string()),
            Status::Connecting(s) => (0xb87a00, s.clone()),
            Status::Usb(i) | Status::Wifi(i) if i.asleep => (MUTED, "Display hibernating".into()),
            Status::Usb(i) if !i.display_ok => (BAD, "Connected, but the panel is not responding".into()),
            Status::Usb(_) => (GOOD, if self.synced { "On USB, up to date" } else { "On USB, updating" }.into()),
            Status::Wifi(i) => (GOOD, format!("On Wi-Fi ({} dBm), {}", i.rssi, if self.synced { "up to date" } else { "updating" })),
        };
        let old = self.status.info().is_some_and(|i| i.version != inkdeck_core::flash::FIRMWARE_VERSION);
        let ready = self.project.settings.setup_done && !old;
        let look = |on: bool| if on { Look::On } else { Look::Quiet };
        div().h(px(48.)).flex_none().flex().items_center().gap(px(4.)).px(px(14.)).bg(rgb(PANEL)).border_b_1().border_color(rgb(LINE))
            .child(icon_button("undo", '\u{e166}', "Undo").when(self.undo.is_empty(), |b| b.opacity(0.35)).on_click(cx.listener(|t, _, w, cx| t.undo(&Undo, w, cx))))
            .child(icon_button("redo", '\u{e15a}', "Redo").when(self.redo.is_empty(), |b| b.opacity(0.35)).on_click(cx.listener(|t, _, w, cx| t.redo(&Redo, w, cx))))
            .child(div().w(px(8.)))
            .child(button("snap", "Snap", look(self.snapping)).tooltip(tip("Snap to edges, centres, gaps and matching sizes. Hold Alt while dragging to turn it off for a moment.")).on_click(cx.listener(|t, _, _, cx| { t.snapping = !t.snapping; cx.notify() })))
            .child(button("grid", "Grid", look(self.grid)).tooltip(tip("Show an 8-pixel grid")).on_click(cx.listener(|t, _, _, cx| { t.grid = !t.grid; cx.notify() })))
            .child(div().flex_1())
            .child(div().flex().items_center().gap(px(7.)).mr(px(10.)).text_size(px(13.)).child(div().size(px(8.)).rounded_full().bg(rgb(dot))).child(text))
            .child(button("refresh", "Refresh display", Look::Plain).tooltip(tip("Redraw the whole panel to clear ghosting")).on_click(cx.listener(|t, _, _, cx| { t.engine.refresh_all(); t.pusher.force(true); cx.notify() })))
            .child(button("setup", if ready { "Display setup" } else if old { "Update display" } else { "Set up display" }, if ready { Look::Plain } else { Look::Primary }).on_click(cx.listener(|t, _, _, cx| t.open_setup(cx))))
            .child(icon_button("settings", '\u{e8b8}', "Settings").on_click(cx.listener(|t, _, _, cx| { t.modal = Some(Modal::Settings(Default::default())); cx.notify() })))
    }

    fn board(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // Pick a zoom where every panel pixel covers a whole number of screen pixels.
        let sf = window.scale_factor();
        let v = window.viewport_size();
        let (aw, ah) = (f32::from(v.width) - 236. - 276. - 66. - 24., f32::from(v.height) - 48. - 150.);
        let fit = (aw * sf / W as f32).min(ah * sf / H as f32).max(0.5);
        // ...unless that would waste a lot of the window.
        let k = if fit.floor() / fit > 0.8 { fit.floor() } else { fit };
        self.zoom = k / sf;
        let z = self.zoom;
        let pic = self.picture(k.ceil() as u32, window, cx);
        let cell = self.board.clone();
        let (pw, ph) = (px(W as f32 * z), px(H as f32 * z));
        let at = move |v: i32| px(v as f32 * z);

        let mut face = div().id("board").relative().w(pw).h(ph).flex_none().overflow_hidden().bg(rgb(0xecece4)).cursor(CursorStyle::Arrow)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::board_down))
            .child(img(pic).absolute().left_0().top_0().w(pw).h(ph))
            .child(canvas(move |b, _, _| cell.set(b), |_, _, _, _| {}).absolute().size_full());
        if self.grid {
            face = face.child(canvas(|_, _, _| {}, move |b, _, w, _| {
                let c = rgba(0x2458d638);
                for x in (8..W).step_by(8) { w.paint_quad(fill(Bounds::new(point(b.left() + at(x), b.top()), size(px(if x % 72 == 0 { 1. } else { 0.5 }), b.size.height)), c)); }
                for y in (8..H).step_by(8) { w.paint_quad(fill(Bounds::new(point(b.left(), b.top() + at(y)), size(b.size.width, px(if y % 72 == 0 { 1. } else { 0.5 }))), c)); }
            }).absolute().size_full());
        }
        let mut over = div().absolute().left_0().top_0().w(pw).h(ph);
        for g in &self.guides {
            let l = div().absolute().bg(rgb(GUIDE));
            over = over.child(if g.vertical { l.left(at(g.at) - px(0.5)).top(at(g.from)).w(px(1.)).h(at(g.to - g.from)) } else { l.top(at(g.at) - px(0.5)).left(at(g.from)).h(px(1.)).w(at(g.to - g.from)) });
        }
        if let Some(w) = self.current() {
            let r = rect_of(w);
            let col = if w.locked { MUTED } else { ACCENT };
            over = over.child(div().absolute().left(at(r.x) - px(1.)).top(at(r.y) - px(1.)).w(at(r.w) + px(2.)).h(at(r.h) + px(2.)).border(px(1.5)).border_color(rgb(col)));
            if !w.locked { for (h, x, y) in Self::handles(r) {
                let c = match (h.dx, h.dy) { (0, _) => CursorStyle::ResizeUpDown, (_, 0) => CursorStyle::ResizeLeftRight, (a, b) if a == b => CursorStyle::ResizeUpLeftDownRight, _ => CursorStyle::ResizeUpRightDownLeft };
                over = over.child(div().absolute().left(at(x) - px(4.5)).top(at(y) - px(4.5)).size(px(9.)).rounded(px(2.)).bg(rgb(0xffffff)).border(px(1.5)).border_color(rgb(ACCENT)).cursor(c));
            } }
            if matches!(self.drag, Some(Drag::Move { moved: true, .. } | Drag::Resize { moved: true, .. })) {
                let below = r.b() < H - 26;
                over = over.child(div().absolute().left(at(r.x)).top(if below { at(r.b()) + px(6.) } else { at(r.y) + px(6.) }).px(px(6.)).py(px(2.)).rounded(px(4.)).bg(rgb(ACCENT)).text_color(rgb(0xffffff)).text_size(px(11.)).child(format!("{}, {}   {} × {}", r.x, r.y, r.w, r.h)));
            }
        }
        if self.project.scenes[self.scene].widgets.is_empty() && self.drag.is_none() {
            over = over.child(div().size_full().flex().items_center().justify_center().text_size(px(15.)).text_color(rgb(MUTED)).child("Drag a widget here from the list"));
        }
        let n = self.project.scenes.len();
        let dial = |id: &'static str, c: char, h: &'static str| div().id(id).w(px(26.)).h(px(34.)).flex().items_center().justify_center().rounded(px(5.)).cursor_pointer().text_color(rgb(0xd8d8dc)).hover(|s| s.bg(rgb(0x47474d))).child(icon(c, 20.)).tooltip(tip(h));
        // The panel in its housing, dial on the right like the real thing.
        div().flex().items_center().gap(px(12.)).p(px(16.)).pr(px(12.)).rounded(px(14.)).bg(rgb(0x2b2b2f)).shadow_lg()
            .child(face.child(over))
            .child(div().flex().flex_col().rounded(px(7.)).bg(rgb(0x37373c))
                .child(dial("dial-up", '\u{e316}', "Dial up: previous scene").on_click(cx.listener(move |t, _, _, cx| t.go_scene((t.scene + n - 1) % n, cx))))
                .child(dial("dial-down", '\u{e313}', "Dial down: next scene").on_click(cx.listener(move |t, _, _, cx| t.go_scene((t.scene + 1) % n, cx)))))
    }

    fn scenes(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut row = div().id("scenes").flex().flex_wrap().items_center().justify_center().gap(px(6.)).max_w(px(1000.));
        let live = self.status.info().is_some();
        for (i, s) in self.project.scenes.iter().enumerate() {
            let on = i == self.scene;
            row = row.child(div().id(("scene", i)).flex().items_center().gap(px(7.)).h(px(32.)).px(px(12.)).rounded(px(7.)).cursor_pointer().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD)
                .bg(if on { rgb(0xffffff) } else { rgba(0xffffff55) }).border_1().border_color(rgb(if on { INK } else { LINE }))
                .when(live && i == self.on_display, |d| d.child(div().size(px(7.)).rounded_full().bg(rgb(GOOD))).tooltip(tip("Showing on the display now")))
                .child(if s.name.trim().is_empty() { format!("Scene {}", i + 1) } else { s.name.clone() })
                .on_click(cx.listener(move |t, _, _, cx| t.go_scene(i, cx))));
        }
        row.child(icon_button("scene-add", '\u{e145}', "Add a scene").on_click(cx.listener(|t, _, _, cx| t.add_scene(false, cx))))
    }

    // ---- view: right -------------------------------------------------------------------------------
    fn inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let body = match self.current().cloned() { Some(w) => self.widget_panel(w, window, cx).into_any_element(), None => self.scene_panel(window, cx).into_any_element() };
        div().id("inspector").w(px(276.)).flex_none().min_h(px(0.)).overflow_y_scroll().bg(rgb(PANEL)).border_l_1().border_color(rgb(LINE)).p(px(14.)).child(body)
    }
    fn scene_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let i = self.scene;
        let name = self.project.scenes[i].name.clone();
        self.forget_fields_except("w:", "");
        let f = self.field(&format!("scene:{i}"), Some(&name), "Name", false, window, cx, move |t, v, _, cx| { if t.scene == i && t.project.scenes[i].name != v { t.checkpoint("scene-name"); t.project.scenes[i].name = v; t.save_soon(); cx.notify(); } });
        let mut layers = div().flex().flex_col();
        for w in self.project.scenes[i].widgets.iter().rev() {
            let id = w.id;
            let (n, ic) = widgets::def(&w.kind).map_or(("Unknown widget", '?'), |d| (d.name, d.icon));
            layers = layers.child(div().id(("layer", id)).flex().items_center().gap(px(9.)).h(px(28.)).px(px(6.)).rounded(px(5.)).cursor_pointer().text_size(px(13.)).hover(|s| s.bg(rgb(HOVER))).child(icon(ic, 16.)).child(div().flex_1().child(n))
                .when(w.locked, |d| d.child(icon('\u{e897}', 14.))).on_click(cx.listener(move |t, _, w, cx| { t.focus.clone().focus(w, cx); t.select(Some(id), cx) })));
        }
        let many = self.project.scenes.len() > 1;
        div().flex().flex_col().gap(px(10.))
            .child(heading("Scene")).child(f)
            .child(div().flex().gap(px(2.))
                .child(icon_button("sc-left", '\u{e5cb}', "Move earlier").on_click(cx.listener(|t, _, _, cx| t.move_scene(-1, cx))))
                .child(icon_button("sc-right", '\u{e5cc}', "Move later").on_click(cx.listener(|t, _, _, cx| t.move_scene(1, cx))))
                .child(icon_button("sc-copy", '\u{e14d}', "Duplicate scene").on_click(cx.listener(|t, _, _, cx| t.add_scene(true, cx))))
                .when(many, |d| d.child(icon_button("sc-del", '\u{e872}', "Delete scene").on_click(cx.listener(|t, _, _, cx| t.remove_scene(cx))))))
            .child(caption(if self.switchable() { "Turn the dial to switch scenes. Press it to control this scene: turn to choose an item, Home for on, Exit for off, and press the dial again to finish." }
                else { "Turn the dial to switch scenes. Press Home for the first scene, Exit to clear ghosting, or the dial itself to fetch fresh data." }))
            .child(div().h(px(1.)).bg(rgb(LINE))).child(heading("Widgets, front to back")).child(layers)
    }
    /// Does this scene have anything the display's dial can control?
    fn switchable(&self) -> bool {
        let snap = self.engine.snap.read().unwrap();
        !widgets::controls(&self.project.scenes[self.scene..=self.scene], &Cx { snap: &snap, set: &self.project.settings, now: chrono::Local::now() }).is_empty()
    }
    /// Fields belong to one widget; drop those of others so ids never clash or pile up.
    fn forget_fields_except(&mut self, prefix: &str, keep: &str) {
        let gone = |k: &String| k.starts_with(prefix) && (keep.is_empty() || !k.starts_with(keep));
        self.inputs.retain(|k, _| !gone(k)); self.subs.retain(|k, _| !gone(k));
    }
    fn widget_panel(&mut self, w: Widget, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = w.id;
        self.forget_fields_except("w:", &format!("w:{id}:"));
        let d = widgets::def(&w.kind);
        let mut col = div().flex().flex_col().gap(px(10.))
            .child(div().flex().items_center().gap(px(8.)).child(icon(d.map_or('?', |d| d.icon), 20.)).child(div().text_size(px(15.)).font_weight(FontWeight::BOLD).child(d.map_or("Unknown widget", |d| d.name))))
            .children(d.map(|d| caption(d.about)));
        // Position and size
        let mut grid = div().flex().flex_wrap().gap(px(8.));
        for (k, label, v) in [("x", "X", w.x), ("y", "Y", w.y), ("w", "Width", w.w), ("h", "Height", w.h)] {
            let f = self.field(&format!("w:{id}:#{k}"), Some(&v.to_string()), "", false, window, cx, move |t, s, done, cx| {
                if !done || t.selected != Some(id) { return; }
                if let Ok(n) = s.trim().parse::<i32>() && t.current().is_some_and(|w| [w.x, w.y, w.w, w.h][["x", "y", "w", "h"].iter().position(|q| *q == k).unwrap()] != n) {
                    t.edit("", cx, move |w| match k { "x" => w.x = n, "y" => w.y = n, "w" => w.w = n, _ => w.h = n });
                }
            });
            grid = grid.child(div().w(px(118.)).flex().items_center().gap(px(6.)).child(caption(label).w(px(40.))).child(f));
        }
        col = col.child(grid);
        let al = |id: &'static str, c: char, h: &'static str, f: fn(&mut Widget)| icon_button(id, c, h).on_click(cx.listener(move |t, _, _, cx| if t.current().is_some_and(|w| !w.locked) { t.edit("", cx, f) }));
        col = col.child(div().flex().justify_between()
            .child(al("al", '\u{e00d}', "Align left", |w| w.x = 8)).child(al("ac", '\u{e00f}', "Centre across", |w| w.x = (W - w.w) / 2)).child(al("ar", '\u{e010}', "Align right", |w| w.x = W - w.w - 8))
            .child(al("at", '\u{e00c}', "Align top", |w| w.y = 8)).child(al("am", '\u{e011}', "Centre down", |w| w.y = (H - w.h) / 2)).child(al("ab", '\u{e015}', "Align bottom", |w| w.y = H - w.h - 8)));
        col = col.child(div().flex().justify_between()
            .child(icon_button("front", '\u{e883}', "Bring to front").on_click(cx.listener(|t, _, _, cx| t.order(true, cx)))).child(icon_button("back", '\u{e882}', "Send to back").on_click(cx.listener(|t, _, _, cx| t.order(false, cx))))
            .child(icon_button("lock", if w.locked { '\u{e897}' } else { '\u{e898}' }, if w.locked { "Unlock" } else { "Lock in place" }).on_click(cx.listener(|t, _, _, cx| t.edit("", cx, |w| w.locked = !w.locked))))
            .child(icon_button("dup", '\u{e14d}', "Duplicate").on_click(cx.listener(|t, _, _, cx| if let Some(w) = t.current().cloned() { t.paste(w, cx) })))
            .child(icon_button("del", '\u{e872}', "Delete").when(w.locked, |b| b.opacity(0.35)).on_click(cx.listener(|t, _, _, cx| t.delete(cx)))));
        col = col.child(div().h(px(1.)).bg(rgb(LINE)));
        if let Some(d) = d {
            for f in d.fields.iter().chain((!d.bare).then_some(&FRAME)) { col = col.child(self.prop_row(&w, d, f, window, cx)); }
            if d.category == "Weather" && self.project.settings.lat.is_none() || d.category == "Home Assistant" && self.project.settings.ha_token.is_empty() {
                col = col.child(button("open-settings", if d.category == "Weather" { "Set your city" } else { "Connect Home Assistant" }, Look::Primary).on_click(cx.listener(|t, _, _, cx| { t.modal = Some(Modal::Settings(Default::default())); cx.notify() })));
            }
        }
        col
    }
    fn prop_row(&mut self, w: &Widget, d: &'static Def, f: &'static Field, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (id, key) = (w.id, f.key);
        let val = w.props.get(key).cloned().unwrap_or_else(|| f.default.to_string());
        let row = div().flex().flex_col().gap(px(4.)).child(caption(f.label));
        let set = move |t: &mut Self, v: String, cx: &mut Context<Self>| {
            let old = t.current().map(|w| widgets::prop(d, &w.props, key).to_string());
            if t.selected == Some(id) && old.as_ref() != Some(&v) { t.edit(key, cx, |w| { w.props.insert(key.into(), v); }) }
        };
        match f.kind {
            FieldKind::Choice(o) => {
                let mut seg = div().flex().flex_wrap().gap(px(4.));
                for (i, c) in o.iter().enumerate() {
                    let on = *c == val;
                    seg = seg.child(div().id((key, i)).px(px(9.)).py(px(4.)).rounded(px(5.)).text_size(px(12.)).cursor_pointer().border_1().border_color(rgb(if on { INK } else { LINE })).bg(rgb(if on { INK } else { 0xffffff })).text_color(rgb(if on { 0xffffff } else { INK }))
                        .child(c[..1].to_uppercase() + &c[1..]).on_click(cx.listener(move |t, _, _, cx| set(t, c.to_string(), cx))));
                }
                row.child(seg).into_any_element()
            }
            FieldKind::File => {
                let name = std::path::Path::new(&val).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Nothing chosen".into());
                row.child(div().text_size(px(13.)).truncate().child(name)).child(button("pick", "Choose picture", Look::Plain).on_click(cx.listener(move |_, _, _, cx| {
                    let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
                    cx.spawn(async move |this, cx| if let Ok(Ok(Some(p))) = rx.await && let Some(p) = p.first() { let p = p.to_string_lossy().to_string(); let _ = this.update(cx, |t, cx| set(t, p, cx)); }).detach();
                }))).into_any_element()
            }
            FieldKind::Sensors => {
                // Every sensor this computer has, plus any chosen earlier that it no longer reports.
                let picked: Vec<String> = widgets::chosen(&val).into_iter().map(String::from).collect();
                let mut found = self.engine.snap.read().unwrap().sys.temps.clone();
                found.sort_by(|a, b| a.0.cmp(&b.0));
                found.dedup_by(|a, b| a.0 == b.0);
                let mut names: Vec<(String, Option<f32>)> = found.into_iter().map(|(n, v)| (n, Some(v))).collect();
                for p in &picked { if !names.iter().any(|n| &n.0 == p) { names.push((p.clone(), None)); } }
                let mut list = div().flex().flex_col().gap(px(1.));
                if names.is_empty() { list = list.child(caption("This computer reports no temperature sensors.")); }
                for (i, (name, v)) in names.into_iter().enumerate() {
                    let on = picked.contains(&name);
                    let reading = v.map_or("not found".into(), |c| self.project.settings.pc_temp(c));
                    let picked = picked.clone();
                    list = list.child(div().id(("sensor", i)).flex().items_center().gap(px(7.)).px(px(6.)).py(px(4.)).rounded(px(5.)).cursor_pointer().hover(|s| s.bg(rgb(HOVER)))
                        .child(icon(if on { '\u{e834}' } else { '\u{e835}' }, 18.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(13.)).truncate().child(name.clone()))
                        .child(caption(&reading))
                        .on_click(cx.listener(move |t, _, _, cx| {
                            let mut p = picked.clone();
                            match p.iter().position(|x| *x == name) { Some(k) => { p.remove(k); } None => p.push(name.clone()) }
                            set(t, p.join("\n"), cx)
                        })));
                }
                row.child(list).child(caption("Shown in the order you tick them.")).into_any_element()
            }
            FieldKind::Text | FieldKind::Live | FieldKind::Entity => {
                let live = f.kind == FieldKind::Live;
                let k = format!("w:{id}:{key}");
                let inp = self.field(&k, Some(&val), if f.kind == FieldKind::Entity { "sensor.living_room" } else { "" }, false, window, cx, move |t, v, done, cx| if live || done { set(t, v, cx) } else { cx.notify() });
                let focused = inp.read(cx).focus.is_focused(window);
                let mut row = row.child(inp.clone());
                if f.kind == FieldKind::Text && focused { row = row.child(caption("Press Enter to apply")); }
                // Offer matching entities from Home Assistant.
                let multi = key == "entities";
                if (f.kind == FieldKind::Entity || multi) && focused {
                    let typed = inp.read(cx).text();
                    let (head, q) = if multi { typed.rsplit_once(',').map(|(a, b)| (format!("{a}, "), b.trim().to_lowercase())).unwrap_or((String::new(), typed.trim().to_lowercase())) } else { (String::new(), typed.trim().to_lowercase()) };
                    let mut m: Vec<(String, String)> = match self.engine.snap.read().unwrap().out.get(&Job::Ha) { Some(Out::Ha(h)) => h.iter().filter(|(i, s)| i.contains(&q) || s.name.to_lowercase().contains(&q)).map(|(i, s)| (i.clone(), s.name.clone())).collect(), _ => vec![] };
                    m.sort();
                    for (n, (eid, name)) in m.into_iter().take(7).enumerate() {
                        let v = format!("{head}{eid}");
                        let inp = inp.clone();
                        row = row.child(div().id(("ent", n)).px(px(7.)).py(px(4.)).rounded(px(5.)).cursor_pointer().hover(|s| s.bg(rgb(HOVER))).child(div().text_size(px(13.)).truncate().child(name)).child(caption(&eid).truncate())
                            .on_mouse_down(MouseButton::Left, cx.listener(move |t, _, w, cx| { cx.stop_propagation(); t.focus.clone().focus(w, cx); let v = v.clone(); inp.update(cx, |i, cx| i.set(&v, w, cx)); set(t, v, cx) })));
                    }
                }
                row.into_any_element()
            }
        }
    }
}

fn rect_of(w: &Widget) -> Rect { Rect { x: w.x, y: w.y, w: w.w, h: w.h } }

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette(window, cx);
        let toolbar = self.toolbar(cx);
        let board = self.board(window, cx);
        let scenes = self.scenes(cx);
        let inspector = self.inspector(window, cx);
        let modal = self.render_modal(window, cx);
        let ghost = if let Some(Drag::New { def, moved: true, .. }) = self.drag { Some((def, window.mouse_position())) } else { None };
        let edge = |t: &mut Self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>| t.finish_drag(cx);
        div().key_context("Studio").size_full().relative().flex().flex_col().font_family("Inter").font_weight(FontWeight::MEDIUM).text_color(rgb(INK)).bg(rgb(DESK))
            .on_action(cx.listener(Self::undo)).on_action(cx.listener(Self::redo))
            .on_action(cx.listener(|t, _: &Deselect, w, cx| { if t.modal.is_some() { t.close_modal(cx) } else { t.focus.clone().focus(w, cx); t.select(None, cx) } }))
            .on_mouse_move(cx.listener(Self::mouse_move)).on_mouse_up(MouseButton::Left, cx.listener(edge)).on_mouse_up_out(MouseButton::Left, cx.listener(edge))
            .child(toolbar)
            .child(div().flex_1().min_h(px(0.)).w_full().flex().flex_row().items_stretch().child(palette)
                .child(div().id("desk").key_context("Board").track_focus(&self.focus).flex_1().min_w(px(0.)).min_h(px(0.)).flex().flex_col().items_center().justify_center().gap(px(22.)).overflow_hidden()
                    .on_action(cx.listener(|t, _: &Duplicate, _, cx| if let Some(w) = t.current().cloned() { t.paste(w, cx) }))
                    .on_action(cx.listener(|t, _: &CopyWidget, _, _| t.clipboard = t.current().cloned())).on_action(cx.listener(|t, _: &PasteWidget, _, cx| if let Some(w) = t.clipboard.clone() { t.paste(w, cx) }))
                    .on_action(cx.listener(|t, _: &DeleteWidget, _, cx| t.delete(cx)))
                    .on_action(cx.listener(|t, _: &NudgeLeft, _, cx| t.nudge(-1, 0, cx))).on_action(cx.listener(|t, _: &NudgeRight, _, cx| t.nudge(1, 0, cx))).on_action(cx.listener(|t, _: &NudgeUp, _, cx| t.nudge(0, -1, cx))).on_action(cx.listener(|t, _: &NudgeDown, _, cx| t.nudge(0, 1, cx)))
                    .on_action(cx.listener(|t, _: &JumpLeft, _, cx| t.nudge(-8, 0, cx))).on_action(cx.listener(|t, _: &JumpRight, _, cx| t.nudge(8, 0, cx))).on_action(cx.listener(|t, _: &JumpUp, _, cx| t.nudge(0, -8, cx))).on_action(cx.listener(|t, _: &JumpDown, _, cx| t.nudge(0, 8, cx)))
                    .on_action(cx.listener(|t, _: &Raise, _, cx| t.order(true, cx))).on_action(cx.listener(|t, _: &Lower, _, cx| t.order(false, cx)))
                    .child(board).child(scenes))
                .child(inspector))
            .children(ghost.map(|(d, p)| div().absolute().left(p.x + px(10.)).top(p.y + px(6.)).flex().items_center().gap(px(8.)).px(px(10.)).py(px(6.)).rounded(px(7.)).bg(rgb(INK)).text_color(rgb(0xffffff)).text_size(px(13.)).shadow_lg().child(icon(d.icon, 18.)).child(d.name)))
            .children(modal)
            .children(self.toast.as_ref().map(|(m, bad, _)| div().absolute().bottom(px(20.)).left_0().right_0().flex().justify_center().child(div().id("toast").max_w(px(560.)).px(px(14.)).py(px(9.)).rounded(px(8.)).bg(rgb(if *bad { BAD } else { INK })).text_color(rgb(0xffffff)).text_size(px(13.)).shadow_lg().child(m.clone())
                .on_click(cx.listener(|t, _, _, cx| { t.toast = None; cx.notify() })))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;     // not gpui's `test`, which the glob above also brings in

    fn open(cx: &mut TestAppContext) -> (Entity<Studio>, &mut VisualTestContext) {
        // Never touch the real layout: tests share one throwaway file that does not exist yet.
        let dir = std::env::temp_dir().join(format!("inkdeck-test-{}", std::process::id()));
        unsafe { std::env::set_var("INKDECK_CONFIG", dir.join("project.json")) };
        cx.update(|cx| { crate::input::bind(cx); bind(cx) });
        let (s, cx) = cx.add_window_view(Studio::new);
        cx.simulate_resize(size(px(1400.), px(860.)));
        s.update(cx, |s, cx| { s.modal = None; s.project.scenes = vec![Scene { name: "T".into(), widgets: vec![] }]; s.pic_stale = true; cx.notify() });
        cx.run_until_parked();
        (s, cx)
    }
    fn on_panel(s: &Entity<Studio>, cx: &mut VisualTestContext, x: i32, y: i32) -> Point<Pixels> {
        s.read_with(cx, |s, _| s.board.get().origin + point(px(x as f32 * s.zoom), px(y as f32 * s.zoom)))
    }
    fn drag(cx: &mut VisualTestContext, a: Point<Pixels>, b: Point<Pixels>, m: Modifiers) {
        cx.simulate_mouse_down(a, MouseButton::Left, m);
        for i in 1..=6 { let f = i as f32 / 6.; cx.simulate_mouse_move(point(a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f), MouseButton::Left, m); }
        cx.simulate_mouse_up(b, MouseButton::Left, m);
        cx.run_until_parked();
    }
    fn rects(s: &Entity<Studio>, cx: &mut VisualTestContext) -> Vec<(i32, i32, i32, i32)> { s.read_with(cx, |s, _| s.project.scenes[s.scene].widgets.iter().map(|w| (w.x, w.y, w.w, w.h)).collect()) }
    fn palette(cx: &mut VisualTestContext, k: &'static str) -> Point<Pixels> { cx.debug_bounds(k).expect("listed").center() }

    #[gpui::test]
    fn drag_from_list_snaps_then_undo_and_redo(cx: &mut TestAppContext) {
        let (s, cx) = open(cx);
        let from = palette(cx, "palette-clock");
        // Clock is 240x112; centre it 3 px off the 8 px margin.
        let to = on_panel(&s, cx, 131, 67);
        drag(cx, from, to, Modifiers::none());
        assert_eq!(rects(&s, cx), [(8, 8, 240, 112)]);
        s.update_in(cx, |s, w, cx| s.undo(&Undo, w, cx));
        assert!(rects(&s, cx).is_empty());
        s.update_in(cx, |s, w, cx| s.redo(&Redo, w, cx));
        assert_eq!(rects(&s, cx).len(), 1);
    }
    #[gpui::test]
    fn dropping_outside_adds_nothing_and_clicking_adds(cx: &mut TestAppContext) {
        let (s, cx) = open(cx);
        let from = palette(cx, "palette-clock");
        drag(cx, from, from + point(px(300.), px(10.)), Modifiers::none());
        assert!(rects(&s, cx).is_empty());
        // Over the panel and back out again also leaves nothing, not even an undo step.
        let mid = on_panel(&s, cx, 400, 130);
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        for p in [from + point(px(20.), px(0.)), mid, mid, from] { cx.simulate_mouse_move(p, MouseButton::Left, Modifiers::none()); }
        cx.simulate_mouse_up(from, MouseButton::Left, Modifiers::none());
        assert!(rects(&s, cx).is_empty() && s.read_with(cx, |s, _| s.undo.is_empty()));
        cx.simulate_click(from, Modifiers::none());
        cx.simulate_click(from, Modifiers::none());
        assert_eq!(rects(&s, cx), [(8, 8, 240, 112), (256, 8, 240, 112)]);
    }
    #[gpui::test]
    fn move_resize_and_keyboard(cx: &mut TestAppContext) {
        let (s, cx) = open(cx);
        s.update(cx, |s, cx| { s.add(widgets::def("clock").unwrap(), cx); s.add(widgets::def("cpu").unwrap(), cx); s.select(None, cx) });
        cx.run_until_parked();
        assert_eq!(rects(&s, cx), [(8, 8, 240, 112), (256, 8, 112, 120)]);
        // Second widget dropped near the first one's left edge lines up with it.
        let (a, b) = (on_panel(&s, cx, 300, 60), on_panel(&s, cx, 55, 190));
        drag(cx, a, b, Modifiers::none());
        assert_eq!(rects(&s, cx)[1].0, 8);
        // Alt ignores snapping.
        let (a, b) = (on_panel(&s, cx, 60, 200), on_panel(&s, cx, 63, 200));
        drag(cx, a, point(b.x + px(3.), b.y), Modifiers::alt());
        let r = rects(&s, cx)[1];
        assert!(r.0 > 8 && r.0 < 20, "{r:?}");
        // Bottom-right handle of the clock; width snaps to the panel centre line.
        s.update(cx, |s, cx| { let id = s.project.scenes[0].widgets[0].id; s.select(Some(id), cx) });
        cx.run_until_parked();
        let (a, b) = (on_panel(&s, cx, 248, 120), on_panel(&s, cx, 393, 100));
        drag(cx, a, b, Modifiers::none());
        assert_eq!((rects(&s, cx)[0].0, rects(&s, cx)[0].2), (8, 388));
        let x = rects(&s, cx)[0].0;
        cx.simulate_keystrokes("right shift-right");
        assert_eq!(rects(&s, cx)[0].0, x + 9);
        cx.simulate_keystrokes("backspace");
        assert_eq!(rects(&s, cx).len(), 1);
    }
    #[gpui::test]
    fn typing_edits_text_live_but_commands_wait_for_enter(cx: &mut TestAppContext) {
        let (s, cx) = open(cx);
        for (kind, key, live) in [("note", "text", true), ("command", "command", false)] {
            s.update(cx, |s, cx| s.add(widgets::def(kind).unwrap(), cx));
            cx.run_until_parked();
            let id = s.read_with(cx, |s, _| s.selected.unwrap());
            let f = s.read_with(cx, |s, _| s.inputs[&format!("w:{id}:{key}")].clone());
            f.update_in(cx, |f, w, cx| f.focus.clone().focus(w, cx));
            cx.run_until_parked();
            cx.simulate_keystrokes(crate::key!("a"));
            cx.simulate_input("uptime");
            let get = |cx: &mut VisualTestContext| s.read_with(cx, |s, _| s.current().unwrap().props.get(key).cloned());
            assert_eq!(get(cx), live.then(|| "uptime".to_string()), "{kind}");
            // Backspace edits the text and must not delete the widget.
            cx.simulate_keystrokes("backspace enter");
            assert_eq!(get(cx).as_deref(), Some("uptim"), "{kind}");
        }
    }
    #[gpui::test]
    fn scenes_can_be_added_copied_moved_and_removed(cx: &mut TestAppContext) {
        let (s, cx) = open(cx);
        s.update(cx, |s, cx| {
            s.add(widgets::def("clock").unwrap(), cx);
            s.add_scene(true, cx);
            assert_eq!((s.scene, s.project.scenes[1].widgets.len()), (1, 1));
            assert_ne!(s.project.scenes[0].widgets[0].id, s.project.scenes[1].widgets[0].id);
            s.move_scene(-1, cx);
            assert_eq!((s.scene, s.project.scenes[0].name.as_str()), (0, "T copy"));
            s.remove_scene(cx); s.remove_scene(cx);
            assert_eq!(s.project.scenes.len(), 1);
            for _ in 0..40 { s.add_scene(false, cx); }
            assert_eq!(s.project.scenes.len(), MAX_SCENES);
        });
        cx.run_until_parked();
    }
    #[gpui::test]
    fn every_widget_shows_its_inspector_and_every_dialog_opens(cx: &mut TestAppContext) {
        let (s, cx) = open(cx);
        for d in DEFS {
            s.update(cx, |s, cx| { s.project.scenes[0].widgets.clear(); s.add(d, cx) });
            cx.run_until_parked();
        }
        s.update(cx, |s, cx| { s.modal = Some(Modal::Settings(Default::default())); cx.notify() });
        cx.run_until_parked();
        s.update(cx, |s, cx| s.open_setup(cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        assert!(s.read_with(cx, |s, _| s.modal.is_none()));
    }
}
