//! Result types shared by the live view and the analyses.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::diag::Diag;

/// Latest solution, cheap to read every UI frame.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Frame {
    /// Simulation time (s).
    pub t: f64,
    /// Last accepted time step (s).
    pub dt: f64,
    /// Node voltage per net id (net 0 = ground = 0 V).
    pub node_v: Vec<f64>,
    /// Per part (same order as `Circuit::parts`), per pin: current INTO the part (A).
    pub pin_i: Vec<Vec<f64>>,
    /// Per part: dissipated / delivered power (W, positive = absorbed).
    pub power: Vec<f64>,
    /// Per part: current delivered by a hidden internal supply (A): minus the
    /// sum of the pin currents. 0 for every part whose supply is a pin; non-zero
    /// for parts with internal rails (3-pin op-amp, logic gates with a `vdd`
    /// param), which the UI labels "internal supply".
    #[serde(default)]
    pub internal_i: Vec<f64>,
    /// Per part: names of the device readouts (`Device::readouts`), fixed at load.
    #[serde(default)]
    pub extra_names: Vec<Vec<String>>,
    /// Per part: readout values, same order as `extra_names` (NaN when a device skipped one).
    #[serde(default)]
    pub extra: Vec<Vec<f64>>,
    /// Per part: extra state shown in the UI (LED glow 0..1, switch state, regulator output target...).
    pub state: Vec<f64>,
    /// "x,y" -> net id for every connected grid point.
    pub net_of_point: BTreeMap<String, usize>,
    /// Net names by id.
    pub net_names: Vec<String>,
    /// Newton iterations used by the last step.
    pub iters: u32,
}

/// A scope sampler entry (`Live::set_sampler`, the WASM / native `sample`) with this bit set reads a part's readout
/// instead of a pin current: `index | READOUT_ENTRY | slot << 24` is readout `slot` of part `index` (in the order of
/// `Frame.extra_names`); without it `index | pin << 24` is the current into that pin. Part indexes stay below 2^23.
pub const READOUT_ENTRY: u32 = 1 << 23;

impl Frame {
    /// Voltage at a grid point, if the point is connected.
    pub fn v_at(&self, p: [i32; 2]) -> Option<f64> {
        self.net_of_point.get(&crate::circuit::point_key(p)).map(|&n| self.node_v[n])
    }

    /// The value of a sampler entry (see [`READOUT_ENTRY`]): a pin current or a readout; NaN when there is none.
    pub fn sample_entry(&self, e: u32) -> f64 {
        let sub = (e >> 24) as usize;
        if e & READOUT_ENTRY != 0 {
            let k = (e & (READOUT_ENTRY - 1)) as usize;
            return self.extra.get(k).and_then(|x| x.get(sub)).copied().unwrap_or(f64::NAN);
        }
        self.pin_i.get((e & 0x00FF_FFFF) as usize).and_then(|x| x.get(sub)).copied().unwrap_or(f64::NAN)
    }
}

/// What one `Live::advance` call did.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Report {
    /// Accepted steps.
    pub steps: u32,
    /// Rejected (retried) steps.
    pub rejected: u32,
    /// Simulation time reached.
    pub t: f64,
    /// Simulated seconds advanced in this call.
    pub advanced: f64,
    /// True if the call stopped because of the wall-time or step budget.
    pub budget_hit: bool,
    /// Wall time used (ms), 0 where no clock is available.
    pub wall_ms: f64,
    /// Errors stop the simulation (later calls do nothing until edit/reset).
    pub diags: Vec<Diag>,
    /// True if the simulation is stopped by an error.
    pub stopped: bool,
}

/// DC operating point.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct OpResult {
    pub node_v: Vec<f64>,
    pub net_names: Vec<String>,
    pub part_ids: Vec<String>,
    pub pin_i: Vec<Vec<f64>>,
    pub power: Vec<f64>,
    /// Newton iterations in total.
    pub iters: u32,
    /// How the point was found: "newton", "gmin", "source", "pseudo-transient", "transient".
    pub method: String,
    /// Warnings.
    pub diags: Vec<Diag>,
    /// Every part's readouts at the point (`@M1[rpm]`, crate::readouts), in part order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub readouts: Vec<Readout>,
}

/// One readout of a part as a signal value: `@M1[rpm]`, "rpm", 2987.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Readout {
    pub name: String,
    pub unit: String,
    pub value: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Series {
    /// "V(VOUT)", "I(R1)", "I(Q1.b)".
    pub name: String,
    /// "V" or "A".
    pub unit: String,
    #[serde(serialize_with = "bs_cols::ser", deserialize_with = "bs_cols::de")]
    pub values: Vec<f64>,
}

/// Waveforms: one x axis (`t`: time for tran, swept value for dc_sweep).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Waves {
    #[serde(serialize_with = "bs_cols::ser", deserialize_with = "bs_cols::de")]
    pub t: Vec<f64>,
    pub series: Vec<Series>,
    /// Name of the x axis: "time" or the swept source id.
    #[serde(default)]
    pub x_name: String,
    /// Warnings.
    #[serde(default)]
    pub diags: Vec<Diag>,
}

impl Waves {
    pub fn get(&self, name: &str) -> Option<&Series> {
        self.series.iter().find(|s| s.name == name)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AcSeries {
    /// "V(VOUT)".
    pub name: String,
    pub mag_db: Vec<f64>,
    pub phase_deg: Vec<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AcResult {
    pub f: Vec<f64>,
    pub series: Vec<AcSeries>,
    #[serde(default)]
    pub diags: Vec<Diag>,
}

impl AcSeries {
    /// No AC response at any frequency (every point at the -300 dB floor).
    pub fn is_zero(&self) -> bool {
        !self.mag_db.is_empty() && self.mag_db.iter().all(|&m| m <= -300.0)
    }
}

impl AcResult {
    pub fn get(&self, name: &str) -> Option<&AcSeries> {
        self.series.iter().find(|s| s.name == name)
    }
}
