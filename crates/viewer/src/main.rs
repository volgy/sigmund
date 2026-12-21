#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod backend;
mod library;
mod render;
mod viewer;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    // Otherwise eframe replaces even the macOS bundle icon with its own.
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../design/icon.png"))
        .expect("invalid Sigmund app icon");
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_icon(icon)
            .with_inner_size([1380., 880.])
            .with_min_inner_size([860., 580.]),
        ..Default::default()
    };
    eframe::run_native(
        "Sigmund",
        options,
        Box::new(|cc| Ok(Box::new(viewer::Viewer::new(cc)))),
    )
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast;
    let Some(window) = web_sys::window() else {
        return;
    };
    let document = window.document().unwrap();
    let loading = document.get_element_by_id("loading").unwrap();
    let canvas = document
        .get_element_by_id("scope")
        .unwrap()
        .unchecked_into();
    wasm_bindgen_futures::spawn_local(async move {
        let runner = eframe::WebRunner::new();
        match runner
            .start(
                canvas,
                Default::default(),
                Box::new(|cc| Ok(Box::new(viewer::Viewer::new(cc)))),
            )
            .await
        {
            Ok(()) => loading.remove(),
            Err(e) => loading.set_text_content(Some(&format!("Cannot start Sigmund: {e:?}"))),
        }
    });
}
