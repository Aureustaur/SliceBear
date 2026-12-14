//! The contact roof of a support layer: dense scanlines under an overhang, and a line
//! down every strip too thin to hold a scanline.

use crate::geom::{self, area, difference, inset, intersection, outset, Point, Shapes};
use crate::infill;
use crate::planner::{PlannedPath, Role};

/// Clearance kept between a strip line's bead and the model wall beside it, in millimetres.
const ROOF_WALL_CLEARANCE_MM: f64 = 0.05;

/// Everything the contact roof prints on one layer, and the only place that builds its
/// shape: dense scanlines over the roof area that is a tenth of a bead inside the overhang
/// and half a bead clear of the model, then a spine line down every strip too thin to hold
/// a scanline. The configured spacing is kept at least half a bead, or the lines would not
/// fuse. A change to the roof goes here.
pub(crate) fn roof_paths(
    interface: &[geom::Shape],
    model: &[geom::Shape],
    width: f64,
    spacing_mm: f64,
) -> Vec<PlannedPath> {
    if interface.is_empty() {
        return Vec::new();
    }
    let spacing = spacing_mm.max(width * 0.5);
    // A bead is half a width wide, so the lines may run almost to the overhang's free
    // edge: the rim then gets cover instead of stopping a third of a width short of it.
    // The model that stands on this plane keeps a half bead clear, so no bead is printed
    // into a wall.
    let mut roof = inset(interface, width * 0.1);
    if !model.is_empty() {
        roof = difference(&roof, &outset(model, width * 0.5));
    }
    let rows = infill::scanline_rows(
        &roof,
        std::f64::consts::FRAC_PI_4,
        spacing,
        width * 0.2,
        0.0,
    );
    // An island that holds no scanline start is a strip too thin for a scanline.
    let strips: Vec<&geom::Shape> = interface
        .iter()
        .filter(|island| {
            let one: &[geom::Shape] = std::slice::from_ref(*island);
            !rows
                .iter()
                .flatten()
                .any(|(start, _)| geom::point_in_shapes(*start, one))
        })
        .collect();
    let mut paths: Vec<PlannedPath> = infill::chain_scanline_rows(rows, &roof, width, spacing)
        .into_iter()
        .map(|points| PlannedPath::infill(points, Role::SupportInterface, width))
        .collect();
    for island in strips {
        for (points, widths) in spine_paths(island, width, model) {
            let mut path = PlannedPath::infill(points, Role::SupportInterface, width);
            path.point_widths_mm = widths;
            paths.push(path);
        }
    }
    paths
}

fn point_to_segment_dist(p: Point, a: Point, b: Point) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-12 {
        return geom::distance(p, a);
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len_sq).clamp(0.0, 1.0);
    let proj = [a[0] + dx * t, a[1] + dy * t];
    geom::distance(p, proj)
}

fn min_dist_to_shapes(p: Point, shapes: &[crate::geom::Shape]) -> f64 {
    let mut best = f64::MAX;
    for shape in shapes {
        for contour in shape {
            if contour.len() < 2 {
                continue;
            }
            for (i, &a) in contour.iter().enumerate() {
                let b = contour[(i + 1) % contour.len()];
                best = best.min(point_to_segment_dist(p, a, b));
            }
        }
    }
    best
}

/// The parts of a straight chord whose bead can narrow to stay clear of `model`
/// by `ROOF_WALL_CLEARANCE_MM`. Returns `(points, point_widths_mm)` pairs.
fn clip_chord(
    chord: &[Point],
    model: &[crate::geom::Shape],
    width: f64,
) -> Vec<(Vec<Point>, Vec<f64>)> {
    let length = geom::distance(chord[0], chord[1]);
    if length <= 0.0 {
        return Vec::new();
    }
    let min_w = (width * 0.25).max(0.12);
    let steps = (length / 0.05).ceil() as usize;
    let at = |index: usize| {
        let t = index as f64 / steps as f64;
        [
            chord[0][0] + (chord[1][0] - chord[0][0]) * t,
            chord[0][1] + (chord[1][1] - chord[0][1]) * t,
        ]
    };
    let mut runs: Vec<Vec<(Point, f64)>> = Vec::new();
    let mut current: Vec<(Point, f64)> = Vec::new();
    for index in 0..=steps {
        let pt = at(index);
        let w = if geom::point_in_shapes(pt, model) {
            0.0
        } else {
            let d = min_dist_to_shapes(pt, model);
            (2.0 * (d - ROOF_WALL_CLEARANCE_MM)).min(width)
        };
        if w >= min_w {
            current.push((pt, w));
        } else if !current.is_empty() {
            runs.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        runs.push(current);
    }
    runs.into_iter()
        .filter_map(|run| {
            if run.len() < 2 {
                return None;
            }
            let span = geom::distance(run[0].0, run[run.len() - 1].0);
            if span < min_w {
                return None;
            }
            let mut pts = Vec::with_capacity(run.len());
            let mut widths = Vec::with_capacity(run.len());
            for (i, &(pt, w)) in run.iter().enumerate() {
                let keep = i == 0
                    || i == run.len() - 1
                    || (w - run[i - 1].1).abs() > 0.02
                    || (run[i + 1].1 - w).abs() > 0.02;
                if keep {
                    pts.push(pt);
                    widths.push(w);
                }
            }
            Some((pts, widths))
        })
        .collect()
}

/// Lines down the middle of a strip too thin to hold a scanline. One chord only covers
/// the widest part of a long or bent strip, so a strip is cut across its middle and each
/// half gets its own line, five cuts deep. A piece with no straight chord inside it (a
/// bend) is cut across its longer side instead. Every line is a chord of its own piece, so
/// no line leaves the overhang. A bead is wider than these strips, so its edge would reach
/// into the model wall under the overhang; the caller passes `model` and every line is
/// cut where that would happen.
fn spine_paths(
    island: &crate::geom::Shape,
    width: f64,
    model: &[crate::geom::Shape],
) -> Vec<(Vec<Point>, Vec<f64>)> {
    fn emit(
        line: &[Point],
        model: &[crate::geom::Shape],
        width: f64,
        out: &mut Vec<(Vec<Point>, Vec<f64>)>,
    ) {
        if model.is_empty() {
            out.push((line.to_vec(), Vec::new()));
        } else {
            out.extend(clip_chord(line, model, width));
        }
    }
    fn walk(
        piece: &crate::geom::Shape,
        width: f64,
        depth: u32,
        model: &[crate::geom::Shape],
        out: &mut Vec<(Vec<Point>, Vec<f64>)>,
    ) {
        let chord = centre_line(piece, width);
        let cut: Option<([f64; 2], [f64; 2])> = match &chord {
            Some(line) => {
                let reach = geom::distance(line[0], line[1]);
                let mut perimeter = 0.0;
                for contour in piece {
                    for pair in contour.windows(2) {
                        perimeter += geom::distance(pair[0], pair[1]);
                    }
                }
                let piece_area = area(std::slice::from_ref(piece));
                let thickness = if perimeter > 0.0 {
                    2.0 * piece_area / perimeter
                } else {
                    0.0
                };
                // Stop when the piece is fat, or when a cut would leave pieces too short
                // or too narrow to hold a chord of their own: those would be lost, not
                // covered. A strip under two fifths of a bead keeps one chord.
                if depth == 0
                    || reach < 2.0 * thickness
                    || reach < width * 2.0
                    || thickness < width * 0.4
                {
                    emit(line, model, width, out);
                    return;
                }
                let (ux, uy) = (
                    (line[1][0] - line[0][0]) / reach,
                    (line[1][1] - line[0][1]) / reach,
                );
                let mid = [
                    (line[0][0] + line[1][0]) * 0.5,
                    (line[0][1] + line[1][1]) * 0.5,
                ];
                Some((mid, [ux, uy]))
            }
            None => {
                if depth == 0 {
                    return;
                }
                let (mut min_x, mut min_y) = (f64::MAX, f64::MAX);
                let (mut max_x, mut max_y) = (f64::MIN, f64::MIN);
                for contour in piece {
                    for point in contour {
                        min_x = min_x.min(point[0]);
                        min_y = min_y.min(point[1]);
                        max_x = max_x.max(point[0]);
                        max_y = max_y.max(point[1]);
                    }
                }
                let mid = [(min_x + max_x) * 0.5, (min_y + max_y) * 0.5];
                if max_x - min_x >= max_y - min_y {
                    Some((mid, [1.0, 0.0]))
                } else if max_y - min_y > 0.0 {
                    Some((mid, [0.0, 1.0]))
                } else {
                    return;
                }
            }
        };
        let Some((mid, along)) = cut else {
            return;
        };
        // A rectangle on one side of the line through `mid` and `along`.
        let across = [-along[1], along[0]];
        let big = 1000.0;
        let near = [mid[0] - along[0] * big, mid[1] - along[1] * big];
        let far = [mid[0] + along[0] * big, mid[1] + along[1] * big];
        let half: Shapes = vec![vec![vec![
            near,
            far,
            [far[0] + across[0] * big, far[1] + across[1] * big],
            [near[0] + across[0] * big, near[1] + across[1] * big],
        ]]];
        let front = intersection(std::slice::from_ref(piece), &half);
        let back = difference(std::slice::from_ref(piece), &half);
        if front.is_empty() || back.is_empty() {
            if let Some(line) = chord {
                emit(&line, model, width, out);
            }
            return;
        }
        let before = out.len();
        for shape in &front {
            walk(shape, width, depth - 1, model, out);
        }
        for shape in &back {
            walk(shape, width, depth - 1, model, out);
        }
        if out.len() == before {
            // Both halves were too thin to hold a chord of their own: keep the parent line.
            if let Some(line) = chord {
                emit(&line, model, width, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(island, width, 5, model, &mut out);
    out
}

/// One line down the middle of a strip too thin to hold a scanline: the longest chord
/// of the strip's interior. The chord must stay whole inside a hair-thin erosion of the
/// strip, so the bead never leaves the overhang. Returns `None` when no such chord exists.
fn centre_line(island: &crate::geom::Shape, width: f64) -> Option<Vec<Point>> {
    let one = vec![island.clone()];
    let mut core = Vec::new();
    for radius in [0.02, 0.01] {
        core = inset(&one, radius);
        if area(&core) > 1e-4 {
            break;
        }
    }
    if area(&core) <= 1e-4 {
        return None;
    }
    let points: Vec<Point> = core
        .iter()
        .flat_map(|shape| shape.iter())
        .flatten()
        .copied()
        .collect();
    if points.len() < 2 {
        return None;
    }
    let mut best = (0.0, points[0], points[1]);
    for (i, a) in points.iter().enumerate() {
        for b in points.iter().skip(i + 1) {
            let dx = a[0] - b[0];
            let dy = a[1] - b[1];
            let distance = (dx * dx + dy * dy).sqrt();
            if distance > best.0 {
                best = (distance, *a, *b);
            }
        }
    }
    if best.0 < width.max(0.5) {
        return None;
    }
    let indexed = geom::IndexedShapes::build(&core);
    for step in 0..=8 {
        let t = step as f64 / 8.0;
        let p = [
            best.1[0] + (best.2[0] - best.1[0]) * t,
            best.1[1] + (best.2[1] - best.1[1]) * t,
        ];
        if !indexed.contains(p) {
            return None;
        }
    }
    Some(vec![best.1, best.2])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::normalize;

    #[test]
    fn a_strip_too_thin_for_a_scanline_gets_one_centre_line() {
        // A strip narrower than the old shrink falls through the scanline test and gets
        // one chord. This strip is narrow enough that the chord is the only line it can
        // hold, and the chord must stay in the strip.
        let strip = normalize(&[vec![[-2.0, -0.11], [2.0, -0.11], [2.0, 0.11], [-2.0, 0.11]]]);
        let line = centre_line(&strip[0], 0.42).expect("the strip needs a line");
        assert_eq!(line.len(), 2);
        for point in &line {
            assert!(
                crate::geom::point_in_shapes(*point, &strip),
                "the line left the strip at {point:?}"
            );
        }
        let length = ((line[1][0] - line[0][0]).powi(2) + (line[1][1] - line[0][1]).powi(2)).sqrt();
        assert!(length > 3.0, "the line must run the strip, got {length} mm");
        // A stub shorter than one line is not worth a bead.
        let stub = normalize(&[vec![
            [-0.15, -0.11],
            [0.15, -0.11],
            [0.15, 0.11],
            [-0.15, 0.11],
        ]]);
        assert!(centre_line(&stub[0], 0.42).is_none());
    }

    #[test]
    fn a_long_thin_strip_gets_lines_along_its_whole_length() {
        // An L-shaped strip 0.2 mm wide and 8 mm per arm. One chord would cross a single
        // arm at one point; the strip needs a line along each arm.
        let strip = normalize(&[vec![
            [-8.0, 0.0],
            [0.0, 0.0],
            [0.0, 8.0],
            [-0.2, 8.0],
            [-0.2, 0.2],
            [-8.0, 0.2],
        ]]);
        let lines = spine_paths(&strip[0], 0.45, &[]);
        assert!(lines.len() > 1, "one chord is not enough: {lines:?}");
        let mut total = 0.0;
        for (line, _) in &lines {
            assert_eq!(line.len(), 2);
            total += geom::distance(line[0], line[1]);
            for point in line {
                assert!(
                    crate::geom::point_in_shapes(*point, &strip),
                    "a line left the strip at {point:?}"
                );
            }
        }
        assert!(total > 6.0, "the lines only cover {total} mm of the strip");
    }

    #[test]
    fn roof_paths_puts_the_scanlines_before_the_strip_lines() {
        let wall = normalize(&[vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]]);
        let roof = normalize(&[vec![[10.0, 0.0], [16.0, 0.0], [16.0, 10.0], [10.0, 10.0]]]);
        let strip = normalize(&[vec![[20.0, 50.0], [20.2, 50.0], [20.2, 58.0], [20.0, 58.0]]]);
        let interface: Vec<geom::Shape> = roof.into_iter().chain(strip).collect();
        let paths = roof_paths(&interface, &wall, 0.45, 0.45);
        assert!(paths.len() > 1, "the roof needs lines");
        let first = &paths.first().expect("a line").points;
        let last = &paths.last().expect("a line").points;
        assert!(
            first.iter().all(|point| point[1] < 20.0),
            "scanlines come first"
        );
        assert!(
            last.iter().all(|point| point[1] > 40.0),
            "strip lines come last"
        );
        assert!(roof_paths(&[], &wall, 0.45, 0.45).is_empty());
    }

    #[test]
    fn a_strip_line_keeps_clear_of_the_model() {
        // A wall stands at x >= 0. A line 0.1 mm from it would print its bead into the
        // wall, so it is dropped; a line 0.35 mm from it is far enough and stays whole.
        let wall = normalize(&[vec![[0.0, -50.0], [10.0, -50.0], [10.0, 50.0], [0.0, 50.0]]]);
        let close = vec![[-0.1, 0.0], [-0.1, 4.0]];
        assert!(
            clip_chord(&close, &wall, 0.45).is_empty(),
            "a line against the wall must be dropped"
        );
        let narrow = vec![[-0.15, 0.0], [-0.15, 4.0]];
        let narrowed = clip_chord(&narrow, &wall, 0.45);
        assert_eq!(narrowed.len(), 1);
        assert!(narrowed[0].1.iter().all(|&w| (w - 0.20).abs() < 1e-3));
        let clear = vec![[-0.35, 0.0], [-0.35, 4.0]];
        let kept = clip_chord(&clear, &wall, 0.45);
        assert_eq!(kept.len(), 1);
        assert!(geom::distance(kept[0].0[0], kept[0].0[1]) > 3.9);
    }
}
