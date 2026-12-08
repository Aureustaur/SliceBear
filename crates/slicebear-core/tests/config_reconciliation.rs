//! Verifies that the TOML profiles carry the values taken from the reference
//! Klipper, Moonraker and PrusaSlicer files.

use slicebear_core::config::{load_machine, load_materials, FlowLimit};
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

    assert!((profile.extruder.max_volumetric_flow_mm3_s - 15.0).abs() < 1e-9);
    assert!((profile.extruder.base_retract_mm - 1.2).abs() < 1e-9);
    assert!((profile.extruder.retract_speed_mm_s - 35.0).abs() < 1e-9);

    assert!((profile.cooling.min_spin_floor_pct - 12.0).abs() < 1e-9);
    assert!((profile.cooling.max_power_cap_pct - 40.0).abs() < 1e-9);

    assert_eq!(profile.print.top_solid_layers, 4);
    assert_eq!(profile.print.bottom_solid_layers, 3);
    assert!((profile.print.infill_overlap_pct - 25.0).abs() < 1e-9);

    let network = profile.network.as_ref().unwrap();
    assert_eq!(network.port, Some(7125));
    assert_eq!(network.host.as_deref(), Some("http://10.200.254.50"));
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
    assert!(!profile.motion.allow_z_hop);
    assert!((profile.motion.z_hop_mm).abs() < 1e-9);

    assert!((profile.extruder.base_retract_mm - 0.8).abs() < 1e-9);
    assert!((profile.extruder.retract_speed_mm_s - 40.0).abs() < 1e-9);
    assert!((profile.extruder.retract_min_travel_mm - 0.5).abs() < 1e-9);

    assert!((profile.speeds.perimeter_mm_s - 70.0).abs() < 1e-9);
    assert!((profile.speeds.external_perimeter_mm_s - 50.0).abs() < 1e-9);
    assert!((profile.speeds.infill_mm_s - 85.0).abs() < 1e-9);
    assert!((profile.speeds.solid_infill_mm_s - 30.0).abs() < 1e-9);
    assert!((profile.speeds.first_layer_mm_s - 30.0).abs() < 1e-9);

    assert!((profile.machine.first_layer_extrusion_width_mm - 0.54).abs() < 1e-9);
    assert!((profile.machine.first_layer_height_mm - 0.2).abs() < 1e-9);
}

#[test]
fn machine_builders_accept_the_reconciled_profiles() {
    for name in ["bearpole.toml", "3dls.toml"] {
        let profile = load_machine(&paths::config_file(name)).unwrap();
        Machine::new(profile).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

#[test]
fn material_overrides_follow_each_machine() {
    let library = load_materials(&paths::config_file("materials.toml")).unwrap();

    let pla = library.get("pla").unwrap();
    let on_bearpole = pla.resolved("bearpole");
    assert!((on_bearpole.nozzle_temp_c - 210.0).abs() < 1e-9);
    assert!((on_bearpole.first_layer_nozzle_temp_c - 225.0).abs() < 1e-9);
    assert!((on_bearpole.bed_temp_c - 65.0).abs() < 1e-9);
    assert!((on_bearpole.fan_min_pct - 25.0).abs() < 1e-9);
    assert!((on_bearpole.fan_max_pct - 75.0).abs() < 1e-9);

    let on_3dls = pla.resolved("3dls");
    assert!((on_3dls.nozzle_temp_c - 205.0).abs() < 1e-9);
    assert!((on_3dls.first_layer_nozzle_temp_c - 215.0).abs() < 1e-9);
    assert!((on_3dls.bed_temp_c - 60.0).abs() < 1e-9);
    assert!((on_3dls.fan_min_pct - 35.0).abs() < 1e-9);
    assert!((on_3dls.fan_max_pct - 100.0).abs() < 1e-9);

    let petg = library.get("petg").unwrap().resolved("bearpole");
    assert!((petg.nozzle_temp_c - 240.0).abs() < 1e-9);
    assert!((petg.first_layer_nozzle_temp_c - 245.0).abs() < 1e-9);
    assert!((petg.bed_temp_c - 75.0).abs() < 1e-9);

    let asa = library.get("asa").unwrap().resolved("3dls");
    assert!((asa.nozzle_temp_c - 260.0).abs() < 1e-9);
    assert!((asa.bed_temp_c - 95.0).abs() < 1e-9);
    assert!((asa.fan_max_pct - 20.0).abs() < 1e-9);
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
    assert!((on_bearpole.effective - 15.0).abs() < 1e-9);

    let on_3dls = FlowLimit::resolve(
        three_dls.extruder.max_volumetric_flow_mm3_s,
        pla.max_volumetric_flow_mm3_s,
    );
    assert!((on_3dls.effective - 18.0).abs() < 1e-9);

    let petg = library.get("petg").unwrap();
    let petg_bearpole = FlowLimit::resolve(
        bearpole.extruder.max_volumetric_flow_mm3_s,
        petg.max_volumetric_flow_mm3_s,
    );
    assert!((petg_bearpole.effective - 15.0).abs() < 1e-9);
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
