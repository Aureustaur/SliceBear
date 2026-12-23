//! Verifies that the TOML profiles carry the values taken from the reference
//! Klipper, Moonraker and PrusaSlicer files.

use slicebear_core::config::{load_machine, load_materials, profile_drift, BoundShape, FlowLimit};
use slicebear_core::machine::Machine;
use slicebear_core::paths;

#[test]
fn bearpole_matches_the_klipper_reference() {
    let profile = load_machine(&paths::config_file("bearpole.toml")).unwrap();
    assert_eq!(profile.machine.name, "Bearpole");
    assert_eq!(profile.machine.id, "bearpole");
    assert!((profile.bounds.bed_radius_mm.unwrap() - 130.0).abs() < 1e-9);
    assert!((profile.bounds.max_z_mm - 336.999).abs() < 1e-9);
    assert!((profile.bounds.delta_radius_mm.unwrap() - 151.773201).abs() < 1e-9);
    assert!((profile.bounds.arm_length_mm.unwrap() - 315.0).abs() < 1e-9);

    let towers = profile.bounds.towers.as_ref().unwrap();
    assert!((towers.a_angle_deg - 210.651407).abs() < 1e-9);
    assert!((towers.b_angle_deg - 329.807653).abs() < 1e-9);
    assert!((towers.c_angle_deg - 90.0).abs() < 1e-9);
    assert!((towers.c_position_endstop_mm - 336.999).abs() < 1e-9);

    assert!((profile.motion.max_speed_xy_mm_s - 350.0).abs() < 1e-9);
    assert!((profile.motion.max_speed_z_mm_s - 200.0).abs() < 1e-9);
    assert!((profile.motion.max_accel_mm_s2 - 4000.0).abs() < 1e-9);
    assert!((profile.motion.travel_speed_mm_s - 280.0).abs() < 1e-9);
    assert!((profile.motion.max_print_speed_mm_s - 180.0).abs() < 1e-9);
    assert!(!profile.motion.allow_z_hop);

    assert!((profile.extruder.max_volumetric_flow_mm3_s - 14.1).abs() < 1e-9);
    assert!((profile.extruder.base_retract_mm - 0.5).abs() < 1e-9);
    assert!((profile.extruder.retract_speed_mm_s - 35.0).abs() < 1e-9);
    // Bearpole direct drive retracts uniformly on non-crossing travels too.
    assert!(!profile.extruder.retract_on_crossing_only);

    assert!((profile.cooling.min_spin_floor_pct - 12.0).abs() < 1e-9);
    assert!((profile.cooling.max_power_cap_pct - 40.0).abs() < 1e-9);
    // The VESC CPAP turbine takes about 80 ms to reach a new speed.
    assert!((profile.cooling.fan_lead_time_ms - 650.0).abs() < 1e-9);

    assert_eq!(profile.print.top_solid_layers, 4);
    assert_eq!(profile.print.bottom_solid_layers, 3);
    assert!((profile.print.infill_overlap_pct - 25.0).abs() < 1e-9);

    let network = profile.network.as_ref().unwrap();
    assert_eq!(network.port, Some(7125));
    assert_eq!(network.host.as_deref(), Some("http://bearpole.local"));
}

#[test]
fn three_dls_matches_the_prusaslicer_printer_profile() {
    let profile = load_machine(&paths::config_file("3dls.toml")).unwrap();
    assert_eq!(profile.machine.name, "3DLS");
    assert!((profile.bounds.bed_x_mm.unwrap() - 235.0).abs() < 1e-9);
    assert!((profile.bounds.bed_y_mm.unwrap() - 235.0).abs() < 1e-9);
    assert!((profile.bounds.max_z_mm - 210.0).abs() < 1e-9);

    assert!((profile.motion.max_speed_xy_mm_s - 300.0).abs() < 1e-9);
    assert!((profile.motion.max_speed_z_mm_s - 12.0).abs() < 1e-9);
    assert!((profile.motion.travel_speed_mm_s - 180.0).abs() < 1e-9);
    assert!((profile.motion.max_accel_mm_s2 - 1500.0).abs() < 1e-9);
    // INSTRUCTIONS.md 3.5 pins the leadscrew hop off even though the PrusaSlicer
    // profile asks for retract_lift = 0.2.
    assert!(!profile.motion.allow_z_hop);
    assert!((profile.motion.z_hop_mm).abs() < 1e-9);
    // [print:3DLS] only_retract_when_crossing_perimeters = 0.
    assert!(!profile.extruder.retract_on_crossing_only);

    assert!((profile.extruder.base_retract_mm - 0.8).abs() < 1e-9);
    assert!((profile.extruder.retract_speed_mm_s - 40.0).abs() < 1e-9);
    assert!((profile.extruder.retract_min_travel_mm - 0.5).abs() < 1e-9);

    assert!((profile.speeds.perimeter_mm_s - 70.0).abs() < 1e-9);
    assert!((profile.speeds.external_perimeter_mm_s - 50.0).abs() < 1e-9);
    // The dual 4010 radial fans spin up slowly.
    assert!((profile.cooling.fan_lead_time_ms - 350.0).abs() < 1e-9);
    assert!((profile.speeds.infill_mm_s - 85.0).abs() < 1e-9);
    assert!((profile.speeds.solid_infill_mm_s - 30.0).abs() < 1e-9);
    assert!((profile.speeds.first_layer_mm_s - 25.0).abs() < 1e-9);

    assert!((profile.machine.first_layer_extrusion_width_mm - 0.54).abs() < 1e-9);
    assert!((profile.machine.first_layer_height_mm - 0.2).abs() < 1e-9);
}

#[test]
fn the_two_machines_are_distinct_printers() {
    let bearpole = load_machine(&paths::config_file("bearpole.toml")).unwrap();
    let three_dls = load_machine(&paths::config_file("3dls.toml")).unwrap();

    assert_ne!(bearpole.machine.id, three_dls.machine.id);
    assert_ne!(bearpole.machine.kinematics, three_dls.machine.kinematics);
    assert_eq!(bearpole.bounds.shape, BoundShape::DeltaCone);
    assert_eq!(three_dls.bounds.shape, BoundShape::Box);

    // Each one talks to its own physical printer.
    let bearpole_net = bearpole.network.as_ref().unwrap();
    assert_eq!(bearpole_net.protocol, "moonraker");
    assert_eq!(bearpole_net.host.as_deref(), Some("http://bearpole.local"));
    let three_dls_net = three_dls.network.as_ref().unwrap();
    assert_eq!(three_dls_net.protocol, "octoprint");
    assert_eq!(three_dls_net.host.as_deref(), Some("http://printer.local"));
}

#[test]
fn each_machine_keeps_its_own_print_profile_per_material() {
    let bearpole = load_machine(&paths::config_file("bearpole.toml")).unwrap();
    let three_dls = load_machine(&paths::config_file("3dls.toml")).unwrap();

    // PLA defaults differ because the machines are different printers.
    assert_eq!(bearpole.print.top_solid_layers, 4);
    assert_eq!(three_dls.print.top_solid_layers, 3);
    assert!((bearpole.motion.travel_speed_mm_s - 280.0).abs() < 1e-9);
    assert!((three_dls.motion.travel_speed_mm_s - 180.0).abs() < 1e-9);

    // With no material profile both keep their own machine defaults.
    assert!(
        !bearpole
            .for_material("pla")
            .extruder
            .retract_on_crossing_only
    );
    assert!(
        !three_dls
            .for_material("pla")
            .extruder
            .retract_on_crossing_only
    );
    assert_eq!(bearpole.for_material("pla").print.top_solid_layers, 4);

    // Tuned Bearpole PETG speeds (stays within Bearpole's 14.1 mm3/s melt ceiling).
    let petg_bearpole = bearpole.for_material("petg");
    assert_eq!(petg_bearpole.print.top_solid_layers, 5);
    assert_eq!(petg_bearpole.print.bottom_solid_layers, 4);
    assert!((petg_bearpole.motion.travel_speed_mm_s - 200.0).abs() < 1e-9);
    assert!((petg_bearpole.speeds.perimeter_mm_s - 80.0).abs() < 1e-9);
    assert!((petg_bearpole.speeds.solid_infill_mm_s - 60.0).abs() < 1e-9);
    assert!((petg_bearpole.motion.max_print_speed_mm_s - 120.0).abs() < 1e-9);

    // [print:3DLS PETG] flips the retraction policy that PLA on the same machine uses.
    let petg_3dls = three_dls.for_material("petg");
    assert_eq!(petg_3dls.print.top_solid_layers, 6);
    assert!((petg_3dls.motion.travel_speed_mm_s - 100.0).abs() < 1e-9);
    assert!((petg_3dls.speeds.infill_mm_s - 100.0).abs() < 1e-9);
    assert!(petg_3dls.extruder.retract_on_crossing_only);
    // The block is self-contained: it carries the values [print:3DLS PETG] states
    // explicitly instead of inheriting whatever the PLA base happens to say.
    assert!((petg_3dls.speeds.external_perimeter_mm_s - 50.0).abs() < 1e-9);
    assert!((petg_3dls.speeds.solid_infill_mm_s - 30.0).abs() < 1e-9);
    assert!((petg_3dls.speeds.first_layer_mm_s - 25.0).abs() < 1e-9);
    assert!((petg_3dls.print.infill_overlap_pct - 10.0).abs() < 1e-9);
    assert!((petg_bearpole.print.infill_overlap_pct - 25.0).abs() < 1e-9);

    // [print:FLSun Super Racer TPU!!]: no infill, wide beads, thicker first layer.
    let tpu_bearpole = bearpole.for_material("tpu");
    assert!((tpu_bearpole.machine.extrusion_width_mm - 0.9).abs() < 1e-9);
    assert!((tpu_bearpole.machine.first_layer_extrusion_width_mm - 1.125).abs() < 1e-9);
    assert!((tpu_bearpole.machine.first_layer_height_mm - 0.3).abs() < 1e-9);
    assert!((tpu_bearpole.speeds.perimeter_mm_s - 65.0).abs() < 1e-9);
    assert_eq!(tpu_bearpole.print.infill_density_pct, Some(0.0));
    assert!((tpu_bearpole.print.infill_overlap_pct - 25.0).abs() < 1e-9);
    // The material's fill is resolved into the profile, not looked up again later.
    assert_eq!(petg_3dls.print.infill_density_pct, Some(15.0));
    assert_eq!(petg_3dls.print.infill_pattern.as_deref(), Some("grid"));
    assert_eq!(three_dls.for_material("pla").print.infill_density_pct, None);

    // All three fleet machines now carry tuned ASA print profiles.
    let k1 = load_machine(&paths::config_file("k1.toml")).unwrap();
    for (name, machine) in [("bearpole", &bearpole), ("3dls", &three_dls), ("k1", &k1)] {
        let asa = machine.for_material("asa");
        assert_eq!(
            asa.print.infill_density_pct,
            Some(20.0),
            "{name} ASA infill"
        );
        assert_eq!(
            asa.print.infill_pattern.as_deref(),
            Some("rectilinear"),
            "{name} ASA pattern"
        );
        assert_eq!(asa.print.perimeters, Some(3), "{name} ASA perimeters");
    }
}

#[test]
fn machine_builders_accept_the_reconciled_profiles() {
    for name in ["bearpole.toml", "3dls.toml", "k1.toml"] {
        let profile = load_machine(&paths::config_file(name)).unwrap();
        Machine::new(profile).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

#[test]
fn creality_k1_profile_loads_and_validates() {
    let profile = load_machine(&paths::config_file("k1.toml")).unwrap();
    assert_eq!(profile.machine.id, "k1");
    assert_eq!(profile.machine.name, "Creality K1");
    assert_eq!(profile.bounds.shape, BoundShape::Box);
    assert!((profile.bounds.bed_x_mm.unwrap() - 220.0).abs() < 1e-9);
    assert!((profile.bounds.bed_y_mm.unwrap() - 220.0).abs() < 1e-9);
    assert!((profile.bounds.max_z_mm - 250.0).abs() < 1e-9);
    assert_eq!(profile.probe.probe_type, "load_cell");
    assert!((profile.extruder.max_volumetric_flow_mm3_s - 22.0).abs() < 1e-9);
    assert!((profile.extruder.base_retract_mm - 0.6).abs() < 1e-9);
    assert_eq!(profile.network.as_ref().unwrap().protocol, "moonraker");
    Machine::new(profile).unwrap();
}

#[test]
fn asa_profiles_exist_and_resolve_for_all_machines() {
    let library = load_materials(&paths::config_file("materials.toml")).unwrap();
    let asa = library.get("asa").unwrap();
    for id in ["bearpole", "3dls", "k1"] {
        let machine = load_machine(&paths::config_file(&format!("{id}.toml"))).unwrap();
        let resolved_print = machine.for_material("asa");
        assert!(
            machine.print.materials.contains_key("asa"),
            "{id} must define [print.materials.asa]"
        );
        assert_eq!(resolved_print.print.infill_density_pct, Some(20.0));
        let mat = asa.resolved(id);
        assert!((mat.nozzle_temp_c - 260.0).abs() < 1e-9, "{id} ASA nozzle");
        assert!(
            (mat.first_layer_nozzle_temp_c - 265.0).abs() < 1e-9,
            "{id} ASA L0 nozzle"
        );
        assert!((mat.bed_temp_c - 100.0).abs() < 1e-9, "{id} ASA bed");
        assert!(mat.fan_min_pct == 0.0, "{id} ASA fan min");
        assert!(mat.fan_max_pct <= 15.0, "{id} ASA fan max");
    }
    // Bearpole CPAP stays gentler for ASA than PLA (8%) and PETG (4%).
    assert!(
        asa.resolved("bearpole").fan_max_pct
            < library
                .get("petg")
                .unwrap()
                .resolved("bearpole")
                .fan_max_pct
    );
}

#[test]
fn material_overrides_follow_each_machine() {
    let library = load_materials(&paths::config_file("materials.toml")).unwrap();

    let pla = library.get("pla").unwrap();
    let on_bearpole = pla.resolved("bearpole");
    assert!((on_bearpole.nozzle_temp_c - 210.0).abs() < 1e-9);
    assert!((on_bearpole.first_layer_nozzle_temp_c - 225.0).abs() < 1e-9);
    assert!((on_bearpole.bed_temp_c - 65.0).abs() < 1e-9);
    assert!((on_bearpole.fan_min_pct - 4.0).abs() < 1e-9);
    assert!((on_bearpole.fan_max_pct - 8.0).abs() < 1e-9);

    let on_3dls = pla.resolved("3dls");
    assert!((on_3dls.nozzle_temp_c - 205.0).abs() < 1e-9);
    assert!((on_3dls.first_layer_nozzle_temp_c - 215.0).abs() < 1e-9);
    assert!((on_3dls.bed_temp_c - 60.0).abs() < 1e-9);
    assert!((on_3dls.fan_min_pct - 35.0).abs() < 1e-9);
    assert!((on_3dls.fan_max_pct - 100.0).abs() < 1e-9);

    let petg = library.get("petg").unwrap().resolved("bearpole");
    assert!((petg.nozzle_temp_c - 240.0).abs() < 1e-9);
    assert!((petg.first_layer_nozzle_temp_c - 245.0).abs() < 1e-9);
    assert!((petg.bed_temp_c - 80.0).abs() < 1e-9);
    assert!((petg.fan_max_pct - 4.0).abs() < 1e-9);

    let asa = library.get("asa").unwrap().resolved("3dls");
    assert!((asa.nozzle_temp_c - 260.0).abs() < 1e-9);
    assert!((asa.bed_temp_c - 100.0).abs() < 1e-9);
    assert!((asa.fan_max_pct - 15.0).abs() < 1e-9);
}

#[test]
fn effective_flow_is_clamped_by_the_machine() {
    let bearpole = load_machine(&paths::config_file("bearpole.toml")).unwrap();
    let three_dls = load_machine(&paths::config_file("3dls.toml")).unwrap();
    let library = load_materials(&paths::config_file("materials.toml")).unwrap();
    let pla = library.get("pla").unwrap();

    let on_bearpole = FlowLimit::resolve(
        bearpole.extruder.max_volumetric_flow_mm3_s,
        pla.max_volumetric_flow_mm3_s,
    );
    assert!((on_bearpole.effective - 14.1).abs() < 1e-9);

    let on_3dls = FlowLimit::resolve(
        three_dls.extruder.max_volumetric_flow_mm3_s,
        pla.max_volumetric_flow_mm3_s,
    );
    // The Lion PLA 3DLS profile leaves the filament limit open, so the K1 melt-zone
    // cap is the binding value.
    assert!((on_3dls.effective - 22.0).abs() < 1e-9);

    let petg = library.get("petg").unwrap();
    let petg_bearpole = FlowLimit::resolve(
        bearpole.extruder.max_volumetric_flow_mm3_s,
        petg.max_volumetric_flow_mm3_s,
    );
    assert!((petg_bearpole.effective - 14.1).abs() < 1e-9);
}

#[test]
fn profile_drift_names_the_calibrated_values() {
    let shipped = load_machine(&paths::config_file("bearpole.toml")).unwrap();
    assert!(profile_drift(&shipped, &shipped).is_empty());

    let mut active = shipped.clone();
    active.bounds.max_z_mm -= 0.125;
    active.bounds.cone_start_z_mm = active.bounds.cone_start_z_mm.map(|z| z - 0.125);
    active.extruder.max_volumetric_flow_mm3_s -= 0.8;
    if let Some(towers) = active.bounds.towers.as_mut() {
        towers.a_position_endstop_mm -= 0.125;
    }
    let drift = profile_drift(&active, &shipped);
    let fields: Vec<&str> = drift.iter().map(|item| item.field).collect();
    assert_eq!(
        fields,
        [
            "max Z (mm)",
            "cone start Z (mm)",
            "flow limit (mm3/s)",
            "tower A endstop (mm)"
        ]
    );
    assert_eq!(drift[0].active, "336.874");
    assert_eq!(drift[0].shipped, "336.999");
    assert_eq!(drift[2].shipped, "14.1");
}

#[test]
fn a_widened_delta_cone_is_rejected() {
    let mut profile = load_machine(&paths::config_file("bearpole.toml")).unwrap();
    profile.bounds.cone_start_z_mm = Some(200.0);
    let error = Machine::new(profile).unwrap_err();
    assert!(error.to_string().contains("cone_start_z_mm"));
}

#[test]
fn a_ceiling_above_the_endstops_is_rejected() {
    let mut profile = load_machine(&paths::config_file("bearpole.toml")).unwrap();
    profile.bounds.max_z_mm = 340.0;
    let error = Machine::new(profile).unwrap_err();
    assert!(error.to_string().contains("endstop"));
}

#[test]
fn a_large_z_hop_on_the_leadscrew_machine_is_rejected() {
    let mut profile = load_machine(&paths::config_file("3dls.toml")).unwrap();
    profile.motion.allow_z_hop = true;
    profile.motion.z_hop_mm = 2.0;
    let error = Machine::new(profile).unwrap_err();
    assert!(error.to_string().contains("hop"));
}

#[test]
fn a_hop_without_a_height_is_rejected() {
    let mut profile = load_machine(&paths::config_file("bearpole.toml")).unwrap();
    profile.motion.allow_z_hop = true;
    profile.motion.z_hop_mm = 0.0;
    assert!(Machine::new(profile).is_ok());

    let mut profile = load_machine(&paths::config_file("bearpole.toml")).unwrap();
    profile.motion.allow_z_hop = false;
    profile.motion.z_hop_mm = 0.4;
    let error = Machine::new(profile).unwrap_err();
    assert!(error.to_string().contains("z_hop_mm must be 0"));
}
