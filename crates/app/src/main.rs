#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod input;
mod modals;
mod studio;
mod ui;

use gpui::{prelude::*, *};
use std::borrow::Cow;

actions!(inkdeck, [Quit, CloseWindow]);

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        cx.text_system().add_fonts(vec![
            Cow::Borrowed(include_bytes!("../../../assets/fonts/Inter-Medium.ttf")), Cow::Borrowed(include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf")),
            Cow::Borrowed(include_bytes!("../../../assets/fonts/Inter-Bold.ttf")), Cow::Borrowed(inkdeck_core::canvas::ICON_FONT),
        ]).expect("bundled fonts load");
        input::bind(cx);
        studio::bind(cx);
        cx.bind_keys([KeyBinding::new(crate::key!("q"), Quit, None), KeyBinding::new(crate::key!("w"), CloseWindow, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus(vec![
            Menu::new("Inkdeck").items([MenuItem::action("Quit Inkdeck", Quit)]),
            Menu::new("Edit").items([MenuItem::action("Undo", studio::Undo), MenuItem::action("Redo", studio::Redo), MenuItem::separator(), MenuItem::action("Duplicate", studio::Duplicate), MenuItem::action("Delete", studio::DeleteWidget)]),
        ]);
        cx.on_window_closed(|cx, _| if cx.windows().is_empty() { cx.quit() }).detach();
        let bounds = Bounds::centered(None, size(px(1440.), px(820.)), cx);
        cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), window_min_size: Some(size(px(980.), px(600.))),
                titlebar: Some(TitlebarOptions { title: Some("Inkdeck".into()), ..Default::default() }), app_id: Some("inkdeck".into()), ..Default::default() },
            |window, cx| cx.new(|cx| studio::Studio::new(window, cx)),
        ).detach_and_log_err(cx);
        cx.activate(true);
    });
}
