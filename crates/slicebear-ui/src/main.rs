//! SliceBear's native desktop entry point.
//!
//! The binary deliberately contains no slicing logic: it starts an eframe window and the
//! application state machine owns imports, packing and background jobs.

mod app;
mod branding;
mod gl_view;
mod inventory;
mod pages;
mod prefs;
mod preview;
mod product_link;
mod shipped;
mod theme;
mod transform;
mod views;

use std::ffi::OsString;
use std::path::PathBuf;

use eframe::egui;

/// What the command line asks the binary to do.
#[derive(Debug, PartialEq, Eq)]
enum Launch {
    /// Print the crate version and exit, without opening a window.
    Version,
    /// Open the window with these files.
    Window(Vec<PathBuf>),
}

/// `--version` and `-V` print the version. Every other argument is a file to open, so a
/// model whose name starts with a dash still loads.
fn parse_args(args: impl Iterator<Item = OsString>) -> Launch {
    let mut open_paths = Vec::new();
    for arg in args {
        if arg == "--version" || arg == "-V" {
            return Launch::Version;
        }
        open_paths.push(PathBuf::from(arg));
    }
    Launch::Window(open_paths)
}

fn main() -> eframe::Result<()> {
    let open_paths = match parse_args(std::env::args_os().skip(1)) {
        Launch::Version => {
            println!("slicebear-ui {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Launch::Window(open_paths) => open_paths,
    };
    // Enable native file drag-and-drop explicitly; some desktop backends default this off.
    // Forcing X11 needs the winit x11 module, which exists on Linux only, so the hook is
    // compiled there and every other platform keeps the default event loop.
    let options = eframe::NativeOptions {
        #[cfg(target_os = "linux")]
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
        depth_buffer: 24,
        multisampling: 4,
        ..Default::default()
    };
    eframe::run_native(
        "SliceBear",
        options,
        Box::new(move |cc| Ok(Box::new(app::SliceBearApp::new(cc, open_paths)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> impl Iterator<Item = OsString> {
        values
            .iter()
            .map(|value| OsString::from(*value))
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn version_flags_print_the_version() {
        assert_eq!(parse_args(args(&["--version"])), Launch::Version);
        assert_eq!(parse_args(args(&["-V"])), Launch::Version);
        assert_eq!(
            parse_args(args(&["model.stl", "--version"])),
            Launch::Version,
            "the flag wins wherever it sits"
        );
    }

    #[test]
    fn other_arguments_are_files_to_open() {
        assert_eq!(
            parse_args(args(&["a.stl", "b.3mf"])),
            Launch::Window(vec![PathBuf::from("a.stl"), PathBuf::from("b.3mf")])
        );
        assert_eq!(parse_args(args(&[])), Launch::Window(Vec::new()));
    }
}
