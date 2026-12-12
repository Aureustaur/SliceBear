//! Section 11.2: Dynamic melt-zone thermal reservoir solver.

use crate::physics::hotend_model::{
    estimate_melt_capacity, MeltCapacityEstimate, PolymerThermalProps,
};
use crate::physics::traits::HotendTrait;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThermalMove {
    pub length_mm: f64,
    pub requested_speed_mm_s: f64,
    pub cross_section_mm2: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThermalMoveResult {
    pub allowed_speed_mm_s: f64,
    pub flow_mm3_s: f64,
    pub reservoir_charge: f64,
    pub throttled: bool,
}

#[derive(Debug, Clone)]
pub struct ThermalReservoirSolver {
    capacity: MeltCapacityEstimate,
    j_per_mm3: f64,
    energy_j: f64,
}

impl ThermalReservoirSolver {
    pub fn new(hotend: &HotendTrait, polymer: &PolymerThermalProps) -> Self {
        let capacity = estimate_melt_capacity(hotend, polymer);
        Self {
            energy_j: capacity.reservoir_energy_j,
            j_per_mm3: polymer.energy_per_mm3_j().max(1e-6),
            capacity,
        }
    }

    pub fn capacity(&self) -> MeltCapacityEstimate {
        self.capacity
    }

    pub fn charge_ratio(&self) -> f64 {
        if self.capacity.reservoir_energy_j <= 1e-6 {
            return 0.0;
        }
        (self.energy_j / self.capacity.reservoir_energy_j).clamp(0.0, 1.0)
    }

    pub fn solve_sequence(&mut self, moves: &[ThermalMove]) -> Vec<ThermalMoveResult> {
        moves.iter().map(|m| self.step(*m)).collect()
    }

    pub fn step(&mut self, mv: ThermalMove) -> ThermalMoveResult {
        let len = mv.length_mm.max(0.0);
        let req_speed = mv.requested_speed_mm_s.max(0.1);

        if mv.cross_section_mm2 <= 1e-9 || len <= 1e-9 {
            let dt = len / req_speed;
            let recharge_w = self.capacity.steady_flow_mm3_s * self.j_per_mm3 * 0.5;
            self.energy_j = (self.energy_j + recharge_w * dt).min(self.capacity.reservoir_energy_j);
            return ThermalMoveResult {
                allowed_speed_mm_s: req_speed,
                flow_mm3_s: 0.0,
                reservoir_charge: self.charge_ratio(),
                throttled: false,
            };
        }

        let req_flow = req_speed * mv.cross_section_mm2;
        let steady = self.capacity.steady_flow_mm3_s.max(0.1);
        let burst = self.capacity.burst_flow_mm3_s.max(steady);

        let max_flow = if self.energy_j > 0.05 * self.capacity.reservoir_energy_j {
            burst
        } else {
            steady
        };

        let mut flow = req_flow.min(max_flow);
        let mut allowed_speed = flow / mv.cross_section_mm2;
        let dt = len / allowed_speed.max(0.1);

        let net_flow = flow - steady;
        let delta_j = net_flow * self.j_per_mm3 * dt;

        if delta_j > self.energy_j {
            let max_extra_flow = (self.energy_j / (self.j_per_mm3 * dt)).max(0.0);
            flow = (steady + max_extra_flow).min(flow);
            allowed_speed = flow / mv.cross_section_mm2;
            self.energy_j = 0.0;
        } else {
            self.energy_j = (self.energy_j - delta_j).clamp(0.0, self.capacity.reservoir_energy_j);
        }

        ThermalMoveResult {
            allowed_speed_mm_s: (allowed_speed * 10.0).round() / 10.0,
            flow_mm3_s: (flow * 10.0).round() / 10.0,
            reservoir_charge: (self.charge_ratio() * 1000.0).round() / 1000.0,
            throttled: allowed_speed + 0.05 < req_speed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::traits::NozzleMaterial;

    fn sample_hotend() -> HotendTrait {
        HotendTrait {
            melt_zone_mm: 15.0,
            heater_watts: 60.0,
            nozzle_material: NozzleMaterial::Brass,
            thermal_mass_j_per_k: 10.0,
            max_temp_c: 300.0,
        }
    }

    #[test]
    fn allows_short_burst_then_throttles_sustained_overdraw() {
        let hotend = sample_hotend();
        let pla = PolymerThermalProps::pla(210.0);
        let mut solver = ThermalReservoirSolver::new(&hotend, &pla);
        let steady = solver.capacity().steady_flow_mm3_s;
        let area = 0.09;
        let burst_speed = (steady * 1.2) / area;

        let short = solver.step(ThermalMove {
            length_mm: 20.0,
            requested_speed_mm_s: burst_speed,
            cross_section_mm2: area,
        });
        assert!(!short.throttled);
        assert!(short.reservoir_charge < 1.0);

        let mut last = short;
        for _ in 0..100 {
            last = solver.step(ThermalMove {
                length_mm: 100.0,
                requested_speed_mm_s: burst_speed,
                cross_section_mm2: area,
            });
        }
        assert!(last.throttled);
        assert!(last.flow_mm3_s <= steady + 0.2);
    }

    #[test]
    fn travel_moves_recharge_thermal_reservoir() {
        let hotend = sample_hotend();
        let pla = PolymerThermalProps::pla(210.0);
        let mut solver = ThermalReservoirSolver::new(&hotend, &pla);
        let steady = solver.capacity().steady_flow_mm3_s;
        let area = 0.09;

        let after_burst = solver.step(ThermalMove {
            length_mm: 80.0,
            requested_speed_mm_s: (steady * 1.25) / area,
            cross_section_mm2: area,
        });
        let after_travel = solver.step(ThermalMove {
            length_mm: 150.0,
            requested_speed_mm_s: 150.0,
            cross_section_mm2: 0.0,
        });
        assert!(after_travel.reservoir_charge > after_burst.reservoir_charge);
    }
}
