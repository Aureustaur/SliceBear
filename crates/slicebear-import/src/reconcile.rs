//! Reconcile raw parsed slicer/firmware inputs into strictly validated SliceBear TOML profiles.

use std::collections::BTreeMap;

use slicebear_core::config::{
    normalize_material_id, validate_material_profiles, AccelConfig, ArcFittingConfig, BoundShape,
    BoundsConfig, Cooling, Extruder, Firmware, GcodeConfig, InfillPattern, Kinematics, MachineInfo,
    MachineProfile, Material, MaterialLibrary, MaterialOverride, MaterialPrint, Motion, Network,
    Polymer, PressureAdvanceConfig, PrintConfig, ProbeConfig, SeamConfig, Speeds, Towers,
};
use slicebear_core::machine::Machine;

use crate::emit::{format_machine_toml, format_materials_library_toml};
use crate::error::{ImportError, Result};
use crate::gcode_translate::{translate_end_gcode, translate_start_gcode};
use crate::model::{
    slugify_id, ImportWarning, ImportedBundle, ImportedMachine, ImportedMaterial, ParsedInputs,
    RawKlipperHardware, RawMachine, RawMaterial, RawMoonraker, RawPrintProfile,
};

#[derive(Debug, Clone, Default)]
pub struct ReconcileOptions {
    pub machine_filter: Option<String>,
    pub machine_id_override: Option<String>,
}

pub fn reconcile(inputs: &ParsedInputs, options: &ReconcileOptions) -> Result<ImportedBundle> {
    let mut warnings = inputs.warnings.clone();

    if inputs.machines.is_empty() && inputs.materials.is_empty() {
        return Err(ImportError::NothingImported);
    }

    let mut machines = Vec::new();
    let mut selected_raw_machines: Vec<&RawMachine> = inputs
        .machines
        .iter()
        .filter(|m| {
            options.machine_filter.as_deref().is_none_or(|f| {
                let fl = f.to_ascii_lowercase();
                m.source_name.to_ascii_lowercase().contains(&fl)
                    || slugify_id(&m.source_name) == slugify_id(f)
            })
        })
        .collect();

    if selected_raw_machines.is_empty()
        && !inputs.machines.is_empty()
        && options.machine_filter.is_some()
    {
        let names: Vec<&str> = inputs
            .machines
            .iter()
            .map(|m| m.source_name.as_str())
            .collect();
        return Err(ImportError::parse(
            "machine filter",
            format!(
                "no machine matched '{}'; found: {}",
                options.machine_filter.as_deref().unwrap_or(""),
                names.join(", ")
            ),
        ));
    }

    // De-duplicate machine ids cleanly if multiple profiles normalize to the same slug
    let mut used_ids: BTreeMap<String, usize> = BTreeMap::new();
    let mut reconciled_machines: Vec<(String, MachineProfile, Vec<String>, RawMachine)> =
        Vec::new();

    // Every machine in the bundle, not just the selected ones: a machine left out by
    // `--machine` still owns its print profiles, and they must not be filled into the
    // machine being converted.
    let machine_models: Vec<String> = inputs.machines.iter().filter_map(machine_model).collect();

    for (idx, raw) in selected_raw_machines.drain(..).enumerate() {
        let base_id = if idx == 0 {
            options
                .machine_id_override
                .as_deref()
                .map(slugify_id)
                .unwrap_or_else(|| slugify_id(&raw.source_name))
        } else {
            slugify_id(&raw.source_name)
        };
        let count = used_ids.entry(base_id.clone()).or_insert(0);
        *count += 1;
        let id = if *count == 1 {
            base_id
        } else {
            format!("{base_id}_{count}")
        };

        let matching_prints = select_prints_for_machine(raw, &inputs.prints, &machine_models);
        let klipper = match_klipper(raw, inputs.klipper.as_ref());
        let moonraker = inputs.moonraker.as_ref();

        let (profile, sources) = build_machine_profile(
            &id,
            raw,
            &matching_prints,
            klipper,
            moonraker,
            &mut warnings,
        )?;
        reconciled_machines.push((id, profile, sources, raw.clone()));
    }

    // Reconcile materials and compute per-machine material overrides
    let mut materials =
        reconcile_materials(&inputs.materials, &reconciled_machines, &mut warnings)?;

    // Build a MaterialLibrary to validate `[print.materials.*]` references against
    let mut mat_map = BTreeMap::new();
    for m in &materials {
        mat_map.insert(m.id.clone(), m.material.clone());
    }
    let lib = MaterialLibrary { materials: mat_map };

    for (id, mut profile, sources, _raw) in reconciled_machines {
        // Drop any `[print.materials.<k>]` entry that has no matching material in `lib`
        // unless it's a built-in material family we can synthesize or keep consistent.
        let orphan_keys: Vec<String> = profile
            .print
            .materials
            .keys()
            .filter(|k| !lib.materials.contains_key(k.as_str()))
            .cloned()
            .collect();
        for k in orphan_keys {
            profile.print.materials.remove(&k);
        }

        if !lib.materials.is_empty() {
            validate_material_profiles(&profile, &lib)?;
        }

        let toml_text = format_machine_toml(&profile, &sources);
        // Round-trip validate exact generated TOML + Machine kinematics
        let parsed: MachineProfile = toml::from_str(&toml_text)
            .map_err(|e| ImportError::parse(format!("{id}.toml"), e.to_string()))?;
        parsed.validate()?;
        Machine::new(parsed.clone())?;

        machines.push(ImportedMachine {
            id,
            profile: parsed,
            toml_text,
            source_names: sources,
        });
    }

    if !materials.is_empty() {
        let lib_toml = format_materials_library_toml(&materials);
        let parsed_lib: MaterialLibrary = toml::from_str(&lib_toml)
            .map_err(|e| ImportError::parse("materials.toml", e.to_string()))?;
        parsed_lib.validate()?;
        // Ensure materialized structs stay consistent
        for m in &mut materials {
            if let Some(validated) = parsed_lib.materials.get(&m.id) {
                m.material = validated.clone();
            }
        }
    }

    Ok(ImportedBundle {
        detected_formats: inputs.detected_formats.clone(),
        machines,
        materials,
        warnings,
    })
}

fn match_klipper<'a>(
    raw: &RawMachine,
    klipper: Option<&'a RawKlipperHardware>,
) -> Option<&'a RawKlipperHardware> {
    let hw = klipper?;
    // Match if firmware is Klipper or kinematics match (delta with delta, cartesian with cartesian)
    let fw_ok = raw.firmware != Some(Firmware::Marlin);
    let kin_ok = match (raw.kinematics, hw.kinematics) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    };
    if fw_ok && kin_ok {
        Some(hw)
    } else {
        None
    }
}

/// The printer model a machine came from: `Bearpole (FLSun Super Racer)` ->
/// `FLSun Super Racer`. Bundles name their print profiles after the model
/// (`[print:FLSun Super Racer FAST]`), which is what identifies a machine's own profiles.
fn machine_model(raw: &RawMachine) -> Option<String> {
    let (_, rest) = raw.source_name.split_once('(')?;
    let model = rest.split(')').next().unwrap_or(rest).trim();
    (!model.is_empty()).then(|| model.to_string())
}

/// Whether `name` starts with `prefix` as whole words: `"FLSun Super Racer FAST"` starts
/// with `"FLSun Super Racer"`, `"FLSun Super RacerXYZ"` does not.
fn name_starts_with(name: &str, prefix: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let prefix = prefix.to_ascii_lowercase();
    let Some(rest) = name.strip_prefix(&prefix) else {
        return false;
    };
    rest.is_empty() || !rest.starts_with(|c: char| c.is_ascii_alphanumeric())
}

/// The family word of the printer model: `Bearpole (FLSun Super Racer)` -> `flsun`,
/// `3DLS (3DLS Bondtech)` -> `3dls`. A bundle's print profiles are named after the family
/// (`[print:FLSun Super Racer FAST]`, `[print:3DLS Strong]`) and often carry an empty
/// `compatible_printers`, so the family is what ties a print profile to its machine.
fn machine_family(raw: &RawMachine) -> Option<String> {
    let model = machine_model(raw).unwrap_or_else(|| raw.source_name.trim().to_string());
    let word = model.split_whitespace().next()?.to_ascii_lowercase();
    let generic = [
        "printer", "custom", "the", "my", "new", "old", "default", "3d",
    ];
    if word.len() < 3 || generic.contains(&word.as_str()) {
        return None;
    }
    Some(word)
}

fn select_prints_for_machine<'a>(
    raw: &RawMachine,
    prints: &'a [RawPrintProfile],
    models: &[String],
) -> Vec<&'a RawPrintProfile> {
    let m_lower = raw.source_name.to_ascii_lowercase();
    let model = machine_model(raw);
    // Profiles that name this machine itself: an explicit compatible_printers entry, the
    // machine's default print profile, the display name, or the full model name. The model
    // is what keeps two printers of the same make apart.
    let specific: Vec<&RawPrintProfile> = prints
        .iter()
        .filter(|p| {
            p.compatible_printers.iter().any(|c| {
                let cl = c.to_ascii_lowercase();
                m_lower.contains(&cl) || cl.contains(&m_lower)
            }) || p.name.to_ascii_lowercase().contains(&m_lower)
                || m_lower.contains(&p.name.to_ascii_lowercase())
                || model
                    .as_deref()
                    .is_some_and(|model| name_starts_with(&p.name, model))
                || raw
                    .default_print_profile
                    .as_deref()
                    .is_some_and(|d| d.eq_ignore_ascii_case(&p.name))
        })
        .collect();

    if !specific.is_empty() {
        // A bundle can name its base profile after the model and its intents after the make
        // ("3DLS Bondtech" plus "3DLS Strong"): the family profiles fill only the intents
        // the model profiles do not name, and never replace a profile the model owns.
        let mut chosen = specific;
        if let Some(family) = machine_family(raw) {
            let own = machine_model(raw);
            let others: Vec<&String> = models
                .iter()
                .filter(|model| Some(model.as_str()) != own.as_deref())
                .collect();
            let mut seen: Vec<Option<&'static str>> =
                chosen.iter().map(|p| detect_preset_tag(&p.name)).collect();
            for print in prints.iter().filter(|p| name_starts_with(&p.name, &family)) {
                let tag = detect_preset_tag(&print.name);
                if tag.is_none() || seen.contains(&tag) {
                    continue;
                }
                // A profile named after another machine of the same make is that machine's,
                // even when this one has no profile for the intent.
                if others
                    .iter()
                    .any(|model| name_starts_with(&print.name, model))
                {
                    continue;
                }
                seen.push(tag);
                chosen.push(print);
            }
        }
        return chosen;
    }

    // Bundles whose print profiles carry no compatible_printers list often name them after
    // the printer family instead (`[print:3DLS Strong]`). The family is shared by every
    // printer of one make, so it is only consulted when no profile named this machine.
    let family_matches: Vec<&RawPrintProfile> = match machine_family(raw) {
        Some(family) => prints
            .iter()
            .filter(|p| name_starts_with(&p.name, &family))
            .collect(),
        None => Vec::new(),
    };
    if !family_matches.is_empty() {
        return family_matches;
    }

    // Next prefer prints from the same source format (e.g. Cura machine with Cura quality)
    let same_fmt: Vec<&RawPrintProfile> = prints
        .iter()
        .filter(|p| p.source_format == raw.source_format && p.compatible_printers.is_empty())
        .collect();
    if !same_fmt.is_empty() {
        return same_fmt;
    }

    prints
        .iter()
        .filter(|p| p.compatible_printers.is_empty())
        .collect()
}

fn build_machine_profile(
    id: &str,
    raw: &RawMachine,
    prints: &[&RawPrintProfile],
    klipper: Option<&RawKlipperHardware>,
    moonraker: Option<&RawMoonraker>,
    warnings: &mut Vec<ImportWarning>,
) -> Result<(MachineProfile, Vec<String>)> {
    let mut sources = vec![raw.source_name.clone()];
    if let Some(hw) = klipper {
        sources.push(hw.source_name.clone());
    }

    // Choose base print profile: prefer non-material-specialized print profile (no petg/tpu/asa in name)
    let base_print = prints
        .iter()
        .copied()
        .find(|p| detect_print_material_tag(&p.name).is_none())
        .or_else(|| prints.first().copied());

    let kinematics = klipper
        .and_then(|k| k.kinematics)
        .or(raw.kinematics)
        .unwrap_or(if raw.bed_is_circular {
            Kinematics::Delta
        } else {
            Kinematics::Cartesian
        });

    let requested_firmware = if klipper.is_some() {
        Firmware::Klipper
    } else {
        raw.firmware.unwrap_or(match kinematics {
            Kinematics::Delta => Firmware::Klipper,
            Kinematics::Cartesian => Firmware::Marlin,
        })
    };

    // slicebear-core Phase 1 pairs delta_cone strictly with Klipper and box strictly with Marlin.
    let firmware = match kinematics {
        Kinematics::Delta => {
            if requested_firmware != Firmware::Klipper {
                warnings.push(ImportWarning::caution(
                    id,
                    "mapped delta printer firmware to \"klipper\" (slicebear-core Phase 1 requires firmware = \"klipper\" for delta_cone)",
                ));
            }
            Firmware::Klipper
        }
        Kinematics::Cartesian => {
            if requested_firmware != Firmware::Marlin {
                warnings.push(ImportWarning::caution(
                    id,
                    "mapped Cartesian printer firmware to \"marlin\" (slicebear-core Phase 1 requires firmware = \"marlin\" for box envelopes; start/end macros are preserved)",
                ));
            }
            Firmware::Marlin
        }
    };

    let nozzle = klipper
        .and_then(|k| k.nozzle_diameter_mm)
        .or(raw.nozzle_diameter_mm)
        .unwrap_or(0.4)
        .clamp(0.1, 2.0);
    let filament = klipper
        .and_then(|k| k.filament_diameter_mm)
        .or(raw.filament_diameter_mm)
        .unwrap_or(1.75)
        .clamp(1.0, 3.5);

    let min_lh = raw
        .min_layer_height_mm
        .unwrap_or_else(|| round3(nozzle * 0.20))
        .clamp(0.02, nozzle);
    // PrusaSlicer writes `max_layer_height = 0` when no cap is set, which is not a real
    // limit: fall back to the nozzle default instead of clamping every layer to min_lh.
    let max_lh = raw
        .max_layer_height_mm
        .filter(|value| *value > min_lh)
        .unwrap_or_else(|| round3(nozzle * 0.75))
        .max(min_lh + 0.02);

    let ext_w = base_print
        .and_then(|p| resolve_width(p.extrusion_width_mm, p.extrusion_width_pct, nozzle))
        .or(raw.extrusion_width_mm)
        .unwrap_or_else(|| round3(nozzle * 1.125))
        .clamp(nozzle * 0.5, nozzle * 2.5);

    let first_lh = base_print
        .and_then(|p| {
            let ref_lh = p.layer_height_mm.unwrap_or(0.2);
            p.first_layer_height_mm.or_else(|| {
                p.first_layer_height_pct
                    .map(|pct| round3(ref_lh * pct / 100.0))
            })
        })
        .or(raw.first_layer_height_mm)
        .unwrap_or(0.2_f64.clamp(min_lh, max_lh))
        .clamp(min_lh, max_lh);

    let first_ext_w = base_print
        .and_then(|p| {
            resolve_width(
                p.first_layer_extrusion_width_mm,
                p.first_layer_extrusion_width_pct,
                first_lh,
            )
        })
        .or(raw.first_layer_extrusion_width_mm)
        .unwrap_or_else(|| round3(ext_w * 1.2))
        .clamp(nozzle * 0.5, nozzle * 3.0);

    let machine_info = MachineInfo {
        id: id.to_string(),
        name: clean_display_name(&raw.source_name),
        kinematics,
        firmware,
        nozzle_diameter_mm: nozzle,
        filament_diameter_mm: filament,
        extrusion_width_mm: ext_w,
        first_layer_extrusion_width_mm: first_ext_w,
        first_layer_height_mm: first_lh,
        min_layer_height_mm: min_lh,
        max_layer_height_mm: max_lh,
    };

    let bounds = build_bounds(id, kinematics, raw, klipper, warnings);

    // Motion & Speeds
    let mut max_xy = klipper
        .and_then(|k| k.max_velocity_mm_s)
        .or(raw.max_speed_xy_mm_s)
        .unwrap_or(match kinematics {
            Kinematics::Delta => 300.0,
            Kinematics::Cartesian => 250.0,
        })
        .max(20.0);

    let travel = base_print
        .and_then(|p| p.travel_speed_mm_s)
        .or(raw.travel_speed_mm_s)
        .unwrap_or(180.0)
        .max(10.0);
    if travel > max_xy {
        max_xy = travel;
    }

    let mut perimeter = base_print
        .and_then(|p| p.perimeter_mm_s)
        .unwrap_or(60.0)
        .clamp(5.0, max_xy);
    let ext_perimeter = base_print
        .and_then(|p| {
            p.external_perimeter_mm_s.or_else(|| {
                p.external_perimeter_pct
                    .map(|pct| round1(perimeter * pct / 100.0))
            })
        })
        .unwrap_or_else(|| round1(perimeter * 0.7))
        .clamp(5.0, perimeter);
    let infill_spd = base_print
        .and_then(|p| p.infill_mm_s)
        .unwrap_or_else(|| round1(perimeter * 1.2))
        .clamp(5.0, max_xy);
    let solid_spd = base_print
        .and_then(|p| {
            p.solid_infill_mm_s.or_else(|| {
                p.solid_infill_pct
                    .map(|pct| round1(perimeter * pct / 100.0))
            })
        })
        .unwrap_or_else(|| round1(perimeter * 0.7))
        .clamp(5.0, max_xy);
    let first_spd = base_print
        .and_then(|p| {
            p.first_layer_mm_s
                .or_else(|| p.first_layer_pct.map(|pct| round1(perimeter * pct / 100.0)))
        })
        .unwrap_or(30.0)
        .clamp(5.0, max_xy);

    let max_print = base_print
        .and_then(|p| p.max_print_speed_mm_s)
        .or(raw.max_print_speed_mm_s)
        .unwrap_or_else(|| perimeter.max(infill_spd))
        .max(perimeter.max(infill_spd))
        .min(max_xy);
    if perimeter > max_xy {
        perimeter = max_xy;
    }

    let mut max_z = klipper
        .and_then(|k| k.max_z_velocity_mm_s)
        .or(raw.max_speed_z_mm_s)
        .unwrap_or(match kinematics {
            Kinematics::Delta => max_xy * 0.6,
            Kinematics::Cartesian => 12.0,
        })
        .max(1.0);
    if kinematics == Kinematics::Cartesian && max_z > 60.0 {
        warnings.push(ImportWarning::caution(
            id,
            format!("clamped Cartesian max_speed_z_mm_s from {max_z} to 60.0 mm/s"),
        ));
        max_z = 60.0;
    } else if kinematics == Kinematics::Delta && max_z > max_xy {
        max_z = max_xy;
    }

    let max_accel = klipper
        .and_then(|k| k.max_accel_mm_s2)
        .or(raw.max_accel_mm_s2)
        .unwrap_or(match kinematics {
            Kinematics::Delta => 3000.0,
            Kinematics::Cartesian => 1500.0,
        })
        .max(100.0);

    // Conservative Z-hop: keep off unless explicitly requested within safe bounds
    let (allow_z_hop, z_hop_mm) = match raw.retract_lift_mm {
        Some(h) if h > 0.0 => {
            let cap = if kinematics == Kinematics::Cartesian {
                1.0
            } else {
                5.0
            };
            (true, h.min(cap))
        }
        _ => (false, 0.0),
    };

    let motion = Motion {
        max_speed_xy_mm_s: max_xy,
        max_speed_z_mm_s: max_z,
        max_print_speed_mm_s: max_print,
        travel_speed_mm_s: travel.min(max_xy),
        max_accel_mm_s2: max_accel,
        allow_z_hop,
        z_hop_mm,
        // Gantry-height, arc, Z-hop and per-feature accel passes stay off: the keys
        // these read are not in a vendor bundle, and the emitted file omits them.
        gantry_clearance_mm: 0.0,
        arc_fitting: ArcFittingConfig::default(),
        zhop: None,
        accel: AccelConfig::default(),
    };

    let speeds = Speeds {
        perimeter_mm_s: perimeter,
        external_perimeter_mm_s: ext_perimeter,
        infill_mm_s: infill_spd,
        solid_infill_mm_s: solid_spd,
        first_layer_mm_s: first_spd,
        // Optional slowdown passes stay off, as a profile that omits them gets.
        small_perimeter_radius_mm: 0.0,
        small_perimeter_mm_s: 25.0,
        overhang_slowdown_enabled: false,
        overhang_10_pct_mm_s: 60.0,
        overhang_25_pct_mm_s: 45.0,
        overhang_50_pct_mm_s: 30.0,
        overhang_75_pct_mm_s: 20.0,
    };

    let retract_len = klipper
        .and_then(|k| k.firmware_retract_mm)
        .or(raw.retract_length_mm)
        .unwrap_or(1.0)
        .clamp(0.0, 10.0);
    let retract_spd = klipper
        .and_then(|k| k.firmware_retract_speed_mm_s)
        .or(raw.retract_speed_mm_s)
        .unwrap_or(35.0)
        .clamp(1.0, 200.0);
    let retract_min_travel = base_print
        .and_then(|p| p.retract_min_travel_mm)
        .or(raw.retract_min_travel_mm)
        .unwrap_or(1.5)
        .clamp(0.0, 20.0);
    let drive_type = raw.drive_type.clone().unwrap_or_else(|| {
        if retract_len <= 2.2 {
            "direct"
        } else {
            "bowden"
        }
        .to_string()
    });

    let extruder = Extruder {
        drive_type,
        model: raw
            .extruder_model
            .clone()
            .unwrap_or_else(|| format!("Imported {} extruder", machine_info.name)),
        max_volumetric_flow_mm3_s: base_print
            .and_then(|p| p.max_volumetric_flow_mm3_s)
            .or(raw.max_volumetric_flow_mm3_s)
            .unwrap_or(15.0)
            .clamp(0.1, 60.0),
        base_retract_mm: retract_len,
        retract_speed_mm_s: retract_spd,
        retract_min_travel_mm: retract_min_travel,
        retract_on_crossing_only: base_print
            .and_then(|p| p.retract_on_crossing_only)
            .or(raw.retract_on_crossing_only)
            .unwrap_or(false),
        pressure_advance: PressureAdvanceConfig::default(),
    };

    let cooling = if let (Some(lo), Some(hi)) = (
        klipper.and_then(|k| k.cpap_min_spin_pct),
        klipper.and_then(|k| k.cpap_max_power_pct),
    ) {
        cooling_config("cpap", lo.clamp(0.0, 99.0), hi.max(lo + 1.0).min(100.0))
    } else {
        cooling_config("axial", 0.0, 100.0)
    };

    // Per-material print overrides from specialized print profiles (e.g. PETG Speed, TPU!!)
    let mut mat_prints = BTreeMap::new();
    for p in prints {
        if let Some(mat_id) = detect_print_material_tag(&p.name) {
            let mp = build_material_print(p, &speeds, &motion, nozzle, ext_w, warnings, id);
            mat_prints.insert(mat_id, mp);
        }
    }

    // Per-preset print overrides from intent-named print profiles: [print:3DLS Strong],
    // [print:FLSun Super Racer FAST], [print:FLSun Super Racer STRONK]. A profile that names
    // a material belongs to that material block instead, which already beats a preset.
    let mut preset_prints: BTreeMap<String, MaterialPrint> = BTreeMap::new();
    for p in prints {
        if detect_print_material_tag(&p.name).is_some() {
            continue;
        }
        let Some(preset_id) = detect_preset_tag(&p.name) else {
            continue;
        };
        if preset_prints.contains_key(preset_id) {
            warnings.push(ImportWarning::info(
                id,
                format!(
                    "print profile '{}' also maps to preset '{preset_id}'; keeping the first",
                    p.name
                ),
            ));
            continue;
        }
        let mp = build_material_print(p, &speeds, &motion, nozzle, ext_w, warnings, id);
        preset_prints.insert(preset_id.to_string(), mp);
    }

    let base_pattern = base_print
        .and_then(|p| p.infill_pattern.as_deref())
        .map(|pat| map_phase1_infill(pat, warnings, id));

    let print = PrintConfig {
        top_solid_layers: base_print
            .and_then(|p| p.top_solid_layers)
            .unwrap_or(4)
            .clamp(1, 50),
        bottom_solid_layers: base_print
            .and_then(|p| p.bottom_solid_layers)
            .unwrap_or(3)
            .clamp(1, 50),
        infill_overlap_pct: base_print
            .and_then(|p| p.infill_overlap_pct)
            .unwrap_or(15.0)
            .clamp(0.0, 90.0),
        skirt_loops: 1,
        skirt_distance_mm: 3.0,
        // SliceBear-only passes: each keeps the value a profile gets when it omits the
        // key, and the emitted file leaves them out.
        critical_overhang_deg: 45.0,
        adaptive_layer_height: false,
        wall_ordering: "inner_outer".to_string(),
        perimeter_engine: "classic".to_string(),
        min_feature_size_ratio: 0.65,
        max_line_width_ratio: 1.35,
        reverse_on_odd_overhangs: false,
        elephant_foot_compensation_mm: 0.0,
        xy_hole_compensation_mm: 0.0,
        xy_contour_compensation_mm: 0.0,
        extra_perimeters_on_overhangs: false,
        sequential: false,
        tree_supports: false,
        tree_branch_spacing_mm: 6.0,
        tree_trunk_diameter_mm: 6.0,
        tree_max_tip_drift_mm: 20.0,
        tree_clearance_mm: 0.6,
        tree_build_plate_only: false,
        tree_min_overhang_area_mm2: 0.0,
        infill_density_pct: base_print
            .and_then(|p| p.infill_density_pct)
            .map(|v| v.clamp(0.0, 100.0)),
        infill_pattern: base_pattern,
        ironing: false,
        ironing_spacing_mm: 0.1,
        ironing_flow_pct: 10.0,
        fuzzy_skin_thickness_mm: 0.0,
        fuzzy_skin_point_dist_mm: 0.8,
        fuzzy_skin_seed: 0,
        gradual_infill_steps: 0,
        gradual_infill_step_height_mm: 1.0,
        bridge_flow_ratio: 1.0,
        brim_type: "full".to_string(),
        mouse_ear_radius_mm: 8.0,
        draft_shield: false,
        outer_wall_width_mm: None,
        inner_wall_width_mm: None,
        infill_width_mm: None,
        top_surface_width_mm: None,
        support_style: "tree".to_string(),
        layer_height_mm: None,
        perimeters: None,
        presets: preset_prints,
        materials: mat_prints,
    };

    let network = build_network(id, raw, moonraker, warnings);

    let start_gcode = translate_start_gcode(raw.start_gcode.as_deref(), firmware, id, warnings);
    let end_gcode = translate_end_gcode(raw.end_gcode.as_deref(), firmware, id, warnings);
    let gcode = GcodeConfig {
        start: start_gcode,
        end: end_gcode,
        pause: String::new(),
        filament_change: String::new(),
    };

    if raw.saw_secret_key {
        warnings.push(ImportWarning::info(
            id,
            format!(
                "API key omitted; set {}_MOONRAKER_KEY or {}_OCTOPRINT_KEY in your environment for network upload",
                id.to_ascii_uppercase(),
                id.to_ascii_uppercase()
            ),
        ));
    }

    let mut profile = MachineProfile {
        machine: machine_info,
        bounds,
        motion,
        speeds,
        extruder,
        cooling,
        print,
        network,
        gcode,
        seam: SeamConfig::default(),
        probe: ProbeConfig::default(),
        traits: None,
    };

    // A block's layer height has to fit the machine that owns it, so clamp an out-of-range
    // value from the source profile here instead of failing validation at the end.
    let (min_layer, max_layer) = (
        profile.machine.min_layer_height_mm,
        profile.machine.max_layer_height_mm,
    );
    let blocks = profile
        .print
        .presets
        .iter_mut()
        .map(|(preset_id, over)| (format!("print.presets.{preset_id}"), over))
        .chain(
            profile
                .print
                .materials
                .iter_mut()
                .map(|(mat_id, over)| (format!("print.materials.{mat_id}"), over)),
        );
    for (block, over) in blocks {
        if let Some(value) = over.layer_height_mm {
            let clamped = round3(value.clamp(min_layer, max_layer));
            if (clamped - value).abs() > 1e-9 {
                warnings.push(ImportWarning::caution(
                    id,
                    format!("clamped {block}.layer_height_mm from {value:.3} to {clamped:.3} mm"),
                ));
                over.layer_height_mm = Some(clamped);
            }
        }
    }

    Ok((profile, sources))
}

fn build_bounds(
    id: &str,
    kinematics: Kinematics,
    raw: &RawMachine,
    klipper: Option<&RawKlipperHardware>,
    warnings: &mut Vec<ImportWarning>,
) -> BoundsConfig {
    match kinematics {
        Kinematics::Delta => {
            let bed_r = raw.bed_radius_mm.unwrap_or(120.0).max(20.0);
            let delta_r = klipper
                .and_then(|k| k.delta_radius_mm)
                .unwrap_or_else(|| (bed_r * 1.15).round())
                .max(bed_r);
            let arm = klipper
                .and_then(|k| k.arm_length_mm)
                .unwrap_or_else(|| (delta_r * 2.1).round())
                .max(delta_r + 20.0);

            let (a_ang, b_ang, c_ang, a_end, b_end, c_end) = if let Some(hw) = klipper {
                let t = &hw.towers;
                let default_z = raw.max_z_mm.unwrap_or(300.0);
                (
                    t.a_angle_deg.unwrap_or(210.0),
                    t.b_angle_deg.unwrap_or(330.0),
                    t.c_angle_deg.unwrap_or(90.0),
                    t.a_position_endstop_mm.unwrap_or(default_z),
                    t.b_position_endstop_mm.unwrap_or(default_z),
                    t.c_position_endstop_mm.unwrap_or(default_z),
                )
            } else {
                warnings.push(ImportWarning::caution(
                    id,
                    "delta printer imported without Klipper printer.cfg; synthesized symmetric 120 deg tower geometry — pass --klipper printer.cfg for exact endstop cone bounds",
                ));
                let z = raw.max_z_mm.unwrap_or(300.0);
                (210.0, 330.0, 90.0, z, z, z)
            };

            let min_endstop = a_end.min(b_end).min(c_end);
            let max_z = raw
                .max_z_mm
                .map(|z| z.min(min_endstop))
                .unwrap_or(min_endstop);
            let root = (arm * arm - delta_r * delta_r).sqrt();
            let limit_z = [a_end, b_end, c_end]
                .into_iter()
                .map(|e| (e + root) - arm)
                .fold(f64::INFINITY, f64::min);

            let cone_top_r = if max_z <= limit_z {
                delta_r
            } else {
                let dz = arm - (max_z - limit_z);
                let term = (arm * arm - dz * dz).max(0.0).sqrt();
                (delta_r - term).max(0.0)
            };

            BoundsConfig {
                shape: BoundShape::DeltaCone,
                bed_radius_mm: Some(bed_r),
                max_z_mm: round3(max_z),
                delta_radius_mm: Some(delta_r),
                arm_length_mm: Some(arm),
                cone_start_z_mm: Some(round3(limit_z)),
                cone_top_radius_mm: Some(round3(cone_top_r)),
                towers: Some(Towers {
                    a_angle_deg: a_ang,
                    b_angle_deg: b_ang,
                    c_angle_deg: c_ang,
                    a_position_endstop_mm: a_end,
                    b_position_endstop_mm: b_end,
                    c_position_endstop_mm: c_end,
                }),
                bed_x_mm: None,
                bed_y_mm: None,
            }
        }
        Kinematics::Cartesian => BoundsConfig {
            shape: BoundShape::Box,
            bed_radius_mm: None,
            max_z_mm: raw.max_z_mm.unwrap_or(220.0).max(10.0),
            delta_radius_mm: None,
            arm_length_mm: None,
            cone_start_z_mm: None,
            cone_top_radius_mm: None,
            towers: None,
            bed_x_mm: Some(raw.bed_x_mm.unwrap_or(220.0).max(20.0)),
            bed_y_mm: Some(raw.bed_y_mm.unwrap_or(220.0).max(20.0)),
        },
    }
}

/// A machine's cooling block. Every key a vendor bundle does not describe keeps the
/// value a profile gets when it omits it, so boost, fan lead time and the layer-time
/// floor stay off.
fn cooling_config(cooling_type: &str, min_spin_floor_pct: f64, max_power_cap_pct: f64) -> Cooling {
    Cooling {
        cooling_type: cooling_type.to_string(),
        min_spin_floor_pct,
        max_power_cap_pct,
        overhang_boost_pct: 100.0,
        overhang_boost_enabled: false,
        fan_lead_time_ms: 0.0,
        min_layer_time_s: 0.0,
        min_print_speed_mm_s: 15.0,
        has_aux_fan: false,
        aux_fan_index: 2,
        has_exhaust_fan: false,
        exhaust_fan_index: 3,
        has_chamber_heater: false,
    }
}

fn build_material_print(
    p: &RawPrintProfile,
    base_speeds: &Speeds,
    motion: &Motion,
    nozzle: f64,
    _base_ext_w: f64,
    warnings: &mut Vec<ImportWarning>,
    scope: &str,
) -> MaterialPrint {
    let perim = p
        .perimeter_mm_s
        .map(|v| v.clamp(5.0, motion.max_speed_xy_mm_s));
    let ref_perim = perim.unwrap_or(base_speeds.perimeter_mm_s);
    let ext_p = p
        .external_perimeter_mm_s
        .or_else(|| {
            p.external_perimeter_pct
                .map(|pct| round1(ref_perim * pct / 100.0))
        })
        .map(|v| v.clamp(5.0, ref_perim));

    MaterialPrint {
        top_solid_layers: p.top_solid_layers.map(|v| v.clamp(1, 50)),
        bottom_solid_layers: p.bottom_solid_layers.map(|v| v.clamp(1, 50)),
        infill_density_pct: p.infill_density_pct.map(|v| v.clamp(0.0, 100.0)),
        infill_pattern: p
            .infill_pattern
            .as_deref()
            .map(|pat| map_phase1_infill(pat, warnings, scope)),
        infill_overlap_pct: p.infill_overlap_pct.map(|v| v.clamp(0.0, 90.0)),
        perimeter_mm_s: perim,
        external_perimeter_mm_s: ext_p,
        infill_mm_s: p
            .infill_mm_s
            .map(|v| v.clamp(5.0, motion.max_speed_xy_mm_s)),
        solid_infill_mm_s: p
            .solid_infill_mm_s
            .or_else(|| {
                p.solid_infill_pct
                    .map(|pct| round1(ref_perim * pct / 100.0))
            })
            .map(|v| v.clamp(5.0, motion.max_speed_xy_mm_s)),
        first_layer_mm_s: p
            .first_layer_mm_s
            .or_else(|| p.first_layer_pct.map(|pct| round1(ref_perim * pct / 100.0)))
            .map(|v| v.clamp(5.0, motion.max_speed_xy_mm_s)),
        travel_speed_mm_s: p
            .travel_speed_mm_s
            .map(|v| v.clamp(5.0, motion.max_speed_xy_mm_s)),
        max_print_speed_mm_s: p
            .max_print_speed_mm_s
            .map(|v| v.clamp(5.0, motion.max_speed_xy_mm_s)),
        retract_on_crossing_only: p.retract_on_crossing_only,
        retract_min_travel_mm: p.retract_min_travel_mm.map(|v| v.clamp(0.0, 20.0)),
        extrusion_width_mm: resolve_width(p.extrusion_width_mm, p.extrusion_width_pct, nozzle)
            .map(|v| v.clamp(nozzle * 0.5, nozzle * 2.5)),
        first_layer_extrusion_width_mm: resolve_width(
            p.first_layer_extrusion_width_mm,
            p.first_layer_extrusion_width_pct,
            p.first_layer_height_mm
                .or_else(|| {
                    p.first_layer_height_pct
                        .map(|pct| round3(p.layer_height_mm.unwrap_or(0.2) * pct / 100.0))
                })
                .or(p.layer_height_mm)
                .unwrap_or(0.25),
        )
        .map(|v| v.clamp(nozzle * 0.5, nozzle * 3.0)),
        first_layer_height_mm: p.first_layer_height_mm,
        layer_height_mm: p.layer_height_mm,
        perimeters: p.perimeters.map(|v| v.clamp(1, 16)),
        adaptive_layer_height: None,
    }
}

fn build_network(
    id: &str,
    raw: &RawMachine,
    moonraker: Option<&RawMoonraker>,
    warnings: &mut Vec<ImportWarning>,
) -> Option<Network> {
    let proto_raw = raw.network_protocol.as_deref().map(str::to_ascii_lowercase);
    let host = raw.network_host.as_deref().filter(|s| !s.is_empty());

    let protocol = match proto_raw.as_deref() {
        Some("moonraker") => "moonraker".to_string(),
        Some("octoprint") => "octoprint".to_string(),
        Some(other) => {
            warnings.push(ImportWarning::info(
                id,
                format!(
                    "omitted network host type '{other}': only moonraker and octoprint bundle endpoints are imported"
                ),
            ));
            return None;
        }
        None => {
            if moonraker.is_some() && host.is_some() {
                "moonraker".to_string()
            } else {
                return None;
            }
        }
    };

    let Some(host_str) = host else {
        warnings.push(ImportWarning::info(
            id,
            format!("omitted [network] because {protocol} host address is empty"),
        ));
        return None;
    };

    let normalized_host = if host_str.starts_with("http://") || host_str.starts_with("https://") {
        host_str.to_string()
    } else {
        format!("http://{host_str}")
    };

    let port = if protocol == "moonraker" {
        Some(
            raw.network_port
                .or_else(|| moonraker.and_then(|m| m.port))
                .unwrap_or(7125),
        )
    } else {
        raw.network_port
    };

    Some(Network {
        protocol,
        host: Some(normalized_host),
        port,
        output_dir: None, // local_export is not imported from the bundle yet
        wake_on_upload: moonraker.is_some_and(|m| m.wake_on_upload),
        auto_start_print: false,
        power_device: None,
    })
}

fn reconcile_materials(
    raws: &[RawMaterial],
    machines: &[(String, MachineProfile, Vec<String>, RawMachine)],
    warnings: &mut Vec<ImportWarning>,
) -> Result<Vec<ImportedMaterial>> {
    // Group raw materials by canonical_id
    let mut grouped: BTreeMap<String, Vec<&RawMaterial>> = BTreeMap::new();
    for r in raws {
        grouped.entry(r.canonical_id.clone()).or_default().push(r);
    }

    let mut out = Vec::new();
    for (id, list) in grouped {
        let base_raw = list[0];
        let defaults = material_defaults(&id);

        let nozzle = base_raw
            .nozzle_temp_c
            .unwrap_or(defaults.nozzle)
            .clamp(150.0, 300.0);
        let nozzle_l1 = base_raw
            .first_layer_nozzle_temp_c
            .unwrap_or(nozzle)
            .clamp(150.0, 300.0);
        let bed = base_raw
            .bed_temp_c
            .unwrap_or(defaults.bed)
            .clamp(0.0, 130.0);
        let bed_l1 = base_raw
            .first_layer_bed_temp_c
            .unwrap_or(bed)
            .clamp(0.0, 130.0);
        let flow = base_raw
            .max_volumetric_flow_mm3_s
            .unwrap_or(defaults.flow)
            .clamp(0.1, 60.0);

        let fan_min = base_raw
            .fan_min_pct
            .unwrap_or(defaults.fan_min)
            .clamp(0.0, 100.0);
        let fan_max = base_raw
            .fan_max_pct
            .unwrap_or(defaults.fan_max)
            .max(fan_min)
            .clamp(0.0, 100.0);
        let bridge_fan = base_raw.bridge_fan_pct.unwrap_or(fan_max).clamp(0.0, 100.0);

        let mut overrides = BTreeMap::new();
        for item in &list {
            for (mach_id, _, _, raw_m) in machines {
                let m_lower = raw_m.source_name.to_ascii_lowercase();
                let matches_compat = item.compatible_printers.iter().any(|c| {
                    let cl = c.to_ascii_lowercase();
                    m_lower.contains(&cl) || cl.contains(&m_lower)
                });
                let matches_name = item.source_name.to_ascii_lowercase().contains(&m_lower)
                    || (raw_m.kinematics == Some(Kinematics::Delta)
                        && item.source_name.to_ascii_lowercase().contains("delta"));

                if (matches_compat || matches_name) && list.len() > 1 {
                    let over = build_material_override(
                        item, nozzle, nozzle_l1, bed, bed_l1, fan_min, fan_max, flow,
                    );
                    if over_has_any(&over) {
                        overrides.insert(mach_id.clone(), over);
                    }
                }
            }
        }

        let mat = Material {
            name: base_raw.display_name.clone(),
            // The vendor label says which polymer the melt model should use; a bundle with
            // no filament type keeps PLA, the same default a hand-written profile gets.
            polymer: base_raw
                .filament_type
                .as_deref()
                .map(Polymer::from_label)
                .unwrap_or_default(),
            nozzle_temp_c: nozzle,
            first_layer_nozzle_temp_c: nozzle_l1,
            bed_temp_c: bed,
            first_layer_bed_temp_c: bed_l1,
            max_volumetric_flow_mm3_s: flow,
            fan_min_pct: fan_min,
            fan_max_pct: fan_max,
            bridge_fan_pct: bridge_fan,
            disable_fan_first_layers: base_raw
                .disable_fan_first_layers
                .unwrap_or(defaults.disable_fan_layers),
            full_fan_speed_layer: base_raw
                .full_fan_speed_layer
                .unwrap_or(defaults.full_fan_layer),
            retract_multiplier: base_raw.retract_multiplier.unwrap_or(1.0).clamp(0.0, 3.0),
            retract_override_mm: base_raw.retract_override_mm.map(|v| v.clamp(0.0, 5.0)),
            // PrusaSlicer's wipe is an on/off switch with no length of its own, so an
            // imported material starts with the tip wipe off. Turn it on by hand.
            wipe_mm: 0.0,
            // The K value is per machine and firmware, so an imported material leaves
            // the firmware value alone instead of emitting a guessed M900.
            linear_advance_k: None,
            avoid_crossing_perimeters: base_raw
                .avoid_crossing_perimeters
                .unwrap_or(defaults.avoid_crossing),
            preferred_infill: base_raw
                .preferred_infill
                .clone()
                .unwrap_or_else(|| defaults.preferred_infill.to_string()),
            support_z_gap_mm: base_raw
                .support_z_gap_mm
                .unwrap_or(defaults.support_z_gap)
                .clamp(0.0, 1.0),
            support_interface_layers: 3,
            support_interface_spacing_mm: 0.45,
            auto_brim_mm: base_raw
                .auto_brim_mm
                .unwrap_or(defaults.auto_brim)
                .clamp(0.0, 20.0),
            first_layer_z_offset_mm: base_raw
                .first_layer_z_offset_mm
                .unwrap_or(0.0)
                .clamp(-0.2, 0.2),
            aux_fan_pct: 0.0,
            exhaust_fan_pct: 0.0,
            end_exhaust_fan_pct: 0.0,
            chamber_temp_c: 0.0,
            heat_soak_min: 0.0,
            shrinkage_xy_pct: 0.0,
            flow_ratio: 1.0,
            first_layer_flow_ratio: 1.05,
            // A vendor bundle gives no filament price or density; 1.24 g/cm3 is the
            // documented PLA fallback, and a zero cost hides the cost line.
            density_g_cm3: 1.24,
            cost_per_kg: 0.0,
            currency: String::new(),
            overrides,
        };

        if let Err(e) = mat.validate() {
            warnings.push(ImportWarning::caution(
                format!("materials.{id}"),
                format!("adjusted invalid material field: {e}"),
            ));
        }

        let source_names = list.iter().map(|r| r.source_name.clone()).collect();
        out.push(ImportedMaterial {
            id,
            material: mat,
            source_names,
        });
    }

    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn build_material_override(
    item: &RawMaterial,
    base_nozzle: f64,
    base_nozzle_l1: f64,
    base_bed: f64,
    base_bed_l1: f64,
    base_fan_min: f64,
    base_fan_max: f64,
    base_flow: f64,
) -> MaterialOverride {
    let mut o = MaterialOverride::default();
    if let Some(v) = item.nozzle_temp_c.map(|x| x.clamp(150.0, 300.0)) {
        if (v - base_nozzle).abs() > 1e-6 {
            o.nozzle_temp_c = Some(v);
        }
    }
    if let Some(v) = item
        .first_layer_nozzle_temp_c
        .map(|x| x.clamp(150.0, 300.0))
    {
        if (v - base_nozzle_l1).abs() > 1e-6 {
            o.first_layer_nozzle_temp_c = Some(v);
        }
    }
    if let Some(v) = item.bed_temp_c.map(|x| x.clamp(0.0, 130.0)) {
        if (v - base_bed).abs() > 1e-6 {
            o.bed_temp_c = Some(v);
        }
    }
    if let Some(v) = item.first_layer_bed_temp_c.map(|x| x.clamp(0.0, 130.0)) {
        if (v - base_bed_l1).abs() > 1e-6 {
            o.first_layer_bed_temp_c = Some(v);
        }
    }
    if let Some(v) = item.max_volumetric_flow_mm3_s.map(|x| x.clamp(0.1, 60.0)) {
        if (v - base_flow).abs() > 1e-6 {
            o.max_volumetric_flow_mm3_s = Some(v);
        }
    }
    if let Some(v) = item.fan_min_pct.map(|x| x.clamp(0.0, 100.0)) {
        if (v - base_fan_min).abs() > 1e-6 {
            o.fan_min_pct = Some(v);
        }
    }
    if let Some(v) = item.fan_max_pct.map(|x| x.clamp(0.0, 100.0)) {
        if (v - base_fan_max).abs() > 1e-6 {
            o.fan_max_pct = Some(v);
        }
    }
    o
}

fn over_has_any(o: &MaterialOverride) -> bool {
    o.nozzle_temp_c.is_some()
        || o.first_layer_nozzle_temp_c.is_some()
        || o.bed_temp_c.is_some()
        || o.first_layer_bed_temp_c.is_some()
        || o.max_volumetric_flow_mm3_s.is_some()
        || o.fan_min_pct.is_some()
        || o.fan_max_pct.is_some()
}

struct MatDefaults {
    nozzle: f64,
    bed: f64,
    flow: f64,
    fan_min: f64,
    fan_max: f64,
    disable_fan_layers: u32,
    full_fan_layer: u32,
    avoid_crossing: bool,
    preferred_infill: &'static str,
    support_z_gap: f64,
    auto_brim: f64,
}

fn material_defaults(id: &str) -> MatDefaults {
    match id {
        "petg" => MatDefaults {
            nozzle: 240.0,
            bed: 75.0,
            flow: 15.0,
            fan_min: 10.0,
            fan_max: 30.0,
            disable_fan_layers: 2,
            full_fan_layer: 0,
            avoid_crossing: true,
            preferred_infill: "gyroid",
            support_z_gap: 0.25,
            auto_brim: 0.0,
        },
        "asa" | "abs" => MatDefaults {
            nozzle: 260.0,
            bed: 95.0,
            flow: 16.0,
            fan_min: 0.0,
            fan_max: 20.0,
            disable_fan_layers: 4,
            full_fan_layer: 6,
            avoid_crossing: false,
            preferred_infill: "rectilinear",
            support_z_gap: 0.22,
            auto_brim: 5.0,
        },
        "tpu" => MatDefaults {
            nozzle: 230.0,
            bed: 45.0,
            flow: 3.5,
            fan_min: 40.0,
            fan_max: 60.0,
            disable_fan_layers: 0,
            full_fan_layer: 0,
            avoid_crossing: true,
            preferred_infill: "gyroid",
            support_z_gap: 0.25,
            auto_brim: 0.0,
        },
        "pla_plus" => MatDefaults {
            nozzle: 220.0,
            bed: 60.0,
            flow: 20.0,
            fan_min: 35.0,
            fan_max: 100.0,
            disable_fan_layers: 3,
            full_fan_layer: 5,
            avoid_crossing: false,
            preferred_infill: "gyroid",
            support_z_gap: 0.20,
            auto_brim: 0.0,
        },
        _ => MatDefaults {
            nozzle: 210.0,
            bed: 60.0,
            flow: 18.0,
            fan_min: 35.0,
            fan_max: 100.0,
            disable_fan_layers: 3,
            full_fan_layer: 5,
            avoid_crossing: false,
            preferred_infill: "rectilinear",
            support_z_gap: 0.20,
            auto_brim: 0.0,
        },
    }
}

fn detect_print_material_tag(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    for (kw, id) in [
        ("tpu", "tpu"),
        ("flex", "tpu"),
        ("petg", "petg"),
        ("asa", "asa"),
        ("pla+", "pla_plus"),
        ("pla plus", "pla_plus"),
    ] {
        if lower.contains(kw) {
            return Some(normalize_material_id(id));
        }
    }
    None
}

/// Map a print profile name to the preset it names, if it names exactly one. Reference
/// profiles are named after the machine and the intent (`[print:3DLS Strong]`,
/// `[print:FLSun Super Racer FAST]`, `[print:FLSun Super Racer STRONK]`), so the machine
/// words are ignored; a name that names two different presets is ambiguous and dropped.
fn detect_preset_tag(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    let mut found: Option<&'static str> = None;
    for word in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        let hit = match word {
            "draft" | "fast" | "speed" => "draft",
            "functional" => "functional",
            "strong" | "stronk" | "stonk" => "strong",
            "fine" | "detail" => "fine",
            _ => continue,
        };
        match found {
            Some(previous) if previous != hit => return None,
            Some(_) => {}
            None => found = Some(hit),
        }
    }
    found
}

fn map_phase1_infill(raw: &str, warnings: &mut Vec<ImportWarning>, scope: &str) -> String {
    // A pattern SliceBear can express is kept as written, including `auto`: a vendor
    // profile that lets the slicer choose must not arrive as a fixed pattern. Only
    // names SliceBear has no equivalent for reach the translation below.
    if let Ok(pat) = InfillPattern::parse(raw) {
        return pat.label().to_string();
    }
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "alignedrectilinear" | "monotonic" | "monotoniclines" | "concentric" | "lines" => {
            warnings.push(ImportWarning::info(
                scope,
                format!("mapped vendor infill pattern '{raw}' to 'rectilinear'"),
            ));
            "rectilinear".to_string()
        }
        // A name with no SliceBear equivalent is not a guess at a fixed pattern: let
        // the per-island solver choose, which beats pinning the profile to grid.
        _ => {
            warnings.push(ImportWarning::info(
                scope,
                format!(
                    "vendor infill pattern '{raw}' has no SliceBear equivalent; using 'auto' so the solver chooses per island"
                ),
            ));
            "auto".to_string()
        }
    }
}

fn resolve_width(abs: Option<f64>, pct: Option<f64>, ref_mm: f64) -> Option<f64> {
    abs.filter(|&v| v > 0.0)
        .or_else(|| pct.filter(|&p| p > 0.0).map(|p| round3(ref_mm * p / 100.0)))
}

fn clean_display_name(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        "Imported Printer".to_string()
    } else {
        s.to_string()
    }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::detect_preset_tag;

    #[test]
    fn intent_names_map_to_the_four_presets() {
        assert_eq!(detect_preset_tag("3DLS Strong"), Some("strong"));
        assert_eq!(
            detect_preset_tag("FLSun Super Racer STRONK"),
            Some("strong")
        );
        assert_eq!(detect_preset_tag("FLSun Super Racer FAST"), Some("draft"));
        assert_eq!(detect_preset_tag("Draft 0.28"), Some("draft"));
        assert_eq!(detect_preset_tag("Fine detail"), Some("fine"));
        assert_eq!(detect_preset_tag("Functional"), Some("functional"));
        assert_eq!(detect_preset_tag("3DLS- no shell"), None);
        assert_eq!(
            detect_preset_tag("Strong FAST"),
            None,
            "a name that names two presets is ambiguous"
        );
    }
}
