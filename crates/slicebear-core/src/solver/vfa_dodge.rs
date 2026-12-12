//! Section 12.2: VFA & resonance-band speed dodging.

/// Result of evaluating a requested speed against VFA resonance deadbands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VfaDodgeResult {
    /// Adjusted speed in mm/s.
    pub speed_mm_s: f64,
    /// True if the speed was nudged out of a resonance band.
    pub dodged: bool,
}

/// Normalize, clamp, and merge overlapping `[low, high]` speed bands with a safety margin.
fn merged_bands(bands: &[[f64; 2]], margin_mm_s: f64) -> Vec<[f64; 2]> {
    let mut cleaned: Vec<[f64; 2]> = bands
        .iter()
        .filter_map(|&[a, b]| {
            let lo = a.min(b);
            let hi = a.max(b);
            if hi <= 0.0 || hi <= lo {
                None
            } else {
                Some([(lo - margin_mm_s).max(0.0), hi + margin_mm_s])
            }
        })
        .collect();

    cleaned.sort_by(|a, b| a[0].total_cmp(&b[0]));

    let mut merged: Vec<[f64; 2]> = Vec::with_capacity(cleaned.len());
    for band in cleaned {
        if let Some(last) = merged.last_mut() {
            if band[0] <= last[1] {
                last[1] = last[1].max(band[1]);
                continue;
            }
        }
        merged.push(band);
    }
    merged
}

/// Nudge `requested_speed_mm_s` out of any VFA/resonance deadband while staying
/// inside `[min_speed_mm_s, max_speed_mm_s]`.
pub fn dodge_vfa_speed(
    requested_speed_mm_s: f64,
    min_speed_mm_s: f64,
    max_speed_mm_s: f64,
    bands: &[[f64; 2]],
    margin_mm_s: f64,
) -> VfaDodgeResult {
    let min_s = min_speed_mm_s.max(5.0);
    let max_s = max_speed_mm_s.max(min_s);
    let req = requested_speed_mm_s.clamp(min_s, max_s);

    if bands.is_empty() {
        return VfaDodgeResult {
            speed_mm_s: (req * 10.0).round() / 10.0,
            dodged: false,
        };
    }

    let merged = merged_bands(bands, margin_mm_s.max(0.0));
    let Some(&[lo, hi]) = merged.iter().find(|&&[lo, hi]| req >= lo && req <= hi) else {
        return VfaDodgeResult {
            speed_mm_s: (req * 10.0).round() / 10.0,
            dodged: false,
        };
    };

    let can_go_up = hi <= max_s;
    let can_go_down = lo >= min_s;

    let chosen = match (can_go_up, can_go_down) {
        (true, true) => {
            // Pick the closer safe edge; break ties slightly in favor of faster printing.
            if (hi - req) <= (req - lo) {
                hi
            } else {
                lo
            }
        }
        (true, false) => hi,
        (false, true) => lo,
        (false, false) => {
            // Entire allowed range is inside a deadband; pick the boundary farthest from center.
            let mid = (lo + hi) * 0.5;
            if (max_s - mid).abs() >= (min_s - mid).abs() {
                max_s
            } else {
                min_s
            }
        }
    };

    let rounded = (chosen.clamp(min_s, max_s) * 10.0).round() / 10.0;
    VfaDodgeResult {
        speed_mm_s: rounded,
        dodged: (rounded - req).abs() >= 0.1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_safe_speeds_unchanged() {
        let bands = [[65.0, 85.0]];
        let res = dodge_vfa_speed(120.0, 20.0, 200.0, &bands, 2.0);
        assert!(!res.dodged);
        assert_eq!(res.speed_mm_s, 120.0);
    }

    #[test]
    fn nudges_up_when_closer_to_upper_edge_and_within_cap() {
        let bands = [[65.0, 85.0]];
        let res = dodge_vfa_speed(80.0, 20.0, 150.0, &bands, 2.0);
        assert!(res.dodged);
        assert_eq!(res.speed_mm_s, 87.0);
    }

    #[test]
    fn nudges_down_when_upper_edge_exceeds_flow_cap() {
        let bands = [[65.0, 85.0]];
        // Max speed capped at 84 mm/s by volumetric flow
        let res = dodge_vfa_speed(80.0, 20.0, 84.0, &bands, 2.0);
        assert!(res.dodged);
        assert_eq!(res.speed_mm_s, 63.0);
    }

    #[test]
    fn merges_overlapping_resonance_bands() {
        let bands = [[60.0, 75.0], [74.0, 90.0]];
        let res = dodge_vfa_speed(78.0, 20.0, 150.0, &bands, 2.0);
        assert!(res.dodged);
        assert_eq!(res.speed_mm_s, 92.0);
    }
}
