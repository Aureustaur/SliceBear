//! Brand art built into the binary: the window icon and the side-panel logo.
//!
//! The PNG bytes are compiled in, so the application never needs an asset path at
//! runtime and a release copy of the binary keeps its icon and logo.

use std::sync::Arc;

use eframe::egui;

const ICON_PNG: &[u8] = include_bytes!("../../../assets/slicebear-icon.png");
const LOGO_PNG: &[u8] = include_bytes!("../../../assets/slicebear-logo.png");

/// Width divided by height of the embedded logo.
pub const LOGO_ASPECT: f32 = 1166.0 / 438.0;

fn decode(bytes: &[u8]) -> (egui::ColorImage, [usize; 2]) {
    let image = image::load_from_memory(bytes)
        .expect("the embedded PNG art must decode")
        .to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    (
        egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
        size,
    )
}

/// Icon shown by the desktop window manager for the main window.
pub fn window_icon() -> Arc<egui::IconData> {
    let (image, size) = decode(ICON_PNG);
    let rgba = image
        .pixels
        .iter()
        .flat_map(|pixel| pixel.to_array())
        .collect();
    Arc::new(egui::IconData {
        rgba,
        width: size[0] as u32,
        height: size[1] as u32,
    })
}

/// The SliceBear wordmark, ready to paint in the side panel.
pub fn load_logo(ctx: &egui::Context) -> egui::TextureHandle {
    let (image, _) = decode(LOGO_PNG);
    ctx.load_texture("slicebear-logo", image, egui::TextureOptions::LINEAR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_art_decodes_with_transparent_edges() {
        let icon = window_icon();
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);

        let (logo, size) = decode(LOGO_PNG);
        assert_eq!(size, [1166, 438]);
        assert!((size[0] as f32 / size[1] as f32 - LOGO_ASPECT).abs() < 0.01);
        assert_eq!(logo.pixels[0].a(), 0, "the logo canvas stays transparent");
    }
}
