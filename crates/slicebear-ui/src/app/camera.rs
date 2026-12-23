//! Extracted camera helpers for `SliceBearApp`.

use super::*;

impl SliceBearApp {
    pub(super) fn bed_center_extent(bed: BedShape) -> ([f32; 2], f32) {
        match bed {
            BedShape::Box {
                width_mm,
                height_mm,
            } => (
                [width_mm as f32 * 0.5, height_mm as f32 * 0.5],
                width_mm.max(height_mm) as f32,
            ),
            BedShape::Delta { radius_mm } => ([0.0, 0.0], 2.0 * radius_mm as f32),
        }
    }

    /// Depth plane used to choose the orbit target. The target should sit near the
    /// middle of what the user sees, not always on the bed.
    pub(super) fn orbit_reference_z(&self) -> f32 {
        if self.show_layers {
            if let Some(preview) = &self.preview {
                if let Some(layer) = preview.layers.last() {
                    return layer.z as f32 * 0.5;
                }
            }
        }
        let mut bounds: Option<([f64; 3], [f64; 3])> = None;
        for part in &self.packed {
            let (min, max) = part.mesh.bounds();
            bounds = Some(match bounds {
                None => (min, max),
                Some((low, high)) => (
                    [low[0].min(min[0]), low[1].min(min[1]), low[2].min(min[2])],
                    [
                        high[0].max(max[0]),
                        high[1].max(max[1]),
                        high[2].max(max[2]),
                    ],
                ),
            });
        }
        bounds
            .map(|(min, max)| ((min[2] + max[2]) * 0.5) as f32)
            .unwrap_or(0.0)
    }

    /// The world point on the screen-centre ray nearest the middle of the scene.
    /// Keeping this point fixed turns a screen pan into an orbit target.
    pub(super) fn orbit_point(&self, bed: BedShape, rect: egui::Rect) -> Option<[f32; 3]> {
        let (center, extent) = Self::bed_center_extent(bed);
        let scale = (rect.width().min(rect.height()) * 0.68 / extent.max(1.0)) * self.view_zoom;
        orbit_focus_from_pan(
            self.view_pan,
            center,
            self.orbit_reference_z(),
            self.view_yaw,
            self.view_pitch,
            scale,
        )
    }

    /// Replace the screen pan with the offset that keeps `focus` at the canvas centre.
    pub(super) fn pin_orbit_focus(&mut self, focus: [f32; 3], bed: BedShape, rect: egui::Rect) {
        let (center, extent) = Self::bed_center_extent(bed);
        let scale = (rect.width().min(rect.height()) * 0.68 / extent.max(1.0)) * self.view_zoom;
        if !scale.is_finite() || scale <= 0.0 {
            return;
        }
        self.view_pan = orbit_pan_for_focus(focus, center, self.view_yaw, self.view_pitch, scale);
    }

    pub(super) fn scene_fit_bounds(&self) -> Option<([f64; 3], [f64; 3])> {
        let layers_visible = self.show_layers && self.preview.is_some();
        if let Some(preview) = self.preview.as_ref().filter(|_| layers_visible) {
            let max_z = preview.layers.last().map(|layer| layer.z).unwrap_or(0.0);
            preview.bounds.map(|b| {
                if self.layers_3d {
                    ([b[0], b[1], 0.0], [b[2], b[3], max_z])
                } else {
                    ([b[0], b[1], 0.0], [b[2], b[3], 0.0])
                }
            })
        } else {
            let mut bounds: Option<([f64; 3], [f64; 3])> = None;
            for part in &self.packed {
                let (min, max) = part.mesh.bounds();
                bounds = Some(match bounds {
                    None => (min, max),
                    Some((low, high)) => (
                        [low[0].min(min[0]), low[1].min(min[1]), low[2].min(min[2])],
                        [
                            high[0].max(max[0]),
                            high[1].max(max[1]),
                            high[2].max(max[2]),
                        ],
                    ),
                });
            }
            bounds
        }
    }

    pub(super) fn fit_view_target_at(
        &self,
        bed: BedShape,
        yaw: f32,
        pitch: f32,
    ) -> Option<(f32, egui::Vec2)> {
        let bounds = self.scene_fit_bounds()?;
        let flat = self.show_layers && self.preview.is_some() && !self.layers_3d;
        Some(fit_transform(bounds, bed, flat, self.view_rect, yaw, pitch))
    }

    pub(super) fn animate_view_to(
        &mut self,
        ctx: &egui::Context,
        yaw: f32,
        pitch: f32,
        zoom: f32,
        pan: egui::Vec2,
    ) {
        self.orbit_focus = None;
        self.camera_tween = Some(CameraTween {
            start_time: ctx.input(|input| input.time),
            duration_s: 0.14,
            from_yaw: self.view_yaw,
            from_pitch: self.view_pitch,
            from_zoom: self.view_zoom,
            from_pan: self.view_pan,
            to_yaw: yaw,
            to_pitch: pitch.clamp(PITCH_MIN, PITCH_MAX),
            to_zoom: zoom,
            to_pan: pan,
        });
        ctx.request_repaint();
    }

    pub(super) fn step_camera_tween(&mut self, ctx: &egui::Context) {
        let Some(tween) = self.camera_tween else {
            return;
        };
        let now = ctx.input(|input| input.time);
        let ((yaw, pitch, zoom, pan), finished) = tween.sample(now);
        self.view_yaw = yaw;
        self.view_pitch = pitch;
        self.view_zoom = zoom;
        self.view_pan = pan;
        if finished {
            self.camera_tween = None;
        } else {
            ctx.request_repaint();
        }
    }

    /// Zoom so the loaded part, or the sliced toolpath, fills most of the canvas.
    pub(super) fn fit_view(&mut self, bed: BedShape) {
        self.camera_tween = None;
        self.orbit_focus = None;
        if let Some((zoom, pan)) = self.fit_view_target_at(bed, self.view_yaw, self.view_pitch) {
            self.view_zoom = zoom;
            self.view_pan = pan;
        }
    }

    pub(super) fn fit_view_smooth(&mut self, ctx: &egui::Context, bed: BedShape) {
        if let Some((zoom, pan)) = self.fit_view_target_at(bed, self.view_yaw, self.view_pitch) {
            self.animate_view_to(ctx, self.view_yaw, self.view_pitch, zoom, pan);
        }
    }

    pub(super) fn fit_selected_smooth(&mut self, ctx: &egui::Context, bed: BedShape) {
        let Some((min, max)) = self.selected_packed_part().map(|part| part.mesh.bounds()) else {
            return;
        };
        let (zoom, pan) = fit_transform(
            (min, max),
            bed,
            false,
            self.view_rect,
            self.view_yaw,
            self.view_pitch,
        );
        self.animate_view_to(ctx, self.view_yaw, self.view_pitch, zoom, pan);
    }

    pub(super) fn reset_view(&mut self, bed: BedShape) {
        self.camera_tween = None;
        self.view_yaw = 0.65;
        self.view_pitch = 0.75;
        self.view_zoom = 1.0;
        self.view_pan = egui::Vec2::ZERO;
        self.orbit_focus = None;
        self.fit_view(bed);
    }

    pub(super) fn reset_view_smooth(&mut self, ctx: &egui::Context, bed: BedShape) {
        let (zoom, pan) = self
            .fit_view_target_at(bed, 0.65, 0.75)
            .unwrap_or((1.0, egui::Vec2::ZERO));
        self.animate_view_to(ctx, 0.65, 0.75, zoom, pan);
    }

    pub(super) fn set_view_smooth(
        &mut self,
        ctx: &egui::Context,
        bed: BedShape,
        yaw: f32,
        pitch: f32,
    ) {
        let pitch = pitch.clamp(PITCH_MIN, PITCH_MAX);
        let (zoom, pan) = self
            .fit_view_target_at(bed, yaw, pitch)
            .unwrap_or((self.view_zoom, self.view_pan));
        self.animate_view_to(ctx, yaw, pitch, zoom, pan);
    }

    /// Camera shortcuts, as in PrusaSlicer: 0 Iso, 1 Top, 3 Front, 4 Right,
    /// 5 Bottom, F fit all, Z fit the selected part.
    pub(super) fn apply_view_keys(&mut self, ui: &egui::Ui, bed: BedShape) {
        let pressed: Vec<ViewPreset> = ui.input(|input| {
            [
                egui::Key::Num0,
                egui::Key::Num1,
                egui::Key::Num3,
                egui::Key::Num4,
                egui::Key::Num5,
                egui::Key::F,
                egui::Key::Z,
            ]
            .into_iter()
            .filter(|key| input.key_pressed(*key))
            .filter_map(view_preset_for_key)
            .collect()
        });
        let ctx = ui.ctx();
        for preset in pressed {
            match preset {
                ViewPreset::Iso => self.reset_view_smooth(ctx, bed),
                ViewPreset::Top => self.set_view_smooth(ctx, bed, 0.0, TOP_PITCH),
                ViewPreset::Front => self.set_view_smooth(ctx, bed, 0.0, FRONT_PITCH),
                ViewPreset::Right => self.set_view_smooth(ctx, bed, SIDE_YAW, FRONT_PITCH),
                ViewPreset::Bottom => self.set_view_smooth(ctx, bed, 0.0, BOTTOM_PITCH),
                ViewPreset::Fit => self.fit_view_smooth(ctx, bed),
                ViewPreset::FitSelected => self.fit_selected_smooth(ctx, bed),
            }
        }
    }

    /// Scale the view around the cursor when one is available, so wheel zoom keeps the
    /// point under the pointer in place instead of drifting to the middle.
    pub(super) fn zoom_view(&mut self, factor: f32, anchor: Option<(egui::Pos2, egui::Rect)>) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let previous = self.view_zoom;
        let next = (previous * factor).clamp(0.1, 20.0);
        if next == previous {
            return;
        }
        self.camera_tween = None;
        if let Some((pointer, rect)) = anchor {
            let from_center = pointer - rect.center();
            self.view_pan = from_center + (self.view_pan - from_center) * (next / previous);
        }
        self.view_zoom = next;
        self.orbit_focus = None;
    }
}

/// Map a camera shortcut to its preset, following PrusaSlicer's number keys.
pub(super) fn view_preset_for_key(key: egui::Key) -> Option<ViewPreset> {
    match key {
        egui::Key::Num0 => Some(ViewPreset::Iso),
        egui::Key::Num1 => Some(ViewPreset::Top),
        egui::Key::Num3 => Some(ViewPreset::Front),
        egui::Key::Num4 => Some(ViewPreset::Right),
        egui::Key::Num5 => Some(ViewPreset::Bottom),
        egui::Key::F => Some(ViewPreset::Fit),
        egui::Key::Z => Some(ViewPreset::FitSelected),
        _ => None,
    }
}

pub(super) fn camera_screen_offset(
    point: [f32; 3],
    center: [f32; 2],
    yaw: f32,
    pitch: f32,
    scale: f32,
) -> egui::Vec2 {
    let d = [point[0] - center[0], point[1] - center[1], point[2]];
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let rx = d[0] * cy - d[1] * sy;
    let ry = d[0] * sy + d[1] * cy;
    let py = ry * cp + d[2] * sp;
    egui::vec2(rx * scale, -py * scale)
}

/// Find the point on the centre ray nearest the scene's middle depth. The screen pan
/// moves the ray; keeping this point fixed makes orbit use that panned target.
pub(super) fn orbit_focus_from_pan(
    pan: egui::Vec2,
    center: [f32; 2],
    reference_z: f32,
    yaw: f32,
    pitch: f32,
    scale: f32,
) -> Option<[f32; 3]> {
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let u = [cy, -sy, 0.0];
    let v = [sy * cp, cy * cp, sp];
    let w = [-sy * sp, -cy * sp, cp];
    let p0 = [
        center[0] - pan.x / scale * u[0] + pan.y / scale * v[0],
        center[1] - pan.x / scale * u[1] + pan.y / scale * v[1],
        -pan.x / scale * u[2] + pan.y / scale * v[2],
    ];
    let reference = [center[0], center[1], reference_z];
    let t = (reference[0] - p0[0]) * w[0]
        + (reference[1] - p0[1]) * w[1]
        + (reference[2] - p0[2]) * w[2];
    Some([p0[0] + t * w[0], p0[1] + t * w[1], p0[2] + t * w[2]])
}

pub(super) fn orbit_pan_for_focus(
    focus: [f32; 3],
    center: [f32; 2],
    yaw: f32,
    pitch: f32,
    scale: f32,
) -> egui::Vec2 {
    -camera_screen_offset(focus, center, yaw, pitch, scale)
}

/// Camera zoom and screen pan that make a bounding box fill the canvas and sit in its
/// centre. A flat view uses the 2D bed transform; the 3D view uses the orbit projection.
pub(super) fn fit_transform(
    bounds: ([f64; 3], [f64; 3]),
    bed: BedShape,
    flat: bool,
    rect: egui::Rect,
    yaw: f32,
    pitch: f32,
) -> (f32, egui::Vec2) {
    let (bed_x, bed_y, bed_cx, bed_cy) = match bed {
        BedShape::Box {
            width_mm,
            height_mm,
        } => (width_mm, height_mm, width_mm * 0.5, height_mm * 0.5),
        BedShape::Delta { radius_mm } => (radius_mm * 2.0, radius_mm * 2.0, 0.0, 0.0),
    };
    let (min, max) = bounds;
    let span_x = (max[0] - min[0]).max(1.0);
    let span_y = (max[1] - min[1]).max(1.0);
    let span_z = (max[2] - min[2]).max(0.0);
    let span = if flat {
        span_x.max(span_y)
    } else {
        span_x.max(span_y).max(span_z).max(1.0)
    };
    let zoom = ((bed_x.min(bed_y) / span * 0.82) as f32).clamp(0.1, 20.0);

    if rect.width() <= 1.0 || rect.height() <= 1.0 {
        return (zoom, egui::Vec2::ZERO);
    }
    let center_x = (min[0] + max[0]) * 0.5 - bed_cx;
    let center_y = (min[1] + max[1]) * 0.5 - bed_cy;
    if flat {
        let available = rect.shrink(24.0).size();
        let base = ((available.x / bed_x as f32).min(available.y / bed_y as f32)).max(0.01);
        let scale = base * zoom;
        (
            zoom,
            egui::vec2(-(center_x as f32) * scale, center_y as f32 * scale),
        )
    } else {
        // Fit the projected corners, not just the longest axis. A tall or turned
        // part can reach past the canvas even when its axis length looks small.
        let available = rect.shrink(40.0).size();
        let extent = bed_x.max(bed_y) as f32;
        let base = rect.width().min(rect.height()) * 0.68 / extent.max(1.0);
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let mut min_proj = egui::vec2(f32::INFINITY, f32::INFINITY);
        let mut max_proj = egui::vec2(f32::NEG_INFINITY, f32::NEG_INFINITY);
        for x in [min[0], max[0]] {
            for y in [min[1], max[1]] {
                for z in [min[2], max[2]] {
                    let wx = (x - bed_cx) as f32;
                    let wy = (y - bed_cy) as f32;
                    let rx = wx * cy - wy * sy;
                    let ry = wx * sy + wy * cy;
                    let py = ry * cp + z as f32 * sp;
                    min_proj.x = min_proj.x.min(rx);
                    max_proj.x = max_proj.x.max(rx);
                    min_proj.y = min_proj.y.min(py);
                    max_proj.y = max_proj.y.max(py);
                }
            }
        }
        let proj_w = (max_proj.x - min_proj.x).max(1.0);
        let proj_h = (max_proj.y - min_proj.y).max(1.0);
        let fit_scale = (available.x / proj_w).min(available.y / proj_h).max(0.01);
        let zoom = (fit_scale / base).clamp(0.1, 20.0);
        let scale = base * zoom;
        let center_proj = (min_proj + max_proj) * 0.5;
        (
            zoom,
            egui::vec2(-center_proj.x * scale, center_proj.y * scale),
        )
    }
}
