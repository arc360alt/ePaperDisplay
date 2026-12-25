//! Colours and small building blocks.
use gpui::{prelude::*, *};

pub const INK: u32 = 0x1d1d20;
pub const MUTED: u32 = 0x6d6d74;
pub const LINE: u32 = 0xd4d3ce;
pub const PANEL: u32 = 0xfafaf7;
pub const DESK: u32 = 0xe6e5e0;
pub const HOVER: u32 = 0xecebe6;
pub const ACCENT: u32 = 0x2458d6;
pub const GUIDE: u32 = 0xe5267e;
pub const BAD: u32 = 0xb3261e;
pub const GOOD: u32 = 0x237a45;

pub fn icon(c: char, s: f32) -> Div { div().font_family("Material Icons").text_size(px(s)).line_height(px(s)).w(px(s)).h(px(s)).flex_none().font_weight(FontWeight::NORMAL).child(c.to_string()) }

pub struct Tip(pub SharedString);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().px(px(8.)).py(px(4.)).rounded(px(5.)).bg(rgb(INK)).text_color(rgb(0xffffff)).text_size(px(12.)).font_family("Inter").child(self.0.clone())
    }
}
pub fn tip(s: &str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let s: SharedString = s.to_string().into();
    move |_, cx| cx.new(|_| Tip(s.clone())).into()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look { Primary, Plain, Quiet, On }
pub fn button(id: impl Into<ElementId>, label: &str, look: Look) -> Stateful<Div> {
    let b = div().id(id).flex().items_center().justify_center().gap(px(6.)).px(px(12.)).h(px(30.)).rounded(px(6.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).cursor_pointer().whitespace_nowrap().flex_none();
    let b = match look {
        Look::Primary => b.bg(rgb(ACCENT)).text_color(rgb(0xffffff)).hover(|s| s.bg(rgb(0x1b46ae))),
        Look::Plain => b.bg(rgb(0xffffff)).border_1().border_color(rgb(LINE)).text_color(rgb(INK)).hover(|s| s.bg(rgb(HOVER))),
        Look::On => b.bg(rgb(INK)).text_color(rgb(0xffffff)),
        Look::Quiet => b.text_color(rgb(INK)).hover(|s| s.bg(rgb(HOVER))),
    };
    if label.is_empty() { b.px(px(0.)).w(px(30.)) } else { b.child(label.to_string()) }
}
pub fn icon_button(id: impl Into<ElementId>, c: char, hint: &str) -> Stateful<Div> { button(id, "", Look::Quiet).child(icon(c, 18.)).tooltip(tip(hint)) }
pub fn caption(s: &str) -> Div { div().text_size(px(12.)).text_color(rgb(MUTED)).child(s.to_string()) }
pub fn heading(s: &str) -> Div { div().text_size(px(13.)).font_weight(FontWeight::BOLD).child(s.to_string()) }
/// Shortcut on the platform's main modifier: Command on macOS, Control elsewhere.
#[cfg(target_os = "macos")]
#[macro_export]
macro_rules! key { ($k:literal) => { concat!("cmd-", $k) } }
#[cfg(not(target_os = "macos"))]
#[macro_export]
macro_rules! key { ($k:literal) => { concat!("ctrl-", $k) } }
