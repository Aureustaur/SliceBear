# SliceBear project state

Date: 2026-12-16 (UTC)
Branch: `main`; v1.24.0 release adds roadmap items 1.2-1.5, 2.1-2.4, 3.1-3.5, 4.1-4.2 and common printer settings on top of `88d93f1`
Version: 1.24.0 (tag `v1.24.0`; the release workflow publishes from the tag)
Last batch commit before this release: `feat: add model transforms, XYZ compensation and STL export` (`88d93f1`)
Local install: `~/.local/bin/{slicebear,slicebear-ui,slicebear-import}` (installed from v1.23.0; rebuild with `scripts/install-local.sh` after this release)
Since v1.23.0 (now in v1.24.0): adds split to objects, mirror and per-axis scale, XY hole/contour and elephant-foot compensation, binary STL export and `slicebear repair`, layer pause/color-change markers, move scrubber with role breakdown, height-range and per-object modifiers, overlapping-shell union and polymer warnings, planar cut with dowel sockets, seam paint, 3MF project save/load, viewport caliper, fuzzy skin/gradual infill/bridge flow, printer profile volume/filament/custom G-code editing, BenchBear print-job logging, spool preflight warnings and optional completion sync.

## Roadmap item 4.2: Spool stock preflight and completion sync

- **Preflight warning.** `Inventory::stock_warning(needed_g)` returns `StockWarning` with the selected spool name, remaining grams, needed grams and shortfall when `remaining_g` is below the estimate by more than 0.01 g. The footer shows a **Low spool** warning under the slice summary before dispatch and adds the shortfall to the **Send to Printer** tooltip. Sending stays enabled because the estimate can differ from the actual print.
- **Completion watcher.** `slicebear-core::dispatch` adds `PrintOutcome::{Completed, Stopped, TimedOut}` and `wait_for_completion(profile, filename, timeout)`. It polls Moonraker or OctoPrint every 5 seconds and ignores transient status errors. The watch waits until the named file is seen `printing`/`paused`, so a stale `complete` or `operational` state cannot finish a new job. Moonraker then completes on `complete` and stops on `standby`, `error` or `cancelled`. OctoPrint completes when `operational` has 99% or more progress; `operational` with missing or lower progress stops as interrupted, and cancellation or error states stop.
- **BenchBear status update.** `benchbear::mark_print_job_done(base, job_id)` posts `{"status":"done"}` to `POST /api/printing/jobs/{id}/status`. BenchBear applies its one-time spool deduction when the job becomes done.
- **Desktop app.** Adds the persisted opt-in `benchbear_sync_job_completion` preference (default off), with **Mark logged jobs done on completion** in the footer beside the logging toggle and in **Settings → BenchBear Integration** (disabled while job logging is off). After the send and job log succeed, the background worker watches the printer for up to 24 hours while SliceBear stays open; `sync_logged_job_completion` marks the job done and formats the result. The app keeps a list of job-notice channels so concurrent sends keep their completion notices; each channel clears when disconnected. Printer stops, timeouts and BenchBear errors are non-fatal.
- **Tests added.** `stock_warning_reports_a_short_selected_spool`; dispatch tests cover Moonraker completion, stale complete, Moonraker cancel, OctoPrint completion, OctoPrint cancellation with reset progress and OctoPrint error; BenchBear completion tests in `crates/slicebear-core/src/benchbear.rs`; prefs default and round-trip tests updated.
- **Docs.** README, `docs/SPEC.md`, `docs/PRINTERS.md`, ROADMAP item 4.2 and this state entry.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally. The new desktop warning and completion-sync controls were not visually checked.

## Roadmap item 4.1: Automatic print job logging on send

`slicebear-core::benchbear` adds `PrintJobLog`, `LoggedPrintJob` and `log_print_job`. The desktop app adds an opt-in **Log print job to BenchBear** toggle beside **Send to Printer** and in **Settings → BenchBear Integration**, persisted as `benchbear_log_jobs` in `ui.toml`.

- **Core.** `log_print_job` reads `GET /api/printing` to resolve the SliceBear machine id (`slicebear_id` on a BenchBear machine row) and active spool id (`slicebear_id` on a BenchBear spool row) to BenchBear's numeric ids. It then posts a `gcode` job to `POST /api/printing/jobs` with title (the G-code file name), `file_path`, `grams_used`, rounded `minutes` (minimum 1), `status` (`printing` when the printer started the job, otherwise `queued`), resolved machine/spool ids, and notes containing the SliceBear ids. Unsynced machine or spool rows fall back to `null` links with the reason in the notes, so the job is still recorded. The HTTP client has short timeouts, disables redirects and reports status and offline errors.
- **Desktop app.** The fixed footer adds the checkbox beside **Send and print immediately** when a network destination exists. `send_current_slice` builds the `PrintJobLog` from the slice report (`filament_g`, `print_seconds`), active machine, active spool and auto-start choice. The dispatch worker sends the dispatch result to the UI first, then calls `log_print_job` only after a successful send. A successful log appends `Logged print job to BenchBear (#id)`; an offline or erroring BenchBear appends a non-fatal note and never fails the printer send. The toggle also appears in **Settings → BenchBear Integration** and save/loads through `UiPrefs`.
- **Tests added.** Core: `print_job_log_resolves_slicebear_ids_and_posts_a_linked_job`, `print_job_log_still_creates_a_queued_job_when_rows_are_not_synced`, `print_job_log_reports_a_down_benchbear_without_panicking`, `print_job_log_reports_http_errors_with_detail`; UI: `a_theme_only_file_keeps_the_other_defaults`, `session_prefs_round_trip_through_toml`.
- **Docs.** README, `docs/SPEC.md`, `docs/PRINTERS.md` and ROADMAP item 4.1.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally. The new desktop controls and notice were not visually checked.

## Roadmap item 3.5: Fuzzy skin, gradual infill and overhang controls

`PrintConfig` in `crates/slicebear-core/src/config.rs` adds `fuzzy_skin_thickness_mm` (`0..=1.5`, default `0.0`), `fuzzy_skin_point_dist_mm` (`0.1..=5.0`, default `0.8`), `fuzzy_skin_seed` (default `0`), `gradual_infill_steps` (`0..=8`, default `0`), `gradual_infill_step_height_mm` (`0.2..=20.0`, default `1.0`) and `bridge_flow_ratio` (`0.5..=1.5`, default `1.0`). Runtime `Overrides`, CLI flags and UI save/load carry the same six values. Existing graduated overhang slowdown buckets and tree support XY clearance were verified and documented.

- **Core.** The planner applies gradual infill after layer overrides: sparse infill density is halved per `gradual_infill_step_height_mm` band from the model bottom and top skins toward the middle, up to `gradual_infill_steps`; solid skins and explicit Z-range/object overrides keep their meaning. The emitter resamples `Role::OuterPerimeter` paths at `fuzzy_skin_point_dist_mm` and offsets each point along the local normal by a deterministic hash plus sine of `(x, y, z, seed)` scaled by `fuzzy_skin_thickness_mm`. Candidate points that fail `Machine::check_point` fall back to the unperturbed point, so the machine envelope stays valid. Fuzzy paths bypass arc fitting and decimation. Bridge solid-infill paths scale extrusion by `bridge_flow_ratio` through the emitter `path_bridge` flag. Overhang speed caps continue to step through the 10/25/50/75% tiers and skip bridges and infill; `tree_clearance_mm` keeps the support XY gap.
- **CLI and desktop app.** `slicebear slice` adds `--fuzzy-skin-thickness`, `--fuzzy-skin-point-dist`, `--fuzzy-skin-seed`, `--gradual-infill-steps`, `--gradual-infill-step-height` and `--bridge-flow-ratio` with range checks. The **Print Settings** advanced Infill card adds **Fuzzy skin thickness**, **Fuzzy skin point distance**, **Fuzzy skin seed**, **Gradual infill steps**, **Gradual infill step height** and **Bridge flow ratio**, plus Reset support and profile save. The existing graduated overhang slowdown checkbox and four tier speeds remain in the Speeds card.
- **Tests added.** Core: `fuzzy_gradual_and_bridge_print_settings_are_validated`, `gradual_infill_density_halves_toward_the_middle`, `gradual_infill_reduces_sparse_infill_away_from_the_skins`, `fuzzy_skin_points_are_deterministic_bounded_and_fallback_safely`, `fuzzy_skin_emission_is_deterministic_per_seed_and_audits_clean`, `bridge_flow_ratio_scales_bridge_extrusion_and_audits_clean`; existing `overhang_speed_cap_steps_down_by_tier` covers overhang buckets. UI: `the_ui_fuzzy_gradual_and_bridge_defaults_match_the_core`, `saving_print_edits_writes_the_stage5_settings_and_keeps_comments`.
- **Docs.** README, `docs/SPEC.md`, `docs/PRINTERS.md` and ROADMAP item 3.5.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally. The new desktop controls were not visually checked.

## Roadmap item 3.4: Viewport measurement caliper

The Plater adds a **Measure** toolbar toggle and `T` shortcut for Model view. Two clicks measure the world-space distance between snapped model points and show a live HUD in mm with `dx`, `dy`, `dz`, distance and snap kinds.

- **Desktop app.** `SliceBearApp` stores `measure_mode`, `measure_start`, `measure_end` and `measure_hover`. `pick_measure_point` reuses `pick_paint_hit` (`ray_hits_triangle`) and passes the hit triangle to `snap_measure_triangle`. Snapping prefers the nearest projected vertex within 10 px, then the nearest projected edge within 8 px (interpolating the 3D edge with the screen-space parameter), then the face hit point. A hover marker uses the snap color, the first point is `A`, the preview or final end is `B`, and the HUD calls `measure_delta`, `measure_distance_text` and `format_measure_axes`. Measure mode disables part selection, transforms, gizmo and the context menu, but drag orbits, Shift-drag pans, right/middle drag orbits and the wheel zooms. A third click starts a new measurement. `T` or `Esc` ends the tool. Switching to Layers, entering paint or face placement, rebuilding the packed plate, repacking, dropping a plate view or switching plates clears measurement points. Measurement is transient and not saved in project files.
- **Tests added.** UI: `measure_snap_prefers_vertex_then_edge_then_face`, `measure_cube_corners_under_orbit_and_zoom_show_20_mm`.
- **Docs.** README, `docs/SPEC.md` and ROADMAP item 3.4.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally. The Measure overlay and toolbar button were not visually checked.

## Roadmap item 3.3: 3MF project workspace save / load

`write_3mf_project` and `load_3mf_project` in `crates/slicebear-core/src/mesh.rs` add a complete SliceBear project payload to a standard 3MF package under `Metadata/slicebear_project.toml`.

- **Core.** The package keeps `[Content_Types].xml`, `_rels/.rels`, `3D/3dmodel.model` and the metadata part. Raw model meshes are stored as 3MF objects (one per model), and build items carry each part's saved row-vector world transform so external viewers show the placed geometry. Project metadata (`Project3mf`, `ProjectPlate3mf`, `ProjectPart3mf`, `ProjectModel3mf`, paint, markers, overrides, Z-range modifiers) is validated on save and load: one placement per model, finite transforms, paint indices in range, active plate in range, and valid Z bands. `load_3mf_project` returns `Ok(None)` for a normal 3MF without SliceBear metadata; `Mesh::load` stays the plain geometry importer.
- **Desktop app.** **Save project...** in the Plater Models area captures all plates and models, packed positions/orientations, user transforms, paint masks, layer markers, object overrides, Z-range modifiers, active machine/material/preset, selected spool, Print Settings overrides and workspace settings (adaptive/supports/brim/wall ordering/seam settings/auto-repair/gap). The save dialog uses the `.3mf` extension and the shared output browser. Opening a project `.3mf` through the mesh path box, drag-and-drop or CLI detects the metadata part and restores the workspace without repacking; the active plate, transforms, paint and print overrides are applied directly. Missing machine/material/spool profiles keep the current choice and add a warning to the open notice.
- **Tests added.** Core: `project_package_round_trips_workspace_and_remains_a_valid_3mf`, `normal_3mf_has_no_project_metadata_and_bad_project_data_is_rejected`; UI: `project_save_prompt_resolves_to_a_3mf_file`, `project_build_transform_matches_the_ui_part_transform`, `project_workspace_toml_round_trips`, `restoring_a_project_rebuilds_plates_paint_and_local_edits`.
- **Docs.** README, `docs/SPEC.md` and ROADMAP item 3.3.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally. The save button and reopen flow were not visually checked.

## Common printer settings and custom G-code

`GcodeConfig` in `crates/slicebear-core/src/config.rs` adds optional `pause` and `filament_change` strings. Empty values keep the existing firmware defaults; non-empty templates render the same `{bed_temp}`, `{nozzle_temp}`, `{machine}`, `{material}` and `{safe_z}` placeholders and are validated with the start and end templates.

- **Core.** `emit` writes a custom pause or filament-change template in place of the default `PAUSE`/`M0`/`M600` line for each layer marker. `upsert_toml_key` replaces existing multiline TOML strings (triple-quoted) as one value and preserves comments.
- **Desktop app.** The Printers page adds **Filament diameter** to **Extruder & Nozzle**, a **Build Volume** card with **Bed width**, **Bed depth** or **Bed radius** (delta) and **Build height**, and a **Custom G-code** card with multiline monospace editors for **Start G-code**, **End G-code**, **Pause G-code** and **Filament change G-code** plus placeholder hints. The new rows support search, help tooltips and per-card Reset. Saving writes multiline G-code as TOML literal strings, updates `[machine].filament_diameter_mm` and `[bounds]`, validates the result and leaves the file untouched on error.
- **Tests added.** Core: `custom_layer_marker_gcode_replaces_firmware_defaults`; UI: `saving_printer_edits_roundtrips_volume_gcode_and_filament`.
- **Docs.** README, `docs/SPEC.md`, `docs/PRINTERS.md` and this roadmap entry.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally. The Printers page edits were not visually checked.

## Roadmap item 3.2: Paintable seam enforcer / blocker brush

`PaintKind` in `crates/slicebear-core/src/paint.rs` now has `SeamPrefer` and `SeamBlock` labels. The slicing entry point passes painted faces to `planner::plan_with_paint`.

- **Core.** `plan_with_paint` filters seam labels and ranks each closed outer-perimeter seam vertex by paint first: painted enforcer, neutral, painted blocker. A blocker wins when a candidate touches both labels. Within the same rank, the selected seam position (`nearest`, `aligned` or `rear`) chooses the vertex. Seam placement runs when seam paint exists even if scarf seams are off. A seam candidate counts as painted when it is within one line width plus 0.1 mm of a painted triangle.
- **Desktop app.** The Paint row adds **Seam enforcer** and **Seam blocker** buttons. They reuse the triangle brush, radius slider, erase mode and Clear paint action. Painted seam faces render blue or purple, and seam brushes do not turn on the support pass. The legend names all four paint colours and yellow seam dots.
- **Layers view.** Closed outer-perimeter paths write `; SEAM: X Y` comments. `ToolpathPreview` parses these points and draws yellow seam markers for the selected layer in both 2D and 3D Layers views.
- **Tests added.** Core: `painted_seam_prefer_and_block_move_the_outer_seam`; pipeline: `painted_seam_prefer_steers_gcode_seam_markers`; UI: `paint_target_maps_support_and_seam_modes`, `parses_seam_markers_from_comments`.
- **Docs.** README, `docs/SPEC.md`, `docs/PRINTERS.md` and this roadmap entry.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally. The brush colours and Layers seam markers were not visually checked.

## Roadmap item 3.1: Planar cut / slice-in-half tool

`CutPlane` and `cut_mesh` in `crates/slicebear-core/src/planar_cut.rs` split a closed manifold mesh along `normal · p = distance`. The plane normal is normalized with its distance, and both output halves are translated so their minimum Z is 0.

- **Core.** `cut_mesh` checks that the input is manifold and that the plane crosses the solid, clips every triangle against both half-spaces, removes tiny fragments, caps each half through `mesh_repair`, and rejects any half that is not watertight. `CutPlane::z(height)` builds a horizontal plane. `cut_mesh_with_options` accepts `CutOptions { dowel_sockets: Option<DowelSockets> }` and leaves the no-socket path unchanged.
- **Dowel sockets.** `DowelSockets` sets `count` (1 through 8 in core), `diameter_mm` and `depth_mm`. The core finds interior socket centers with 1 mm wall clearance, 1 mm spacing between sockets and a symmetric pair for two sockets, validates that both halves have enough material for the depth plus 1 mm bottom wall, and adds matching 32-sided blind cylindrical holes to both cut faces. The top socket loops join the planar cap through the hole-aware `mesh_repair` fill, so both halves stay watertight.
- **Hole-aware capping.** `mesh_repair` now groups coplanar boundary loops and bridges inner hole loops into the outer cap before ear clipping. A hollow tube keeps its bore open on both cut caps instead of getting overlapping disks.
- **Desktop app.** **Planar cut...** is in the Models list context menu, the 3D viewport part menu and the selected-part panel. The dialog has **X mid** / **Y mid** / **Z mid** shortcuts, editable plane normal and distance, a bounds hint and inline errors. **Slice in half** replaces the part with `name (1/2)` and `name (2/2)` halves, repacks the plate, marks the old preview stale, and supports one-step **Undo** and **Redo** (`Restored the uncut part` / `Cut the part again`). The plane is in part coordinates before transforms. Support paint is cleared on cut halves because the clipped cap faces are new. The **Dowel sockets** checkbox adds **Sockets** (1–4), **Diameter** and **Depth** controls; the holes are blind pockets in both cut faces for separate dowel pins, with 1 mm wall and bottom clearance. Errors show inline and leave the dialog open.
- **Tests added.** Core: `z_cut_produces_two_manifold_halves_seated_at_zero`, `oblique_plane_cut_produces_two_manifold_halves`, `hollow_tube_cut_keeps_the_bore_open_and_manifold`, `plane_outside_the_mesh_is_rejected`, `zero_normal_is_rejected`, `z_cut_with_dowel_sockets_makes_matching_manifold_halves`, `one_dowel_socket_is_supported`, `four_dowel_sockets_stay_manifold`, `oblique_cut_with_dowel_sockets_stays_manifold`, `dowel_sockets_reject_bad_parameters`, `dowel_sockets_reject_a_depth_that_breaks_through`, `dowel_sockets_reject_a_small_cross_section`; pipeline: `planar_cut_halves_pack_and_slice_as_two_parts` (with dowel sockets); UI: `cut_plane_span_is_normalized_and_rejects_zero_normal`, `cut_loaded_model_makes_two_manifold_halves_seated_at_zero`, `cut_models_at_replaces_one_part_and_undo_restores_it`, `cut_models_at_rejects_a_plane_outside_the_part_without_changes`, `cut_loaded_model_with_dowel_sockets_adds_blind_pockets`, `cut_options_from_dialog_maps_socket_controls`, `cut_loaded_model_reports_no_room_for_dowel_sockets`.
- **Docs.** README, `docs/SPEC.md`, `docs/PRINTERS.md` and this roadmap entry.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally. The desktop cut dialog was not visually checked.

## Roadmap item 2.4: Overlapping-shell union and polymer/temperature guards

Mesh slice contours now normalize with `geom::normalize_nonzero` and `FillRule::NonZero`. Overlapping closed shells with the same winding add up and fill as one solid union, while holes with opposite winding stay hollow.

- **Polymer guards.** `Polymer::bed_temperature_window_c` and `Polymer::label` join the nozzle temperature window. `config::polymer_temperature_warnings` reports conflicts between `polymer` and `nozzle_temp_c` or `bed_temp_c`, and `SliceReport.warnings` carries them after runtime overrides.
- **Surfaces.** The CLI prints each warning, the Filament editor and Setup filament screen show warnings before slicing, and the Plater notice and **Last slice** panel show them after slicing.
- **Tests added.** Core: `nonzero_normalize_unions_overlapping_closed_rings`, `nonzero_normalize_keeps_opposite_winding_holes`, `overlapping_cubes_slice_as_one_solid_silhouette`, `polymer_temperature_guards_warn_on_mismatch`; pipeline: `polymer_temperature_mismatch_surfaces_a_warning`.
- **Docs.** README, `docs/SPEC.md`, `docs/PRINTERS.md` and this roadmap entry.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally.

## Roadmap item 2.3: Height-range and per-object modifiers

`ZRangeModifier` and `ObjectOverride` live in `slicebear-core` and travel through `Overrides` and `PlanSettings`. `ZRangeModifier` sets `z_min_mm`, `z_max_mm` and optional `layer_height_mm`, `perimeters` and `infill_density`. `ObjectOverride` sets `object` and optional `perimeters` and `infill_density`.

- **Core.** Z-band layer heights change the generated slice planes. The planner resolves Z-band walls and infill per layer, then applies per-part overrides on top by clipping raw layers to each part hull and replacing that part's paths. Validation rejects invalid ranges, heights, wall counts, densities, part indexes and duplicate part overrides.
- **Desktop app.** The selected-part panel has a collapsible **Modifiers** drawer with per-object perimeter/infill toggles and a plate-wide height-band list (**Add height band**, Z range, layer height, perimeters, infill). Modifiers are saved per plate, mark the slice stale on edits, and go into the slice request.
- **Tests added.** Core: `layer_planes_use_the_z_range_layer_height_inside_the_band`, `modifier_validation_rejects_bad_bands_and_parts`, `z_range_modifiers_change_walls_and_infill_in_the_matching_band`, `object_override_changes_only_the_matching_part`; pipeline: `z_range_and_object_overrides_slice_a_two_part_plate`; UI: `object_override_normalizes_and_drops_empty_values`.
- **Docs.** README, `docs/SPEC.md` and this roadmap entry.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally.

## Roadmap item 2.2: Interactive move scrubber and role time/mass breakdown

`RoleCategory` and `RoleStats` in `crates/slicebear-core/src/gcode.rs` split `Stats.print_seconds`, `filament_mm` and `filament_g` into six buckets: `outer_wall`, `inner_wall`, `infill`, `solid`, `support` and `travel`. Every emitter time and filament addition goes through `add_role_time` or `add_role_filament`, and `finish_estimate` fills role grams.

- **Desktop app.** The **Layers** view has a **Move** row under the layer slider with Prev/Next buttons, a move slider, `Move x / N`, the move label and length in mm. The selected segment is drawn with a bright yellow highlight and a nozzle marker at its end in flat 2D, CPU 3D and GPU 3D. The move cursor resets on layer, preview and plate changes. The **Last slice** sidebar shows a **Time & filament by role** card with swatch, percent, duration and grams.
- **Legend carry-over.** The role legend always lists **Bridge infill**, and the footer shows the Bridge swatch. The planner test `bridge_sampling_cost_stays_small_on_dense_solid_paths` measures synthetic bridge-marking cost (6.5 ms for 40,000 path checks in the local debug run); `slices_the_bundled_100mm_cube_on_bearpole` records slice time (2.31 s in the local debug run).
- **Tests added.** Core: `role_breakdown_sums_to_total_time_and_filament`, `role_categories_map_every_toolpath_role_and_key`, `bridge_sampling_cost_stays_small_on_dense_solid_paths`; UI: `move_labels_and_lengths_follow_the_segment_kind`, `bridge_paths_are_counted_and_named_for_the_legend`, `move_cursor_steps_clamps_and_resets_when_the_layer_changes`.
- **Docs.** README, `docs/SPEC.md` and this roadmap entry.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally.

## Roadmap item 2.1: Pause & manual filament color change at layer

`LayerMarker` and `LayerMarkerKind` (`Pause`, `FilamentChange`) live in `slicebear-core` and travel through `Overrides.layer_markers` and `GcodeInput.markers`. The pipeline sorts and deduplicates markers, rejects out-of-range layers, and writes a `; layer markers:` header line.

- **Emitter.** Immediately after `; LAYER:<n>`, a marker block closes any open object, retracts if needed, lifts to safe Z (clamped to the machine envelope), parks at `target_center()`, waits with `M400`, emits `PAUSE` on Klipper or `M0` (pause) / `M600` (color change) on Marlin, restores `G90`/`M83`, moves over the first path point, and leaves `set_layer` to lower the nozzle. `; PARK:` and `; RESUME:` comments record the safe park/resume state.
- **CLI.** `--pause-at <layer>` and `--color-change-at <layer>` are repeatable, zero-based, and match the `; LAYER:<n>` index. Repeated values are sorted and deduplicated.
- **Desktop app.** The Plater keeps markers per plate, saves/restores them on plate switch, clears them on repack or model changes, and marks the slice stale when a marker changes. The **Layers** view has **Pause here** / **Color change here**, jump/remove chips, and orange/cyan marker ticks on both the vertical and horizontal scrub bars.
- **Tests added.** Core gcode: `layer_markers_emit_klipper_pause_and_color_change_at_exact_layers`, `layer_markers_emit_marlin_m0_and_m600_at_exact_layers`; pipeline: `layer_markers_land_at_requested_layer_boundaries_and_reject_out_of_range`; CLI: `the_layer_marker_flags_parse_repeated_layers`; UI: `layer_marker_helpers_sort_deduplicate_and_remove`.
- **Docs.** README, `docs/PRINTERS.md`, `docs/SPEC.md` and this roadmap entry.
- **Checks.** fmt, clippy with `-D warnings`, and workspace tests passed locally.

## Roadmap item 1.2: Split to objects

`7f6461c` is on `main` and pushed. It finishes roadmap item 1.2 and includes the manual-repair notice fix.

- **Core.** `split_components(mesh)` in `mesh_repair.rs` reuses the repair connected-component topology. It returns one `Mesh` per shell, ordered by the first triangle in the input, and keeps the original triangle coordinates. It is exported from `slicebear-core` and as `Mesh::split_components`. `split_components_indexed` also returns the source triangle indices for each piece.
- **Desktop app.** **Split to objects** is in the Models list context menu and the 3D viewport right-click menu. It replaces one model with numbered pieces (`name (1/N)`), keeps support paint on each piece, and supports one-step **Undo** and **Redo** (Ctrl+Z / Ctrl+Y), as do remove and clear.
- **Repair notice fix.** Manual mesh repair now replaces a stale load error notice with the repair summary.
- **Tests added.** Core: `split_components_separates_disjoint_shells_in_input_order`, `split_components_keeps_a_single_shell_whole`. Pipeline: `split_components_separates_multi_body_mesh_and_packs_cleanly`. UI: `split_loaded_model_keeps_geometry_and_paint`, `split_models_replaces_one_part_and_undo_restores_it`, `model_undo_and_redo_round_trip_remove_and_clear`, `split_models_ignores_a_single_shell`.
- **Checks.** A headless run on a virtual display checked the `OK` / `! Mesh` / `Repaired` badges, both repair paths, and the **Auto-repair meshes** toggle. CI run [49591685214](https://github.com/Aureustaur/SliceBear/actions/runs/49591685214) passed all jobs.

## Roadmap item 1.5: Export repaired or split STL

`Mesh::binary_stl` and `Mesh::write_binary_stl` in `mesh.rs` write deterministic binary STL. The export uses a fixed 80-byte header, preserved triangle order, winding-based normals, little-endian f32 values and zero attribute bytes. The same mesh always produces the same bytes.

- **Desktop app.** **Export STL...** is in the Models list context menu and the part right-click menu. It opens the shared export prompt, filters the file browser to `.stl`, adds the `.stl` extension when missing, and reports export errors in the prompt. When the part is packed, it exports the current placed and transformed mesh; otherwise it exports the repaired or split source mesh.
- **CLI.** `slicebear repair <in> -o <out>` loads STL, OBJ or 3MF, runs the same repair pass as slicing, prints the model, repair and output summary, and writes a binary STL. Optional 3MF export is not included.
- **Docs.** README, `docs/PRINTERS.md` and `docs/SPEC.md` describe the repair command, the export action and the deterministic binary format.
- **Tests added.** Core: `binary_stl_export_is_deterministic_and_round_trips`. CLI: `the_repair_command_parses_input_and_output`, `repair_command_writes_a_manifold_binary_stl`. UI: `stl_export_target_adds_stl_and_writes_a_manifold_mesh`, `stl_export_name_uses_a_clean_split_label`.
- **Checks.** fmt, clippy with `-D warnings`, and the workspace tests passed locally.

## Roadmap item 1.4: XY hole, XY contour and elephant-foot compensation

`[print]` in `config.rs` adds `xy_hole_compensation_mm` and `xy_contour_compensation_mm` in `-1 .. 1` mm and validates `elephant_foot_compensation_mm` in `0 .. 1` mm. Positive hole compensation enlarges holes; positive contour compensation enlarges outer contours. `geom::offset_outer_and_holes` offsets outer contours and holes independently and keeps a shape's original outline if an offset would erase it.

- **Planner.** XY compensation applies on every layer. Elephant-foot compensation applies to the first printed layer only, insetting outer walls and expanding holes. Overhang classification uses the XY-compensated contours without the first-layer inset so normal edges do not become false overhangs.
- **CLI and desktop app.** `Overrides` carries all three values. CLI flags are `--xy-hole-compensation`, `--xy-contour-compensation` and `--elephant-foot-compensation`. The Print Settings page has matching sliders with validation, reset and profile save support.
- **Tests added.** Core: `outer_and_hole_offsets_are_independent`, `hole_offset_grows_the_hole_without_moving_the_outer_contour`, `an_offset_that_would_erase_a_thin_part_keeps_it`, `xy_compensation_moves_outer_contours_and_holes_independently`, `elephant_foot_compensation_expands_first_layer_holes_only`, `compensation_settings_are_validated`. CLI: `the_compensation_flags_parse_positive_and_negative_values`. UI: the print-save test checks all three keys.
- **Checks.** fmt, clippy with `-D warnings`, and the workspace tests passed locally.

## Roadmap item 1.3: Mirror and non-uniform scale

`PartTransform` in `crates/slicebear-ui/src/transform.rs` now has `scale_xyz: [f64; 3]` and `mirror: [bool; 3]`. Mirror and scale act on the local axes before rotation, then rotation applies X, Y, Z. `transformed_part` flips triangle winding when an odd number of axes are mirrored, so normals, overhang sampling and signed volume stay outward.

- **Desktop app.** The Transform panel has Scale X/Y/Z fields with a **Lock uniform scale** toggle (on by default) and **Mirror X / Y / Z** toggles. The viewport right-click menu has **Mirror X / Y / Z** actions. The scale gizmo scales all three axes, and its drag readout shows separate percentages when the scales differ.
- **Tests added.** `non_uniform_scale_changes_each_axis_before_rotation`, `mirror_flips_winding_only_for_an_odd_number_of_axes`.
- **Checks.** fmt, clippy with `-D warnings`, and the workspace tests passed locally.

## Release v1.24.0

Tag `v1.24.0` adds the work after `v1.23.0`: roadmap items 1.2–1.5, 2.1–2.4, 3.1–3.5, 4.1–4.2, plus common printer settings.

- **Part preparation.** Split to objects, Mirror X/Y/Z, per-axis scale, XY hole/contour and elephant-foot compensation, deterministic binary STL export/`slicebear repair`, planar cut with optional dowel sockets, overlapping-shell union and polymer/temperature warnings.
- **Print control and projects.** Layer pause/color-change markers, interactive move scrubber with role time and mass breakdown, height-range and per-object modifiers, seam enforcer/blocker paint with seam markers, 3MF project save/load and the viewport measurement caliper.
- **Surface and profiles.** Fuzzy skin, gradual infill, bridge flow ratio, verified overhang controls, and Printers-page editing for build volume, filament diameter and custom Start/End/Pause/Filament-change G-code.
- **BenchBear.** Opt-in print-job logging on send, spool stock preflight warning and optional completion sync that marks logged jobs done when Moonraker or OctoPrint reports completion.
- **Docs and release metadata.** README, ROADMAP, SPEC, PRINTERS, CHANGELOG and the release-note generator are updated for v1.24.0 and the Linux/Windows release matrix.
- **Checks.** fmt, clippy with `-D warnings`, workspace tests, and the release metadata check passed locally before the tag. Desktop UI changes were not visually checked. Completion polling was tested with scripted printer states, not live hardware.

## Release v1.23.0

Tag `v1.23.0` adds:

- **Native 3D mesh diagnostics and auto-repair.** `slicebear-core/src/mesh_repair.rs` runs a deterministic five-pass pipeline: weld micro-crack vertices (`5e-5` mm), remove degenerate/duplicate triangles, propagate consistent winding, fill boundary holes (tri/quad/ear-clipped polygons), and orient closed shells outward. Clean manifolds take a no-op fast path and keep byte-identical G-code.
- **Repair before plate metadata.** `slice_mesh`, `slice_packed`, `slice_plate` and `slice_plate_painted` repair geometry before merging parts and building object bounds and painted faces. Unfixable defects are reported instead of hidden.
- **CLI.** `--no-repair` skips the pass; the post-slice report prints the repair summary (`repaired   ...`) or the remaining mesh issues.
- **Desktop app.** Models list health badges (`OK` / `Repaired` / `! Mesh`), **Repair mesh** in the right-click part menu (warns when support paint is cleared), and **Auto-repair meshes** in Quick settings, Settings and saved UI preferences.

### Code review fixes in this release

- `repair()` no longer reports applied changes when it returns the input untouched (all-degenerate mesh).
- Plate slices repair each part before `objects::from_parts` and painted-face capture, so object tags and paint match the sliced geometry.
- Non-manifold or otherwise unfixable meshes now surface diagnostics in the CLI report and slice `SliceReport.mesh_repair` instead of falling silent.
- Concave quad/polygon hole caps always ear-clip; the fan fallback is limited to convex loops so it cannot emit overlapping or outside caps.
- Manual UI repair warns when it clears support paint.
- Added pipeline tests: broken-cube heal, `--no-repair` opt-out, clean-mesh byte-identical output, and plate repair preserving object tags.

Since v1.21.0 (in v1.22.0): added runtime per-spool calibration overrides in `slicebear-core`, pre-slice overhang heatmap (`H`), right-click part context menu, ~140 ms cubic-ease camera transitions, streamlined Slice → Save to Drive / Send to Printer footer (removing automatic save-to-path output), and per-machine filament spool calibration (`[spools.machines.<machine_id>]`) synced with BenchBear `v1.9.0`.
Since v1.19.0 (in v1.21.0): overhauls first-layer reliability, organic tree supports, and solid skin backing; adds the Printer × Material best-practices matrix (`docs/BEST_PRACTICES.md`); upgrades the 3D viewport with GPU rendering, interactive transform gizmos, smart plate packing, and a circular 6-axis 3D orientation gizmo.

## Release v1.22.0

Tag `v1.22.0` is on `c57bd2c` and pushed ([v1.22.0](https://github.com/Aureustaur/SliceBear/releases/tag/v1.22.0)). Adds:

- **Per-machine filament spool calibration & BenchBear sync.** Stores spool defaults plus `[spools.machines.<machine_id>]` overrides in `filament.toml`, applies them at runtime in `slicebear-core` `Overrides`, adds a **Printer scope** selector in the **Spools** editor and `Spool tuning (<machine_id>)` indicator in the Plater sidebar, and writes Calibrate / Quick Tune results to the active spool + printer scope.
- **Streamlined Slice → Save to Drive / Send to Printer.** Stages slices in a managed temp directory and replaces auto-save-to-path with **Slice** → **Slice again**, **Send and print immediately**, **Save to Drive**, and **Send to Printer**.
- **Model viewport & overhang heatmap.** Adds the pre-slice **Overhangs** heatmap (`H`), right-click part menu, and smooth ~140 ms cubic-ease camera transitions.

## Release v1.21.0

Tag `v1.21.0` is on `95c810d` and pushed ([v1.21.0](https://github.com/Aureustaur/SliceBear/releases/tag/v1.21.0)). Delivers the first-layer reliability overhaul, organic tree supports & solid skin updates, Printer × Material starting best practices (`docs/BEST_PRACTICES.md`), GPU 3D viewport with interactive gizmos, and the circular 6-axis orientation gizmo.

## Release v1.19.0

Tag `v1.19.0` is on `a66d91d` and pushed. The release workflow run
[49072332694](https://github.com/Aureustaur/SliceBear/actions/runs/49072332694)
passed tests on Rust 1.88 and stable, built Linux x86_64, macOS aarch64 and
Windows x86_64, and published
[v1.19.0](https://github.com/Aureustaur/SliceBear/releases/tag/v1.19.0).
The page has the three archives and their SHA256 files. The release adds the
Setup & Tune guide, labels the shipped profiles as examples, and syncs the
Bearpole calibration.

## This batch: roadmap done, example profiles and the Bearpole sync

`7c886cc` is on `main` and pushed. The same 15-commit batch finishes roadmap
items 5 to 10.

- **Bearpole calibration sync.** The shipped profile takes the active
  calibration: `max_z_mm` 336.999 mm, `cone_start_z_mm` 298.024 mm, tower
  endstops 338.423 / 338.110 / 336.999 mm and a 14.1 mm3/s flow cap. The
  machine, calibration, pipeline and UI tests follow the new numbers, and the
  README flow cap follows too.
- **Example profiles.** The two shipped profiles, the README and the docs now
  call Bearpole and 3DLS examples only. The app shows "Shipped example profile"
  under the machine picker while the active file matches the build; a save
  removes the line. A headless run on a virtual display checked both states.
- **Config-folder docs.** The README lists the order the desktop app uses:
  `SLICEBEAR_CONFIG_DIR`, `./configs`, `configs` next to the binary,
  `$XDG_DATA_HOME/slicebear/configs` (or `~/.local/share/slicebear/configs`),
  then the build-tree fallback.
- **Roadmap finish.** Items 5 to 10: split fan counters, the release metadata
  check, `--no-supports`, the tree-key table, the `status.md` removal and the
  shared config test helper.

The push ran GitHub Actions. The installed UI build has the new profile and the
example marker.

## This batch: v1.18.2, Moonraker ready wait and the Bearpole sync

Two changes ship in v1.18.2, after the v1.16.0 follow-ups above.

- **Moonraker ready wait.** `de921dc` makes a send with auto-start poll
  `/printer/info` until klippy reports ready, and only then calls
  `/printer/print/start`. Before, the start could race a restart or a firmware
  retry.
- **Bearpole SAVE_CONFIG sync.** `1dd3b7c` takes the new tower endstops
  (338.298 / 337.985 / 336.874 mm), so `max_z_mm` is 336.874 and
  `cone_start_z_mm` is 297.899. The PLA baseline caps flow at 13.5 mm3/s and
  gives the VESC CPAP turbine 650 ms to spin up. The calibration flow tower now
  starts at 8.0 and ends at 16.0 for that limit. The machine, calibration,
  pipeline and UI tests follow the new values.

`main` and the tag `v1.18.2` are pushed (`de921dc..c3d877b`). The local install was
refreshed from `target/release` before the tag.

## This batch: v1.16.0, fan fixes and the polymer picker

The PrusaSlicer parser read `cooling = 0` as "no part cooling" and wrote a 0-0 fan
band, so imported PETG printed with the fan off; the band is now read either way,
and `bridge_fan_speed = 0` means "no separate bridge speed" instead of "no air at a
bridge". Bridge marking only tested the points of a solid infill path, and a
scanline keeps its points on the supported rim, so no path was ever marked and
`bridge_fan_pct` never reached the G-code; the marking now samples the middle of
every segment, needs 0.4 mm of open air, and the fan takes the bridge value on the
run that crosses the air. The Filaments page has a Polymer row (PLA, PETG, ABS /
ASA, TPU) that writes into the base `[materials.<id>]` table, never into a machine
override.

## After v1.16.0

Four follow-ups are done, each in its own commit.

- **Bridge fan test.** `a_bridge_prints_the_bridge_fan_value` lowers the PLA
  bridge fan to 60 % on a copy of the config and checks that every bridge
  section prints `M106 S153`. It fails when `path_fan` ignores the bridge flag:
  the run then shows the layer fan, S127 on that layer.
- **Bridge fan hold.** After a span the fan stays at the bridge value for up to
  1 s, so the blower does not drop and spin up again between neighbours. A cap
  on a stem went from 64 fan commands to 6. The tunnel's 18 spans print one
  after another, so its fan commands do not change.
- **Cooling warning.** The importer adds a caution when the vendor profile has
  `cooling = 0` and keeps a fan band, and names the band. The reference bundle
  notes Lion PETG at 30-100 % and Lion ABS at 0 %.
- **Bridge rule in the docs.** `docs/PRINTERS.md` states solid infill only, the
  0.4 mm minimum and the 1 mm roof result, and that a vendor
  `bridge_fan_speed = 0` means the maximum.

Bridge result: a 1 mm roof over a tunnel prints one span, because only the strip
over the gap is solid and its lines start on the rim. A 0.6 mm roof on the same
tunnel prints 18 spans. The bridge check still needs a solid path that touches
supported material.

## This batch: v1.15.0, the importer ships

`slicebear-import` now reaches every install: it is in the release archives and in
`scripts/install-local.sh`, and the desktop app's Printers tab runs an import in
process, writes into the active config directory and lists every note. A new test
holds imported machine TOML to the rule that no SliceBear-only key may be written,
and it fails when the emitter writes one. The melt model takes the polymer from the
material (`polymer` in `materials.toml`: `pla`, `petg`, `abs_asa`, `tpu`) for the
thermal reservoir, the dynamic temperature window and the calibration flow tower.
By decision the two reference profiles still carry no `[traits]`, so the Stage 11-12
passes stay off until the Mod Wizard measures the hardware.

## This batch: per-island Auto infill (v1.14.0)

`InfillPattern::Auto` now reaches `planner::plan` and is solved per island on each
layer: thin ribs (effective width <= 4.5 bead widths) get `Rectilinear` turned to the
principal angle; arms (aspect >= 2.2 or width <= 8 beads) get `CrossHatch` on that angle;
bulk cores (>= 400 mm2, aspect < 1.8) get `AdaptiveCubic`, or `Lightning` on the draft
preset; the rest get `Gyroid`. Every layer writes one `; AUTO_INFILL:` comment. The
100 mm cube at `functional --infill-pattern auto` produced 493 summaries with cubic,
gyroid and crosshatch all chosen. The desktop app offers `Auto` first in the Print Settings
pattern list, and the CLI accepts `--infill-pattern auto`.

## After v1.14.0: the importer is in the workspace

`crates/slicebear-import` is now the fourth workspace member, so the root fmt,
clippy and test commands cover it. It had stopped compiling because the config
schema grew: ten initializers in `reconcile.rs` were missing fields, and three
clippy lints were also there. Each new field takes the value a profile gets when
it omits the key, so an imported profile stays silent about what the vendor
bundle does not describe. Its 17 tests pass, and a real import of
`reference/PrusaSlicer_config_bundle_wake-v2.ini` with
`--klipper reference/printer_updated-v2.cfg` reports 3 machines and 6 materials.
`scripts/package-release.sh` now copies three binaries by name, and the release
workflow starts `slicebear-import` from the unpacked archive, so the next tag is
the first whose downloads carry the importer.

## What the project is

SliceBear is a deterministic slicer in Rust. It turns STL, OBJ and 3MF meshes into
G-code for any machine you describe in TOML: delta or Cartesian, Klipper or Marlin.
The core (`slicebear-core`) has no GUI code, so the command line (`slicebear`) and the
desktop app (`slicebear-ui`) use the same pipeline. All work is local; there is no
account, no network call and no telemetry.

Phases 1 to 3 are done: core and CLI, adaptive slicing and dispatch, and the native
desktop app with placement. Phase 4 supports are implemented: overhang
classification, collision-aware tree regions, contact pads, contact roofs, and paint
enforcers and blockers. Stages 9 to 12 are implemented and opt-in: firmware
introspection and drift, the `[traits.*]` hardware schema, and the physics solver
pipeline. Physical print validation remains.

## The v1.13.0 batch

A usability and accessibility pass over the desktop app, plus the core fixes found
in the review of v1.12.1.

- **Light theme.** The logo wordmark, muted text and disabled labels follow the
  theme palette, so the light theme is readable. The logo has a light variant.
- **Accessibility.** Screen-reader bridge, a text scale, a second cue on painted
  faces, and the printer error shown inline instead of only in a tooltip.
- **Save scope.** Each settings page names the file and section it writes, keeps a
  `.bak` copy and validates the profile. A new profile refuses an id that exists.
- **Settings.** Each card shows the common rows first, folds the rest behind
  **Advanced**, has **Reset**, and the pages can be searched.
- **Shortcut sheet.** **F1** lists every shortcut, from the same table the key
  handler reads.
- **Slice again.** The primary footer action stays after a slice. Export and Send
  are secondary, and Send is disabled while the printer is offline.
- **Wording and units.** One save verb, `°C`, `mm³/s`, `°` and `mm²`, and save or
  error messages on all four tabs.
- **Clean start.** A restored session no longer shows an unsaved marker before an
  edit.
- **Core.** Weld-time flow reaches the extrusion or is removed, preset blocks are
  validated even when the base profile is not, a broken profile is reported instead
  of dropped, and the orientation order is deterministic.
- **Docs.** README, SPEC, PRINTERS and CHANGELOG describe the real shortcuts, the
  real schema (`[seam]`, `[probe]`, `[traits]`) and the real dispatch targets.

## Checks

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
bash scripts/check-release-metadata.sh
```

v1.23.0 tree: **539** tests in 12 suites (11, 324, 12, 4, 61, 2, 5, 0, 12, 6, 102, 0; no doc tests). fmt, clippy with `-D warnings`, the workspace tests, the release metadata check, and the local install all passed before the tag.

v1.24.0 tree: **638** tests in 13 suites (15, 382, 12, 4, 67, 2, 5, 0, 12, 6, 133, 0, 0; no doc tests). fmt, clippy with `-D warnings`, workspace tests and the release metadata check passed before the tag.

The metadata check also compares the README badge, the README intro line and the
four workspace entries in `Cargo.lock` with the version in `Cargo.toml`.

Last full run before this batch (v1.12.1 tree): fmt clean, clippy clean, 397 tests
pass in 7 suites (8, 258, 11, 4, 53, 2, 61; no doc tests). The release metadata
check failed on that tree because it had no `## v1.12.1` section.

Test count for the v1.13.0 tree: **408**. This file was written while other edits to
the same tree were still in progress, so no test run from that moment describes the
finished batch. The final run is recorded in the commit message and the release
notes.

v1.16.0 tree: **435** tests in 11 suites (8, 267, 11, 4, 53, 2, 5, 0, 10, 6, 69; no
doc tests). fmt, clippy with `-D warnings`, the release metadata check, a `--locked`
release build and the unpacked Linux archive all passed before the tag.

v1.18.2 tree: **447** tests in 13 suites; no doc tests. fmt, clippy with
`-D warnings`, the release metadata check (`GITHUB_REF_NAME=v1.18.2`), a `--locked`
release build and the install to `~/.local/bin` all passed before the tag. The tag
and the branch are pushed.

Post-roadmap tree (`7c886cc`): **457** tests in 13 suites; no doc tests. fmt,
clippy with `-D warnings`, the release metadata check and `git diff --check` all
passed. The branch is pushed; no tag was made.

## Install on this machine

- `~/.local/bin/slicebear` is the command line binary; the auto-installer keeps it
  current.
- `~/.local/bin/slicebear-ui` is the desktop app; the launcher entry
  `~/.local/share/applications/slicebear.desktop` starts it.
- `/usr/local/bin/slicebear` is a symbolic link to `~/.local/bin/slicebear`, so the
  system copy cannot go stale. It needs root only if the link itself changes.
- A user service (`slicebear-local-install.path`) watches
  `target/release/slicebear` and `target/release/slicebear-ui`. A finished build is
  copied within a few seconds.
- The global git hook (`~/.config/git/hooks/post-commit`) calls
  `scripts/install-local.sh`, so a commit also updates both copies. There is no
  hook in the repository's own `.git/hooks`; the global hook covers every repo.
- `scripts/auto-install.sh status` shows the state. `pause` and `resume` hold and
  restart automatic installs. The log is
  `~/.local/state/slicebear/auto-install.log`.

## Open issues

1. Physical validation. No support, paint or sequential print has been made. The
   contact-pad fix is checked on G-code from two parts only.
2. One support part. The rim and bare numbers come from the Lion part. A second
   model with a different overhang profile would show whether the gain holds.
3. Narrow strips. Per-point widths cut the under-0.15 mm bare share from 37.8 % to
   17.5 %. A bead thinner than 0.12 mm is not printable, so some strips cannot be
   covered.
4. (decided) `[traits]` stays out of the example profiles, so the Stage 11-12
   passes stay off for Bearpole and 3DLS. The values that drive them are not
   measured on either machine, and the table is the master switch, so one guessed
   value would turn the whole pipeline on for every print. The Mod & Hardware
   Physics Wizard measures them. The melt model now takes the polymer from the
   material (see `polymer` in `materials.toml`), so a profile that does add
   `[traits]` models PETG as PETG.
5. Model view artifact. A plain 100 mm cube shows dark jagged lines across its
   faces in the 3D preview, in both themes. It looks like damage on the part. The
   cause is not found yet; check the depth and edge drawing path.
6. (resolved) `slicebear-import` is now a workspace member and compiles against
   the current schema. See the section above.
7. Two test homes. Four roof tests drive `plan()` and stay in `planner.rs`; four
   call the roof functions and live in `roof.rs`. Decide which file owns roof
   behaviour before the next roof change.
8. (resolved) Old status file. `status.md` is removed, with its `.gitignore`
   line; this file is the only record.

Resolved: the `roof.rs` to `planner.rs` import cycle. `roof.rs` now takes
`chain_segments` from `infill.rs`.

## Next steps

`ROADMAP.md` holds the ranked list. All ten ranked items are done and committed.

The hardware validation work (painted support print, sequential print on the
3DLS, calibration write-back) stays in the "Later" part of `ROADMAP.md` and in
the open issues above.

## Standing rules

- Commit only when the owner asks. Never stage the untracked STLs in `tests/`
  or `reference/`.
- Run fmt, clippy with `-D warnings`, and the workspace tests before a commit.
- Keep a change only if it helps the measured result, or if it changes no output
  (a refactor).
- Write in short, simple English.
- The commit message footer is stripped by the owner's global git hook, so commits
  carry no AI attribution line.

## Commands

```bash
# slice the reference part
slicebear slice --machine bearpole --material pla --preset functional \
  --supports --adaptive -o /tmp/x.gcode "tests/Lion Effector OG rods - 75mm.STL"

# force tree supports off when the profile has them on
slicebear slice part.stl --no-supports -o /tmp/part.gcode

# sequential printing needs one object per part; pack the plate in the desktop app.
# A single CLI model can also run with --sequential.
slicebear slice part.stl --sequential -o /tmp/part.gcode

# write a measured temperature back to the profile
slicebear calibrate temp --machine bearpole --material pla --result 215 \
  -o /tmp/tower.gcode

# update the local install now, or hold it
scripts/install-local.sh
scripts/auto-install.sh pause
scripts/auto-install.sh resume
scripts/auto-install.sh status
```
