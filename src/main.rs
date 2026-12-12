mod dsp;
mod engine;
mod recording;
mod ui;

use gpui_kit::*;
fn main() {
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("sigmund   ·   Psychoanalysis for signals.".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1380.), px(880.)),
                    cx,
                ))),
                window_min_size: Some(size(px(890.), px(610.))),
                ..Default::default()
            };
            let task = gpui_kit::open_window(options, cx, move |w, cx| {
                cx.new(|cx| ui::Scope::new(path, w, cx))
            });
            cx.spawn(async move |_| {
                task.await.expect("Cannot create sigmund window");
            })
            .detach();
            cx.activate(true);
        });
}

#[cfg(test)]
mod tests;
