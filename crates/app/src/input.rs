//! Single-line text field, adapted from GPUI's `input` example (Apache-2.0).
use gpui::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

actions!(text_input, [Backspace, Delete, Left, Right, SelectLeft, SelectRight, SelectAll, Home, End, SelectHome, SelectEnd, Paste, Cut, Copy, Enter]);

pub fn bind(cx: &mut App) {
    let c = Some("TextInput");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c), KeyBinding::new("delete", Delete, c), KeyBinding::new("left", Left, c), KeyBinding::new("right", Right, c),
        KeyBinding::new("shift-left", SelectLeft, c), KeyBinding::new("shift-right", SelectRight, c), KeyBinding::new(crate::key!("a"), SelectAll, c),
        KeyBinding::new(crate::key!("v"), Paste, c), KeyBinding::new(crate::key!("c"), Copy, c), KeyBinding::new(crate::key!("x"), Cut, c),
        KeyBinding::new("home", Home, c), KeyBinding::new("end", End, c), KeyBinding::new("shift-home", SelectHome, c), KeyBinding::new("shift-end", SelectEnd, c),
        KeyBinding::new("enter", Enter, c),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([KeyBinding::new("cmd-left", Home, c), KeyBinding::new("cmd-right", End, c), KeyBinding::new("cmd-shift-left", SelectHome, c), KeyBinding::new("cmd-shift-right", SelectEnd, c)]);
}

pub enum InputEvent { Change, Commit }

pub struct TextInput {
    pub focus: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    masked: bool,
    committed: SharedString,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    layout: Option<ShapedLine>,
    bounds: Option<Bounds<Pixels>>,
    scroll: Pixels,
    selecting: bool,
    _blur: Subscription,
}
impl EventEmitter<InputEvent> for TextInput {}

const DOT: &str = "•";

impl TextInput {
    pub fn new(text: &str, placeholder: &str, masked: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        let blur = cx.on_blur(&focus, window, |t: &mut Self, _, cx| t.commit(cx));
        let content: SharedString = text.to_string().into();
        Self { focus, committed: content.clone(), selected: content.len()..content.len(), content, placeholder: placeholder.to_string().into(), masked,
            reversed: false, marked: None, layout: None, bounds: None, scroll: px(0.), selecting: false, _blur: blur }
    }
    pub fn text(&self) -> String { self.content.to_string() }
    /// Replace the text from outside, unless the user is typing in it.
    pub fn set(&mut self, s: &str, window: &Window, cx: &mut Context<Self>) {
        if self.content.as_ref() == s || self.focus.is_focused(window) { return; }
        self.content = s.to_string().into();
        self.committed = self.content.clone();
        self.selected = s.len()..s.len();
        self.marked = None;
        cx.notify();
    }
    fn commit(&mut self, cx: &mut Context<Self>) {
        if self.committed != self.content { self.committed = self.content.clone(); cx.emit(InputEvent::Commit); }
    }
    fn enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) { self.committed = self.content.clone(); cx.emit(InputEvent::Commit); }

    // When masked, the shaped line holds one bullet per character, so offsets must be translated.
    fn shown(&self, i: usize) -> usize { if self.masked { self.content[..i].chars().count() * DOT.len() } else { i } }
    fn real(&self, i: usize) -> usize { if self.masked { self.content.char_indices().nth(i / DOT.len()).map_or(self.content.len(), |c| c.0) } else { i.min(self.content.len()) } }

    fn cursor(&self) -> usize { if self.reversed { self.selected.start } else { self.selected.end } }
    fn go(&mut self, i: usize, w: &Window, cx: &mut Context<Self>) { self.selected = i..i; self.reversed = false; w.notify_text_selection_changed(&self.focus); cx.notify(); }
    fn extend(&mut self, i: usize, w: &Window, cx: &mut Context<Self>) {
        if self.reversed { self.selected.start = i } else { self.selected.end = i }
        if self.selected.end < self.selected.start { self.reversed = !self.reversed; self.selected = self.selected.end..self.selected.start; }
        w.notify_text_selection_changed(&self.focus);
        cx.notify();
    }
    fn prev(&self, i: usize) -> usize { self.content.grapheme_indices(true).rev().find_map(|(x, _)| (x < i).then_some(x)).unwrap_or(0) }
    fn next(&self, i: usize) -> usize { self.content.grapheme_indices(true).find_map(|(x, _)| (x > i).then_some(x)).unwrap_or(self.content.len()) }

    fn left(&mut self, _: &Left, w: &mut Window, cx: &mut Context<Self>) { let i = if self.selected.is_empty() { self.prev(self.cursor()) } else { self.selected.start }; self.go(i, w, cx) }
    fn right(&mut self, _: &Right, w: &mut Window, cx: &mut Context<Self>) { let i = if self.selected.is_empty() { self.next(self.cursor()) } else { self.selected.end }; self.go(i, w, cx) }
    fn select_left(&mut self, _: &SelectLeft, w: &mut Window, cx: &mut Context<Self>) { self.extend(self.prev(self.cursor()), w, cx) }
    fn select_right(&mut self, _: &SelectRight, w: &mut Window, cx: &mut Context<Self>) { self.extend(self.next(self.cursor()), w, cx) }
    fn select_all(&mut self, _: &SelectAll, w: &mut Window, cx: &mut Context<Self>) { self.go(0, w, cx); self.extend(self.content.len(), w, cx) }
    fn home(&mut self, _: &Home, w: &mut Window, cx: &mut Context<Self>) { self.go(0, w, cx) }
    fn end(&mut self, _: &End, w: &mut Window, cx: &mut Context<Self>) { self.go(self.content.len(), w, cx) }
    fn select_home(&mut self, _: &SelectHome, w: &mut Window, cx: &mut Context<Self>) { self.extend(0, w, cx) }
    fn select_end(&mut self, _: &SelectEnd, w: &mut Window, cx: &mut Context<Self>) { self.extend(self.content.len(), w, cx) }
    fn backspace(&mut self, _: &Backspace, w: &mut Window, cx: &mut Context<Self>) { if self.selected.is_empty() { self.extend(self.prev(self.cursor()), w, cx) } self.replace_text_in_range(None, "", w, cx) }
    fn delete(&mut self, _: &Delete, w: &mut Window, cx: &mut Context<Self>) { if self.selected.is_empty() { self.extend(self.next(self.cursor()), w, cx) } self.replace_text_in_range(None, "", w, cx) }
    fn paste(&mut self, _: &Paste, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = cx.read_from_clipboard().and_then(|i| i.text()) { self.replace_text_in_range(None, t.trim_end_matches('\n').replace('\n', " ").as_str(), w, cx) }
    }
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() && !self.masked { cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected.clone()].to_string())) }
    }
    fn cut(&mut self, _: &Cut, w: &mut Window, cx: &mut Context<Self>) { if !self.selected.is_empty() && !self.masked { self.copy(&Copy, w, cx); self.replace_text_in_range(None, "", w, cx) } }

    fn index_at(&self, p: Point<Pixels>) -> usize {
        let (Some(b), Some(l)) = (&self.bounds, &self.layout) else { return 0 };
        if self.content.is_empty() { return 0; }
        self.real(l.closest_index_for_x(p.x - b.left() + self.scroll))
    }
    fn down(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.selecting = true;
        self.focus.clone().focus(w, cx);
        if e.click_count == 2 { return self.select_all(&SelectAll, w, cx); }
        let i = self.index_at(e.position);
        if e.modifiers.shift { self.extend(i, w, cx) } else { self.go(i, w, cx) }
    }
    fn up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) { self.selecting = false; }
    fn drag(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) { if self.selecting && e.pressed_button.is_some() { let i = self.index_at(e.position); self.extend(i, w, cx) } }

    fn from16(&self, o: usize) -> usize { let (mut a, mut b) = (0, 0); for c in self.content.chars() { if b >= o { break; } b += c.len_utf16(); a += c.len_utf8(); } a }
    fn to16(&self, o: usize) -> usize { let (mut a, mut b) = (0, 0); for c in self.content.chars() { if a >= o { break; } a += c.len_utf8(); b += c.len_utf16(); } b }
    fn r16(&self, r: &Range<usize>) -> Range<usize> { self.to16(r.start)..self.to16(r.end) }
    fn r8(&self, r: &Range<usize>) -> Range<usize> { self.from16(r.start)..self.from16(r.end) }
    fn splice(&mut self, r16: Option<Range<usize>>, new: &str) -> usize {
        let r = r16.as_ref().map(|r| self.r8(r)).or(self.marked.clone()).unwrap_or(self.selected.clone());
        self.content = (self.content[..r.start].to_owned() + new + &self.content[r.end..]).into();
        r.start
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(&mut self, r: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let r = self.r8(&r); actual.replace(self.r16(&r)); Some(self.content[r].to_string())
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> { Some(UTF16Selection { range: self.r16(&self.selected), reversed: self.reversed }) }
    fn set_selected_text_range(&mut self, r: Range<usize>, w: &mut Window, cx: &mut Context<Self>) { self.selected = self.r8(&r); self.reversed = false; w.notify_text_selection_changed(&self.focus); cx.notify(); }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> { Some(self.content.encode_utf16().count()) }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> { self.marked.as_ref().map(|r| self.r16(r)) }
    fn unmark_text(&mut self, w: &mut Window, cx: &mut Context<Self>) { self.marked = None; w.notify_text_input_changed(&self.focus); cx.notify(); }
    fn replace_text_in_range(&mut self, r: Option<Range<usize>>, new: &str, w: &mut Window, cx: &mut Context<Self>) {
        let s = self.splice(r, new);
        self.selected = s + new.len()..s + new.len();
        self.reversed = false; self.marked = None;
        w.notify_text_input_changed(&self.focus);
        cx.emit(InputEvent::Change);
        cx.notify();
    }
    fn replace_and_mark_text_in_range(&mut self, r: Option<Range<usize>>, new: &str, sel: Option<Range<usize>>, w: &mut Window, cx: &mut Context<Self>) {
        let s = self.splice(r, new);
        self.marked = (!new.is_empty()).then(|| s..s + new.len());
        let (base, len) = (self.to16(s), new.encode_utf16().count());
        self.selected = sel.map(|q| self.r8(&(base + q.start.min(len)..base + q.end.min(len)))).unwrap_or(s + new.len()..s + new.len());
        self.reversed = false;
        w.notify_text_input_changed(&self.focus);
        cx.emit(InputEvent::Change);
        cx.notify();
    }
    fn bounds_for_range(&mut self, r: Range<usize>, b: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let l = self.layout.as_ref()?;
        let r = self.r8(&r);
        let x = |i| b.left() + l.x_for_index(self.shown(i)) - self.scroll;
        Some(Bounds::from_corners(point(x(r.start), b.top()), point(x(r.end), b.bottom())))
    }
    fn selection_bounds_for_range(&mut self, r: Range<usize>, b: Bounds<Pixels>, w: &mut Window, cx: &mut Context<Self>) -> Vec<Bounds<Pixels>> { self.bounds_for_range(r, b, w, cx).into_iter().collect() }
    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> { Some(self.to16(self.index_at(p))) }
}

struct Line { input: Entity<TextInput> }
struct Prepared { line: ShapedLine, cursor: Option<PaintQuad>, selection: Option<PaintQuad>, scroll: Pixels }
impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = Prepared;
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, w: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut s = Style::default();
        s.size.width = relative(1.).into();
        s.size.height = w.line_height().into();
        (w.request_layout(s, [], cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, b: Bounds<Pixels>, _: &mut (), w: &mut Window, cx: &mut App) -> Prepared {
        let i = self.input.read(cx);
        let style = w.text_style();
        let (text, color): (SharedString, Hsla) = if i.content.is_empty() { (i.placeholder.clone(), style.color.opacity(0.38)) }
            else if i.masked { (DOT.repeat(i.content.chars().count()).into(), style.color) } else { (i.content.clone(), style.color) };
        let run = TextRun { len: text.len(), font: style.font(), color, background_color: None, underline: None, strikethrough: None };
        let line = w.text_system().shape_line(text, style.font_size.to_pixels(w.rem_size()), &[run], None);
        let cur = line.x_for_index(i.shown(i.cursor()));
        // Keep the caret in view.
        let mut scroll = i.scroll;
        let room = b.size.width - px(3.);
        if i.content.is_empty() || line.width < room { scroll = px(0.) } else if cur - scroll > room { scroll = cur - room } else if cur < scroll { scroll = cur }
        let x = |k: usize| b.left() + line.x_for_index(i.shown(k)) - scroll;
        let (selection, cursor) = if i.selected.is_empty() { (None, Some(fill(Bounds::new(point(b.left() + cur - scroll, b.top()), size(px(1.5), b.size.height)), rgb(crate::ui::ACCENT)))) }
            else { (Some(fill(Bounds::from_corners(point(x(i.selected.start), b.top()), point(x(i.selected.end), b.bottom())), rgba((crate::ui::ACCENT << 8) | 0x40))), None) };
        Prepared { line, cursor, selection, scroll }
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, b: Bounds<Pixels>, _: &mut (), p: &mut Prepared, w: &mut Window, cx: &mut App) {
        let focus = self.input.read(cx).focus.clone();
        w.handle_input(&focus, ElementInputHandler::new(b, self.input.clone()), cx);
        w.with_content_mask(Some(ContentMask { bounds: b, ..Default::default() }), |w| {
            if focus.is_focused(w) && let Some(s) = p.selection.take() { w.paint_quad(s) }
            let _ = p.line.paint(point(b.left() - p.scroll, b.top()), w.line_height(), TextAlign::Left, None, w, cx);
            if focus.is_focused(w) && let Some(c) = p.cursor.take() { w.paint_quad(c) }
        });
        let (l, s) = (p.line.clone(), p.scroll);
        self.input.update(cx, |i, _| { i.layout = Some(l); i.bounds = Some(b); i.scroll = s; });
    }
}

impl Focusable for TextInput { fn focus_handle(&self, _: &App) -> FocusHandle { self.focus.clone() } }
impl Render for TextInput {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.focus.is_focused(w);
        div().key_context("TextInput").track_focus(&self.focus).cursor(CursorStyle::IBeam).w_full()
            .on_action(cx.listener(Self::backspace)).on_action(cx.listener(Self::delete)).on_action(cx.listener(Self::left)).on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left)).on_action(cx.listener(Self::select_right)).on_action(cx.listener(Self::select_all)).on_action(cx.listener(Self::home)).on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home)).on_action(cx.listener(Self::select_end)).on_action(cx.listener(Self::paste)).on_action(cx.listener(Self::cut)).on_action(cx.listener(Self::copy)).on_action(cx.listener(Self::enter))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down)).on_mouse_up(MouseButton::Left, cx.listener(Self::up)).on_mouse_up_out(MouseButton::Left, cx.listener(Self::up)).on_mouse_move(cx.listener(Self::drag))
            .px(px(9.)).py(px(6.)).rounded(px(6.)).border_1().border_color(rgb(if on { crate::ui::ACCENT } else { crate::ui::LINE })).bg(rgb(0xffffff))
            .text_size(px(13.)).line_height(px(18.)).text_color(rgb(crate::ui::INK)).overflow_hidden()
            .child(Line { input: cx.entity() })
    }
}
