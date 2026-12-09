//! SliceBear's native desktop entry point.
//!
//! The binary deliberately contains no slicing logic: it starts an eframe window and the
//! application state machine owns imports, packing and background jobs.

mod app;
mod branding;
mod preview;
mod transform;

use std::path::PathBuf;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let open_paths: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    // Enable native file drag-and-drop explicitly; some desktop backends default this off.
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(|builder| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            builder.with_x11();
        })),
        viewport: egui::ViewportBuilder::default()
            .with_title("SliceBear")
            .with_app_id("slicebear")
            .with_icon(branding::window_icon())
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([900.0, 600.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "SliceBear",
        options,
        Box::new(move |cc| Ok(Box::new(app::SliceBearApp::new(cc, open_paths)))),
    )
}
