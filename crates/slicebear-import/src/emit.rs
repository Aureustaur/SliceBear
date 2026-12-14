//! Clean TOML formatter and safe `materials.toml` merger.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use slicebear_core::config::{
    BoundShape, Firmware, Kinematics, MachineProfile, Material, MaterialLibrary, MaterialOverride,
    MaterialPrint, Polymer,
};

use crate::error::{ImportError, Result};
use crate::model::{ImportedBundle, ImportedMaterial, WriteOptions, WriteSummary};

pub fn format_machine_toml(profile: &MachineProfile, sources: &[String]) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "# Imported into SliceBear from: {}",
        if sources.is_empty() {
            "external profile".to_string()
        } else {
            sources.join(", ")
        }
    );
    let _ = writeln!(
        s,
        "# All units are millimetres, seconds and degrees Celsius.\n"
    );

    let m = &profile.machine;
    let _ = writeln!(s, "[machine]");
    let _ = writeln!(s, "id = {}", toml_str(&m.id));
    let _ = writeln!(s, "name = {}", toml_str(&m.name));
    let _ = writeln!(
        s,
        "kinematics = {}",
        toml_str(match m.kinematics {
            Kinematics::Delta => "delta",
            Kinematics::Cartesian => "cartesian",
        })
    );
    let _ = writeln!(
        s,
        "firmware = {}",
        toml_str(match m.firmware {
            Firmware::Klipper => "klipper",
            Firmware::Marlin => "marlin",
        })
    );
    let _ = writeln!(s, "nozzle_diameter_mm = {}", fmt_f(m.nozzle_diameter_mm));
    let _ = writeln!(
        s,
        "filament_diameter_mm = {}",
        fmt_f(m.filament_diameter_mm)
    );
    let _ = writeln!(s, "extrusion_width_mm = {}", fmt_f(m.extrusion_width_mm));
    let _ = writeln!(
        s,
        "first_layer_extrusion_width_mm = {}",
        fmt_f(m.first_layer_extrusion_width_mm)
    );
    let _ = writeln!(
        s,
        "first_layer_height_mm = {}",
        fmt_f(m.first_layer_height_mm)
    );
    let _ = writeln!(s, "min_layer_height_mm = {}", fmt_f(m.min_layer_height_mm));
    let _ = writeln!(
        s,
        "max_layer_height_mm = {}\n",
        fmt_f(m.max_layer_height_mm)
    );

    let b = &profile.bounds;
    let _ = writeln!(s, "[bounds]");
    match b.shape {
        BoundShape::DeltaCone => {
            let _ = writeln!(s, "shape = \"delta_cone\"");
            if let Some(v) = b.bed_radius_mm {
                let _ = writeln!(s, "bed_radius_mm = {}", fmt_f(v));
            }
            let _ = writeln!(s, "max_z_mm = {}", fmt_f(b.max_z_mm));
            if let Some(v) = b.delta_radius_mm {
                let _ = writeln!(s, "delta_radius_mm = {}", fmt_f(v));
            }
            if let Some(v) = b.arm_length_mm {
                let _ = writeln!(s, "arm_length_mm = {}", fmt_f(v));
            }
            if let Some(v) = b.cone_start_z_mm {
                let _ = writeln!(s, "cone_start_z_mm = {}", fmt_f(v));
            }
            if let Some(v) = b.cone_top_radius_mm {
                let _ = writeln!(s, "cone_top_radius_mm = {}", fmt_f(v));
            }
            if let Some(t) = &b.towers {
                let _ = writeln!(s, "\n[bounds.towers]");
                let _ = writeln!(s, "a_angle_deg = {}", fmt_f(t.a_angle_deg));
                let _ = writeln!(s, "b_angle_deg = {}", fmt_f(t.b_angle_deg));
                let _ = writeln!(s, "c_angle_deg = {}", fmt_f(t.c_angle_deg));
                let _ = writeln!(
                    s,
                    "a_position_endstop_mm = {}",
                    fmt_f(t.a_position_endstop_mm)
                );
                let _ = writeln!(
                    s,
                    "b_position_endstop_mm = {}",
                    fmt_f(t.b_position_endstop_mm)
                );
                let _ = writeln!(
                    s,
                    "c_position_endstop_mm = {}",
                    fmt_f(t.c_position_endstop_mm)
                );
            }
            let _ = writeln!(s);
        }
        BoundShape::Box => {
            let _ = writeln!(s, "shape = \"box\"");
            if let Some(v) = b.bed_x_mm {
                let _ = writeln!(s, "bed_x_mm = {}", fmt_f(v));
            }
            if let Some(v) = b.bed_y_mm {
                let _ = writeln!(s, "bed_y_mm = {}", fmt_f(v));
            }
            let _ = writeln!(s, "max_z_mm = {}\n", fmt_f(b.max_z_mm));
        }
    }

    let mo = &profile.motion;
    let _ = writeln!(s, "[motion]");
    let _ = writeln!(s, "max_speed_xy_mm_s = {}", fmt_f(mo.max_speed_xy_mm_s));
    let _ = writeln!(s, "max_speed_z_mm_s = {}", fmt_f(mo.max_speed_z_mm_s));
    let _ = writeln!(
        s,
        "max_print_speed_mm_s = {}",
        fmt_f(mo.max_print_speed_mm_s)
    );
    let _ = writeln!(s, "travel_speed_mm_s = {}", fmt_f(mo.travel_speed_mm_s));
    let _ = writeln!(s, "max_accel_mm_s2 = {}", fmt_f(mo.max_accel_mm_s2));
    let _ = writeln!(s, "allow_z_hop = {}", mo.allow_z_hop);
    let _ = writeln!(s, "z_hop_mm = {}\n", fmt_f(mo.z_hop_mm));

    let sp = &profile.speeds;
    let _ = writeln!(s, "[speeds]");
    let _ = writeln!(s, "perimeter_mm_s = {}", fmt_f(sp.perimeter_mm_s));
    let _ = writeln!(
        s,
        "external_perimeter_mm_s = {}",
        fmt_f(sp.external_perimeter_mm_s)
    );
    let _ = writeln!(s, "infill_mm_s = {}", fmt_f(sp.infill_mm_s));
    let _ = writeln!(s, "solid_infill_mm_s = {}", fmt_f(sp.solid_infill_mm_s));
    let _ = writeln!(s, "first_layer_mm_s = {}\n", fmt_f(sp.first_layer_mm_s));

    let ex = &profile.extruder;
    let _ = writeln!(s, "[extruder]");
    let _ = writeln!(s, "drive_type = {}", toml_str(&ex.drive_type));
    let _ = writeln!(s, "model = {}", toml_str(&ex.model));
    let _ = writeln!(
        s,
        "max_volumetric_flow_mm3_s = {}",
        fmt_f(ex.max_volumetric_flow_mm3_s)
    );
    let _ = writeln!(s, "base_retract_mm = {}", fmt_f(ex.base_retract_mm));
    let _ = writeln!(s, "retract_speed_mm_s = {}", fmt_f(ex.retract_speed_mm_s));
    let _ = writeln!(
        s,
        "retract_min_travel_mm = {}",
        fmt_f(ex.retract_min_travel_mm)
    );
    let _ = writeln!(
        s,
        "retract_on_crossing_only = {}\n",
        ex.retract_on_crossing_only
    );

    let co = &profile.cooling;
    let _ = writeln!(s, "[cooling]");
    let _ = writeln!(s, "type = {}", toml_str(&co.cooling_type));
    let _ = writeln!(s, "min_spin_floor_pct = {}", fmt_f(co.min_spin_floor_pct));
    let _ = writeln!(s, "max_power_cap_pct = {}", fmt_f(co.max_power_cap_pct));
    let _ = writeln!(s, "overhang_boost_pct = {}\n", fmt_f(co.overhang_boost_pct));

    let pr = &profile.print;
    let _ = writeln!(s, "[print]");
    let _ = writeln!(s, "top_solid_layers = {}", pr.top_solid_layers);
    let _ = writeln!(s, "bottom_solid_layers = {}", pr.bottom_solid_layers);
    let _ = writeln!(s, "infill_overlap_pct = {}", fmt_f(pr.infill_overlap_pct));
    if let Some(d) = pr.infill_density_pct {
        let _ = writeln!(s, "infill_density_pct = {}", fmt_f(d));
    }
    if let Some(p) = &pr.infill_pattern {
        let _ = writeln!(s, "infill_pattern = {}", toml_str(p));
    }
    for (preset_id, mp) in &pr.presets {
        let _ = writeln!(s, "\n[print.presets.{preset_id}]");
        write_material_print(&mut s, mp);
    }
    for (mat_id, mp) in &pr.materials {
        let _ = writeln!(s, "\n[print.materials.{mat_id}]");
        write_material_print(&mut s, mp);
    }
    let _ = writeln!(s);

    if let Some(net) = &profile.network {
        let _ = writeln!(s, "[network]");
        let _ = writeln!(s, "protocol = {}", toml_str(&net.protocol));
        if let Some(host) = &net.host {
            let _ = writeln!(s, "host = {}", toml_str(host));
        }
        if let Some(port) = net.port {
            let _ = writeln!(s, "port = {port}");
        }
        let _ = writeln!(s, "wake_on_upload = {}", net.wake_on_upload);
        let _ = writeln!(s, "auto_start_print = {}\n", net.auto_start_print);
    }

    let _ = writeln!(s, "[gcode]");
    let _ = writeln!(s, "start = {}", toml_gcode(&profile.gcode.start));
    let _ = writeln!(s, "end = {}", toml_gcode(&profile.gcode.end));

    s
}

fn write_material_print(s: &mut String, mp: &MaterialPrint) {
    if let Some(v) = mp.top_solid_layers {
        let _ = writeln!(s, "top_solid_layers = {v}");
    }
    if let Some(v) = mp.bottom_solid_layers {
        let _ = writeln!(s, "bottom_solid_layers = {v}");
    }
    if let Some(v) = mp.infill_density_pct {
        let _ = writeln!(s, "infill_density_pct = {}", fmt_f(v));
    }
    if let Some(v) = &mp.infill_pattern {
        let _ = writeln!(s, "infill_pattern = {}", toml_str(v));
    }
    if let Some(v) = mp.infill_overlap_pct {
        let _ = writeln!(s, "infill_overlap_pct = {}", fmt_f(v));
    }
    if let Some(v) = mp.perimeter_mm_s {
        let _ = writeln!(s, "perimeter_mm_s = {}", fmt_f(v));
    }
    if let Some(v) = mp.external_perimeter_mm_s {
        let _ = writeln!(s, "external_perimeter_mm_s = {}", fmt_f(v));
    }
    if let Some(v) = mp.infill_mm_s {
        let _ = writeln!(s, "infill_mm_s = {}", fmt_f(v));
    }
    if let Some(v) = mp.solid_infill_mm_s {
        let _ = writeln!(s, "solid_infill_mm_s = {}", fmt_f(v));
    }
    if let Some(v) = mp.first_layer_mm_s {
        let _ = writeln!(s, "first_layer_mm_s = {}", fmt_f(v));
    }
    if let Some(v) = mp.travel_speed_mm_s {
        let _ = writeln!(s, "travel_speed_mm_s = {}", fmt_f(v));
    }
    if let Some(v) = mp.max_print_speed_mm_s {
        let _ = writeln!(s, "max_print_speed_mm_s = {}", fmt_f(v));
    }
    if let Some(v) = mp.retract_on_crossing_only {
        let _ = writeln!(s, "retract_on_crossing_only = {v}");
    }
    if let Some(v) = mp.retract_min_travel_mm {
        let _ = writeln!(s, "retract_min_travel_mm = {}", fmt_f(v));
    }
    if let Some(v) = mp.extrusion_width_mm {
        let _ = writeln!(s, "extrusion_width_mm = {}", fmt_f(v));
    }
    if let Some(v) = mp.first_layer_extrusion_width_mm {
        let _ = writeln!(s, "first_layer_extrusion_width_mm = {}", fmt_f(v));
    }
    if let Some(v) = mp.first_layer_height_mm {
        let _ = writeln!(s, "first_layer_height_mm = {}", fmt_f(v));
    }
    if let Some(v) = mp.layer_height_mm {
        let _ = writeln!(s, "layer_height_mm = {}", fmt_f(v));
    }
    if let Some(v) = mp.perimeters {
        let _ = writeln!(s, "perimeters = {v}");
    }
}

pub fn format_material_block(id: &str, mat: &Material) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "[materials.{id}]");
    let _ = writeln!(s, "name = {}", toml_str(&mat.name));
    // Only when it is not PLA, so an imported PLA profile keeps the file it always had.
    if mat.polymer != Polymer::Pla {
        let _ = writeln!(s, "polymer = {}", toml_str(mat.polymer.as_str()));
    }
    let _ = writeln!(s, "nozzle_temp_c = {}", fmt_f(mat.nozzle_temp_c));
    let _ = writeln!(
        s,
        "first_layer_nozzle_temp_c = {}",
        fmt_f(mat.first_layer_nozzle_temp_c)
    );
    let _ = writeln!(s, "bed_temp_c = {}", fmt_f(mat.bed_temp_c));
    let _ = writeln!(
        s,
        "first_layer_bed_temp_c = {}",
        fmt_f(mat.first_layer_bed_temp_c)
    );
    let _ = writeln!(
        s,
        "max_volumetric_flow_mm3_s = {}",
        fmt_f(mat.max_volumetric_flow_mm3_s)
    );
    let _ = writeln!(s, "fan_min_pct = {}", fmt_f(mat.fan_min_pct));
    let _ = writeln!(s, "fan_max_pct = {}", fmt_f(mat.fan_max_pct));
    let _ = writeln!(s, "bridge_fan_pct = {}", fmt_f(mat.bridge_fan_pct));
    let _ = writeln!(
        s,
        "disable_fan_first_layers = {}",
        mat.disable_fan_first_layers
    );
    let _ = writeln!(s, "full_fan_speed_layer = {}", mat.full_fan_speed_layer);
    let _ = writeln!(s, "retract_multiplier = {}", fmt_f(mat.retract_multiplier));
    if let Some(v) = mat.retract_override_mm {
        let _ = writeln!(s, "retract_override_mm = {}", fmt_f(v));
    }
    let _ = writeln!(
        s,
        "avoid_crossing_perimeters = {}",
        mat.avoid_crossing_perimeters
    );
    let _ = writeln!(s, "preferred_infill = {}", toml_str(&mat.preferred_infill));
    let _ = writeln!(s, "support_z_gap_mm = {}", fmt_f(mat.support_z_gap_mm));
    let _ = writeln!(s, "auto_brim_mm = {}", fmt_f(mat.auto_brim_mm));
    let _ = writeln!(
        s,
        "first_layer_z_offset_mm = {}",
        fmt_f(mat.first_layer_z_offset_mm)
    );
    if (mat.flow_ratio - 1.0).abs() > 1e-4 {
        let _ = writeln!(s, "flow_ratio = {}", fmt_f(mat.flow_ratio));
    }
    if (mat.first_layer_flow_ratio - 1.05).abs() > 1e-4 {
        let _ = writeln!(
            s,
            "first_layer_flow_ratio = {}",
            fmt_f(mat.first_layer_flow_ratio)
        );
    }

    for (machine_id, over) in &mat.overrides {
        let block = format_material_override_block(id, machine_id, over);
        if !block.is_empty() {
            s.push('\n');
            s.push_str(&block);
        }
    }
    s
}

pub fn format_material_override_block(
    mat_id: &str,
    machine_id: &str,
    over: &MaterialOverride,
) -> String {
    let mut body = String::new();
    if let Some(v) = over.nozzle_temp_c {
        let _ = writeln!(body, "nozzle_temp_c = {}", fmt_f(v));
    }
    if let Some(v) = over.first_layer_nozzle_temp_c {
        let _ = writeln!(body, "first_layer_nozzle_temp_c = {}", fmt_f(v));
    }
    if let Some(v) = over.bed_temp_c {
        let _ = writeln!(body, "bed_temp_c = {}", fmt_f(v));
    }
    if let Some(v) = over.first_layer_bed_temp_c {
        let _ = writeln!(body, "first_layer_bed_temp_c = {}", fmt_f(v));
    }
    if let Some(v) = over.max_volumetric_flow_mm3_s {
        let _ = writeln!(body, "max_volumetric_flow_mm3_s = {}", fmt_f(v));
    }
    if let Some(v) = over.fan_min_pct {
        let _ = writeln!(body, "fan_min_pct = {}", fmt_f(v));
    }
    if let Some(v) = over.fan_max_pct {
        let _ = writeln!(body, "fan_max_pct = {}", fmt_f(v));
    }
    if let Some(v) = over.bridge_fan_pct {
        let _ = writeln!(body, "bridge_fan_pct = {}", fmt_f(v));
    }
    if let Some(v) = over.disable_fan_first_layers {
        let _ = writeln!(body, "disable_fan_first_layers = {v}");
    }
    if let Some(v) = over.full_fan_speed_layer {
        let _ = writeln!(body, "full_fan_speed_layer = {v}");
    }
    if let Some(v) = over.retract_multiplier {
        let _ = writeln!(body, "retract_multiplier = {}", fmt_f(v));
    }
    if let Some(v) = over.retract_override_mm {
        let _ = writeln!(body, "retract_override_mm = {}", fmt_f(v));
    }
    if let Some(v) = over.avoid_crossing_perimeters {
        let _ = writeln!(body, "avoid_crossing_perimeters = {v}");
    }
    if let Some(v) = &over.preferred_infill {
        let _ = writeln!(body, "preferred_infill = {}", toml_str(v));
    }
    if let Some(v) = over.support_z_gap_mm {
        let _ = writeln!(body, "support_z_gap_mm = {}", fmt_f(v));
    }
    if let Some(v) = over.auto_brim_mm {
        let _ = writeln!(body, "auto_brim_mm = {}", fmt_f(v));
    }
    if let Some(v) = over.first_layer_z_offset_mm {
        let _ = writeln!(body, "first_layer_z_offset_mm = {}", fmt_f(v));
    }
    if let Some(v) = over.flow_ratio {
        let _ = writeln!(body, "flow_ratio = {}", fmt_f(v));
    }
    if let Some(v) = over.first_layer_flow_ratio {
        let _ = writeln!(body, "first_layer_flow_ratio = {}", fmt_f(v));
    }
    if body.is_empty() {
        return String::new();
    }
    format!("[materials.{mat_id}.overrides.{machine_id}]\n{body}")
}

pub fn format_materials_library_toml(materials: &[ImportedMaterial]) -> String {
    let mut s = String::from("# SliceBear material library (generated by slicebear-import).\n\n");
    for (idx, m) in materials.iter().enumerate() {
        if idx > 0 {
            s.push('\n');
        }
        s.push_str(&format_material_block(&m.id, &m.material));
    }
    s
}

/// Write an imported bundle into `options.config_dir`, preserving existing `materials.toml`
/// content and validating the merged library in memory before writing.
pub fn write_bundle(bundle: &ImportedBundle, options: &WriteOptions) -> Result<WriteSummary> {
    let mut summary = WriteSummary::default();

    if !options.dry_run {
        std::fs::create_dir_all(&options.config_dir)
            .map_err(|e| ImportError::io(options.config_dir.display().to_string(), e))?;
    }

    if options.include_machines {
        // Check every target before writing any, so a refused overwrite cannot leave the
        // config directory half rewritten.
        let mut targets = Vec::with_capacity(bundle.machines.len());
        for machine in &bundle.machines {
            let target = options.config_dir.join(format!("{}.toml", machine.id));
            if target.exists() {
                if !options.overwrite_machines {
                    return Err(ImportError::AlreadyExists {
                        path: target.display().to_string(),
                    });
                }
                ensure_presets_reproduced(&target, &machine.profile)?;
            }
            targets.push((target, machine));
        }
        for (target, machine) in targets {
            if !options.dry_run {
                write_atomic(&target, machine.toml_text.as_bytes())?;
            }
            summary.written_machines.push(target);
        }
    }

    if options.include_materials && !bundle.materials.is_empty() {
        let mat_path = options.config_dir.join("materials.toml");
        let merged_text = merge_materials_toml(
            &mat_path,
            &bundle.materials,
            options.overwrite_materials,
            &mut summary,
        )?;

        // Validate the complete merged `materials.toml` in memory before touching disk.
        let lib: MaterialLibrary = toml::from_str(&merged_text)
            .map_err(|e| ImportError::parse(mat_path.display().to_string(), e.to_string()))?;
        lib.validate()?;

        if !options.dry_run {
            write_atomic(&mat_path, merged_text.as_bytes())?;
        }
        summary.materials_path = Some(mat_path);
    }

    Ok(summary)
}

/// Refuse to overwrite a machine file whose `[print.presets.*]` blocks the imported print
/// profiles do not reproduce, or whose values they would replace: the generated file is
/// written from the bundle alone, so either case would silently undo hand work.
fn ensure_presets_reproduced(path: &Path, imported: &MachineProfile) -> Result<()> {
    let existing = std::fs::read_to_string(path)
        .map_err(|e| ImportError::io(path.display().to_string(), e))?;
    // A real parse is the only reader that sees every spelling of the same table
    // (`[print.presets.fine]`, `[ print.presets.fine ]`, `[print.presets]` with an inline
    // table, dotted keys). A file that does not parse is refused rather than guessed at:
    // the importer cannot tell which presets it holds.
    let profile: MachineProfile =
        toml::from_str(&existing).map_err(|e| ImportError::UnreadableMachine {
            path: path.display().to_string(),
            reason: e.to_string().lines().next().unwrap_or_default().to_string(),
        })?;

    let mut lost: Vec<&String> = Vec::new();
    let mut changed: Vec<&String> = Vec::new();
    for (key, value) in &profile.print.presets {
        match imported.print.presets.get(key) {
            None => lost.push(key),
            Some(mine) if mine != value => changed.push(key),
            Some(_) => {}
        }
    }
    if !lost.is_empty() {
        return Err(ImportError::PresetsNotReproduced {
            path: path.display().to_string(),
            presets: preset_list(&lost),
        });
    }
    if !changed.is_empty() {
        return Err(ImportError::PresetValuesDiffer {
            path: path.display().to_string(),
            presets: preset_list(&changed),
        });
    }
    Ok(())
}

fn preset_list(keys: &[&String]) -> String {
    keys.iter()
        .map(|key| format!("[print.presets.{key}]"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn merge_materials_toml(
    path: &Path,
    imported: &[ImportedMaterial],
    overwrite: bool,
    summary: &mut WriteSummary,
) -> Result<String> {
    if !path.exists() {
        for m in imported {
            summary.added_materials.push(m.id.clone());
        }
        return Ok(format_materials_library_toml(imported));
    }

    let existing_text = std::fs::read_to_string(path)
        .map_err(|e| ImportError::io(path.display().to_string(), e))?;
    let existing_lib: MaterialLibrary = toml::from_str(&existing_text)
        .map_err(|e| ImportError::parse(path.display().to_string(), e.to_string()))?;

    let mut out = existing_text.trim_end().to_string();
    let mut existing_ids: BTreeMap<String, Material> = existing_lib.materials;

    for m in imported {
        if let Some(curr) = existing_ids.get(&m.id).cloned() {
            if overwrite {
                out = strip_material_sections(&out, &m.id);
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(format_material_block(&m.id, &m.material).trim_end());
                summary.updated_materials.push(m.id.clone());
                existing_ids.insert(m.id.clone(), m.material.clone());
            } else {
                // Keep base material intact, but append any NEW per-machine override tables!
                let mut appended_any = false;
                for (mach_id, over) in &m.material.overrides {
                    if !curr.overrides.contains_key(mach_id) {
                        let block = format_material_override_block(&m.id, mach_id, over);
                        if !block.is_empty() {
                            if !out.is_empty() {
                                out.push_str("\n\n");
                            }
                            out.push_str(block.trim_end());
                            summary
                                .added_overrides
                                .push((m.id.clone(), mach_id.clone()));
                            appended_any = true;
                        }
                    }
                }
                if !appended_any {
                    summary.skipped_materials.push(m.id.clone());
                }
            }
        } else {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(format_material_block(&m.id, &m.material).trim_end());
            summary.added_materials.push(m.id.clone());
            existing_ids.insert(m.id.clone(), m.material.clone());
        }
    }

    out.push('\n');
    Ok(out)
}

fn strip_material_sections(toml_text: &str, mat_id: &str) -> String {
    let base_hdr = format!("[materials.{mat_id}]");
    let over_prefix = format!("[materials.{mat_id}.");
    let mut kept = Vec::new();
    let mut skipping = false;

    for line in toml_text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            skipping = trimmed == base_hdr || trimmed.starts_with(&over_prefix);
        }
        if !skipping {
            kept.push(line);
        }
    }
    kept.join("\n").trim_end().to_string()
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, data).map_err(|e| ImportError::io(tmp.display().to_string(), e))?;
    std::fs::rename(&tmp, path).map_err(|e| ImportError::io(path.display().to_string(), e))?;
    Ok(())
}

fn toml_str(val: &str) -> String {
    let escaped = val
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "");
    format!("\"{escaped}\"")
}

fn toml_gcode(val: &str) -> String {
    if val.contains('\n') && !val.contains("\"\"\"") {
        format!("\"\"\"\n{}\n\"\"\"", val.trim())
    } else {
        toml_str(val)
    }
}

fn fmt_f(v: f64) -> String {
    if !v.is_finite() {
        return "0.0".to_string();
    }
    // Preserve high precision for Klipper delta numbers while keeping clean numbers tidy
    let rounded_1 = (v * 10.0).round() / 10.0;
    if (v - rounded_1).abs() < 1e-9 {
        return format!("{rounded_1:.1}");
    }
    let rounded_3 = (v * 1000.0).round() / 1000.0;
    if (v - rounded_3).abs() < 1e-9 {
        let s = format!("{rounded_3:.3}");
        return s.trim_end_matches('0').trim_end_matches('.').to_string()
            + if s.contains('.') && !s.trim_end_matches('0').ends_with('.') {
                ""
            } else {
                ".0"
            };
    }
    format!("{v:.6}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn three_dls() -> MachineProfile {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs/3dls.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        toml::from_str(&text).unwrap()
    }

    #[test]
    fn generated_toml_carries_the_preset_blocks() {
        let text = format_machine_toml(&three_dls(), &["test".to_string()]);
        assert!(text.contains("[print.presets.strong]"), "{text}");
        assert!(text.contains("perimeters = 5"), "{text}");
        assert!(text.contains("layer_height_mm = 0.2"), "{text}");
        let parsed: MachineProfile = toml::from_str(&text).unwrap();
        assert!(parsed.print.presets.contains_key("strong"));
    }

    #[test]
    fn the_guard_sees_every_toml_spelling_of_a_preset() {
        let base = format_machine_toml(&three_dls(), &[]);
        let dir = std::env::temp_dir().join(format!(
            "slicebear-emit-spellings-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("3dls.toml");
        let spellings = [
            // A parent table with an inline entry for the preset.
            base.replacen(
                "[print.presets.",
                "[print.presets]\nfine = { layer_height_mm = 0.12 }\n\n[print.presets.",
                1,
            ),
            // Whitespace inside the header and a quoted key.
            format!("{base}\n[ print.presets. fine ]\nlayer_height_mm = 0.12\n"),
            format!("{base}\n[print.presets.\"fine\"]\nlayer_height_mm = 0.12\n"),
        ];
        for text in spellings {
            std::fs::write(&path, &text).unwrap();
            let error = ensure_presets_reproduced(&path, &three_dls())
                .unwrap_err()
                .to_string();
            assert!(error.contains("print.presets.fine"), "{error}");
            assert!(
                !error.contains("print.presets.strong"),
                "a reproduced preset is not reported: {error}"
            );
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn the_guard_refuses_to_replace_hand_tuned_preset_values() {
        let base = format_machine_toml(&three_dls(), &[]);
        let edited = base.replacen("perimeters = 5", "perimeters = 9", 1);
        assert_ne!(
            base, edited,
            "the fixture carries a preset with 5 perimeters"
        );
        let dir = std::env::temp_dir().join(format!(
            "slicebear-emit-values-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("3dls.toml");
        std::fs::write(&path, &edited).unwrap();

        let error = ensure_presets_reproduced(&path, &three_dls())
            .unwrap_err()
            .to_string();
        assert!(error.contains("print.presets.strong"), "{error}");
        assert!(error.contains("differ"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), edited);

        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn the_guard_refuses_a_machine_file_it_cannot_parse() {
        let base = format_machine_toml(&three_dls(), &[]);
        // A preset the parse cannot see (an inline table) plus a broken line.
        let broken =
            format!("{base}\n[print.presets]\nfine = {{ layer_height_mm = 0.12 }}\noops =\n");
        let dir = std::env::temp_dir().join(format!(
            "slicebear-emit-broken-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("3dls.toml");
        std::fs::write(&path, &broken).unwrap();

        let error = ensure_presets_reproduced(&path, &three_dls())
            .unwrap_err()
            .to_string();
        assert!(error.contains("does not parse"), "{error}");

        std::fs::remove_file(&path).unwrap();
    }
}
