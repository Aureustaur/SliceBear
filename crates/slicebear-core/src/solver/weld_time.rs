//! Section 12.5: Local XY weld-time grid for per-island cooling and layer adhesion.

use std::collections::HashMap;

/// Thermal state of the underlying plastic at a specific XY cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeldState {
    FirstPass,
    TooHot,
    Optimal,
    TooCold,
}

/// Configuration for local XY weld-time tracking.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeldTimeConfig {
    /// Spatial grid cell size in millimetres (e.g. 4.0 mm).
    pub cell_size_mm: f64,
    /// Minimum dwell time (s) before printing over the same XY cell again.
    pub min_cool_time_s: f64,
    /// Maximum dwell time (s) before interlayer weld strength starts dropping.
    pub max_weld_time_s: f64,
    /// Lowest local speed multiplier allowed for hot islands (0.15..=1.0).
    pub min_speed_scale: f64,
}

impl Default for WeldTimeConfig {
    fn default() -> Self {
        Self {
            cell_size_mm: 4.0,
            min_cool_time_s: 6.0,
            max_weld_time_s: 45.0,
            min_speed_scale: 0.25,
        }
    }
}

/// Local adjustments returned for a segment at a given XY coordinate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeldEvaluation {
    pub state: WeldState,
    pub elapsed_s: Option<f64>,
    /// Local speed multiplier (<= 1.0 when too hot).
    pub speed_scale: f64,
    /// Fan PWM adjustment in percentage points (+ when hot, - when cold).
    pub fan_delta_pct: f64,
    /// Slight extrusion flow boost (> 1.0) when welding onto a cold surface.
    pub flow_multiplier: f64,
}

/// Sparse 2D spatial hash grid tracking when each XY cell was last extruded.
#[derive(Debug, Clone)]
pub struct WeldTimeGrid {
    cfg: WeldTimeConfig,
    last_printed_s: HashMap<(i32, i32), f64>,
}

impl WeldTimeGrid {
    pub fn new(cfg: WeldTimeConfig) -> Self {
        Self {
            cfg,
            last_printed_s: HashMap::new(),
        }
    }

    fn cell_key(&self, xy_mm: [f64; 2]) -> (i32, i32) {
        let size = self.cfg.cell_size_mm.max(0.5);
        (
            (xy_mm[0] / size).floor() as i32,
            (xy_mm[1] / size).floor() as i32,
        )
    }

    /// Evaluate the thermal weld state at `xy_mm` and record `current_time_s`.
    pub fn evaluate_and_stamp(&mut self, xy_mm: [f64; 2], current_time_s: f64) -> WeldEvaluation {
        let key = self.cell_key(xy_mm);
        let prev = self.last_printed_s.insert(key, current_time_s);

        let Some(prev_t) = prev else {
            return WeldEvaluation {
                state: WeldState::FirstPass,
                elapsed_s: None,
                speed_scale: 1.0,
                fan_delta_pct: 0.0,
                flow_multiplier: 1.0,
            };
        };

        let elapsed = (current_time_s - prev_t).max(0.0);

        if elapsed < self.cfg.min_cool_time_s {
            let ratio = (elapsed / self.cfg.min_cool_time_s.max(0.1)).clamp(0.0, 1.0);
            let scale = ratio.max(self.cfg.min_speed_scale.clamp(0.1, 1.0));
            let fan_boost = (1.0 - ratio) * 25.0;
            return WeldEvaluation {
                state: WeldState::TooHot,
                elapsed_s: Some(elapsed),
                speed_scale: (scale * 100.0).round() / 100.0,
                fan_delta_pct: (fan_boost * 10.0).round() / 10.0,
                flow_multiplier: 1.0,
            };
        }

        if elapsed > self.cfg.max_weld_time_s {
            let over = ((elapsed - self.cfg.max_weld_time_s) / self.cfg.max_weld_time_s.max(1.0))
                .clamp(0.0, 1.0);
            let fan_drop = -(over * 20.0);
            let flow_boost = 1.0 + over * 0.04;
            return WeldEvaluation {
                state: WeldState::TooCold,
                elapsed_s: Some(elapsed),
                speed_scale: 1.0,
                fan_delta_pct: (fan_drop * 10.0).round() / 10.0,
                flow_multiplier: (flow_boost * 1000.0).round() / 1000.0,
            };
        }

        WeldEvaluation {
            state: WeldState::Optimal,
            elapsed_s: Some(elapsed),
            speed_scale: 1.0,
            fan_delta_pct: 0.0,
            flow_multiplier: 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapid_revisit_flags_too_hot_without_affecting_other_islands() {
        let mut grid = WeldTimeGrid::new(WeldTimeConfig::default());

        let first = grid.evaluate_and_stamp([10.0, 10.0], 0.0);
        assert_eq!(first.state, WeldState::FirstPass);

        // Revisit same spire 2 seconds later -> too hot
        let hot = grid.evaluate_and_stamp([11.0, 11.0], 2.0);
        assert_eq!(hot.state, WeldState::TooHot);
        assert!(hot.speed_scale < 0.5);
        assert!(hot.fan_delta_pct > 10.0);

        // Separate island 50mm away -> unaffected first pass
        let other = grid.evaluate_and_stamp([60.0, 60.0], 2.5);
        assert_eq!(other.state, WeldState::FirstPass);
        assert_eq!(other.speed_scale, 1.0);
    }

    #[test]
    fn long_delay_flags_too_cold_and_assists_weld() {
        let mut grid = WeldTimeGrid::new(WeldTimeConfig::default());
        grid.evaluate_and_stamp([20.0, 20.0], 0.0);

        let cold = grid.evaluate_and_stamp([20.5, 20.5], 90.0);
        assert_eq!(cold.state, WeldState::TooCold);
        assert_eq!(cold.speed_scale, 1.0);
        assert!(cold.fan_delta_pct < -10.0);
        assert!(cold.flow_multiplier > 1.01);
    }
}
