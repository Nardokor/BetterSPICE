#![forbid(unsafe_code)]
//! bs-wasm: wasm-bindgen wrapper around bs-engine for the live view.
//!
//! JS API (built by `scripts/build-wasm.ps1` into `ui/src/engine/wasm/pkg`):
//!
//! ```ts
//! import init, { Engine, op, tran, ac, dcSweep, validate, version } from './pkg/bs_wasm.js';
//! await init();
//! const eng = new Engine(bscJson);          // throws EngineError { message, diags: Diag[] }
//! const rep = eng.advance(1e-3, 2000);      // sim seconds, max steps -> Report
//! const f = eng.frame();                    // { t, dt, iters, nodeV: Float64Array, pinI: Float64Array[] per part,
//!                                           //   pinIFlat + pinOffsets, power, state, internalI: Float64Array, netOfPoint }
//!                                           // the same object is refilled in place on every call (new after edit)
//! eng.sample(nets: Int32Array, parts: Uint32Array, out: Float64Array) // out = [t, V(nets)..., I(part pin 0)...]
//! eng.digitalChannels(); eng.takeDigital(); // logic analyzer: [{name,width,part}], { t, ch: Uint32Array, value }
//! eng.takeLogs();                           // [{ t, part, text }] from ctrl print/log
//! // pin current of part k, pin j: f.pinI[k][j] == f.pinIFlat[f.pinOffsets[k] + j]  (part order = eng.partIds())
//! eng.setParam('R1', 'r', 2200);            // throws EngineError
//! eng.edit(newBscJson);                     // topology edit, keeps state where nets survive
//! eng.diags();                              // Diag[]: load warnings + diags of the last advance
//! eng.netOfPoint();                         // { "x,y": netId }   (changes only on edit)
//! eng.netNames(); eng.partIds();
//! op(json); tran(json, stop, maxStep); tranArrays(json, stop, maxStep); tranPick(json, stop, maxStep, names); netMap(json); ac(json, source, fStart, fStop, ptsPerDec);
//! dcSweep(json, source, start, stop, step, names?); validate(json); fourier(t, y, f0, harmonics?, grid?, periods?, settle?); wavemath(t, series, name)  // plain JS objects; analyses throw EngineError
//! ```
//!
//! Errors are thrown as a JS `Error` whose `name` is `"EngineError"`, `message` is the first error's
//! message plus its fix, and `diags` is the full Diag array (same JSON as `bs_engine::Diag`).

#![allow(unused_imports, dead_code)]
use js_sys::{Array, Float64Array, Object, Reflect, Uint32Array, JSON};
use wasm_bindgen::prelude::*;

fn parse_js(json: &str) -> JsValue {
    JSON::parse(json).unwrap_or(JsValue::NULL)
}

fn to_js<T: serde::Serialize>(v: &T) -> JsValue {
    match serde_json::to_string(v) {
        Ok(s) => parse_js(&s),
        Err(_) => JsValue::NULL,
    }
}

fn set(o: &Object, k: &str, v: &JsValue) {
    put(o, &JsValue::from_str(k), v);
}

/// Sets a property of an object made here. It cannot fail: only a frozen object or a proxy refuses one.
fn put(o: &JsValue, k: &JsValue, v: &JsValue) {
    let _ = Reflect::set(o, k, v);
}

/// Build the thrown error from a list of diags (any serializable Diag shape).
fn engine_error(diags_json: &str, first_message: &str) -> JsValue {
    let e = js_sys::Error::new(first_message);
    e.set_name("EngineError");
    put(&e, &JsValue::from_str("diags"), &parse_js(diags_json));
    e.into()
}

#[cfg(feature = "engine")]
mod imp {
    use super::*;
    use bs_engine as e;

    pub fn throw(d: &[e::Diag]) -> JsValue {
        let first = d
            .iter()
            .find(|x| x.severity == e::Severity::Error)
            .or(d.first())
            .map(|x| format!("{} {}", x.message, x.fix))
            .unwrap_or_else(|| "The engine reported an error without details.".into());
        engine_error(&serde_json::to_string(d).unwrap_or_else(|_| "[]".into()), &first)
    }

    fn load(json: &str) -> Result<e::Circuit, JsValue> {
        e::load(json).map_err(|d| throw(&d))
    }

    /// Persistent frame object: typed arrays allocated once per topology, refilled in place by `frame()`.
    struct FrameJs {
        obj: Object,
        node_v: Float64Array,
        pin_flat: Float64Array,
        power: Float64Array,
        state: Float64Array,
        internal: Float64Array,
        /// flattened pin currents (Rust side), reused
        flat: Vec<f64>,
        /// device readouts: per part (object, keys) for `extra[id][name]`, plus a flat typed array
        extra_objs: Vec<(Object, Vec<JsValue>)>,
        extra_flat: Float64Array,
        extra_buf: Vec<f64>,
        k_t: JsValue,
        k_dt: JsValue,
        k_iters: JsValue,
    }

    impl FrameJs {
        fn new(f: &e::Frame, nop: &JsValue, ids: &[String]) -> FrameJs {
            let o = Object::new();
            // readouts: fixed slots per part, allocated once per topology
            let extra = Object::new();
            let names = Array::new();
            let mut extra_objs = Vec::new();
            let mut eoffs = vec![0u32];
            for (k, nm) in f.extra_names.iter().enumerate() {
                let po = Object::new();
                let keys: Vec<JsValue> = nm.iter().map(|n| JsValue::from_str(n)).collect();
                names.push(&nm.iter().map(|n| JsValue::from_str(n)).collect::<Array>());
                if !nm.is_empty() {
                    if let Some(id) = ids.get(k) {
                        set(&extra, id, &po);
                    }
                }
                eoffs.push(eoffs[k] + nm.len() as u32);
                extra_objs.push((po, keys));
            }
            let extra_flat = Float64Array::new_with_length(*eoffs.last().unwrap_or(&0));
            set(&o, "extra", &extra);
            set(&o, "extraNames", &names);
            set(&o, "extraFlat", &extra_flat);
            set(&o, "extraOffsets", &Uint32Array::from(&eoffs[..]));
            let node_v = Float64Array::new_with_length(f.node_v.len() as u32);
            let total: usize = f.pin_i.iter().map(|p| p.len()).sum();
            let pin_flat = Float64Array::new_with_length(total as u32);
            let mut offs = Vec::with_capacity(f.pin_i.len() + 1);
            let mut acc = 0u32;
            for p in &f.pin_i {
                offs.push(acc);
                acc += p.len() as u32;
            }
            offs.push(acc);
            let per_part = Array::new();
            for k in 0..f.pin_i.len() {
                per_part.push(&pin_flat.subarray(offs[k], offs[k + 1]));
            }
            let power = Float64Array::new_with_length(f.power.len() as u32);
            let state = Float64Array::new_with_length(f.state.len() as u32);
            let internal = Float64Array::new_with_length(f.pin_i.len() as u32);
            set(&o, "nodeV", &node_v);
            set(&o, "pinI", &per_part);
            set(&o, "pinIFlat", &pin_flat);
            set(&o, "pinOffsets", &Uint32Array::from(&offs[..]));
            set(&o, "power", &power);
            set(&o, "state", &state);
            set(&o, "internalI", &internal);
            set(&o, "netOfPoint", nop);
            FrameJs {
                obj: o,
                node_v,
                pin_flat,
                power,
                state,
                internal,
                flat: Vec::with_capacity(total),
                extra_objs,
                extra_buf: Vec::with_capacity(extra_flat.length() as usize),
                extra_flat,
                k_t: JsValue::from_str("t"),
                k_dt: JsValue::from_str("dt"),
                k_iters: JsValue::from_str("iters"),
            }
        }
        fn fits(&self, f: &e::Frame) -> bool {
            self.node_v.length() as usize == f.node_v.len()
                && self.pin_flat.length() as usize == f.pin_i.iter().map(|p| p.len()).sum::<usize>()
                && self.power.length() as usize == f.power.len()
                && self.state.length() as usize == f.state.len()
                && self.internal.length() as usize == f.pin_i.len()
                && self.extra_objs.len() == f.extra.len()
                && self.extra_objs.iter().zip(&f.extra).all(|(o, v)| o.1.len() == v.len())
        }
        fn fill(&mut self, f: &e::Frame) {
            put(&self.obj, &self.k_t, &JsValue::from_f64(f.t));
            put(&self.obj, &self.k_dt, &JsValue::from_f64(f.dt));
            put(&self.obj, &self.k_iters, &JsValue::from_f64(f.iters as f64));
            self.node_v.copy_from(&f.node_v);
            self.flat.clear();
            for p in &f.pin_i {
                self.flat.extend_from_slice(p);
            }
            self.pin_flat.copy_from(&self.flat);
            self.power.copy_from(&f.power);
            self.state.copy_from(&f.state);
            if f.internal_i.len() == f.pin_i.len() {
                self.internal.copy_from(&f.internal_i);
            }
            if self.extra_flat.length() > 0 {
                self.extra_buf.clear();
                for ((po, keys), vals) in self.extra_objs.iter().zip(&f.extra) {
                    for (k, &v) in keys.iter().zip(vals) {
                        put(po, k, &JsValue::from_f64(v));
                        self.extra_buf.push(v);
                    }
                }
                self.extra_flat.copy_from(&self.extra_buf);
            }
        }
    }

    /// Reused advance report object (plain numbers; `diags` is a fresh array, empty on the hot path).
    struct ReportJs {
        obj: Object,
        keys: [JsValue; 8],
    }

    impl ReportJs {
        fn new() -> ReportJs {
            let k = |s: &str| JsValue::from_str(s);
            ReportJs { obj: Object::new(), keys: [k("steps"), k("rejected"), k("t"), k("advanced"), k("budget_hit"), k("wall_ms"), k("stopped"), k("diags")] }
        }
        fn fill(&self, r: &e::Report) -> JsValue {
            let o = &self.obj;
            let k = &self.keys;
            put(o, &k[0], &JsValue::from_f64(r.steps as f64));
            put(o, &k[1], &JsValue::from_f64(r.rejected as f64));
            put(o, &k[2], &JsValue::from_f64(r.t));
            put(o, &k[3], &JsValue::from_f64(r.advanced));
            put(o, &k[4], &JsValue::from_bool(r.budget_hit));
            put(o, &k[5], &JsValue::from_f64(r.wall_ms));
            put(o, &k[6], &JsValue::from_bool(r.stopped));
            let d: JsValue = if r.diags.is_empty() { Array::new().into() } else { to_js(&r.diags) };
            put(o, &k[7], &d);
            o.clone().into()
        }
    }

    #[wasm_bindgen]
    pub struct Engine {
        live: e::Live,
        load_diags: Vec<e::Diag>,
        last_diags: Vec<e::Diag>,
        /// `{ "x,y": netId }` as a JS object, rebuilt only on load / edit and attached to every frame.
        nop: JsValue,
        fjs: Option<FrameJs>,
        rjs: ReportJs,
    }

    fn make_live(c: &e::Circuit) -> Result<e::Live, JsValue> {
        #[allow(unused_mut)]
        let mut live = e::Live::new(c).map_err(|d| throw(&d))?;
        // No clock in wasm: the engine's budget is max_wall_ms * steps_per_ms, so 1 step per "ms"
        // turns advance's second argument into an exact step budget.
        #[cfg(feature = "live-steps")]
        live.set_steps_per_ms(1.0);
        Ok(live)
    }

    #[wasm_bindgen]
    impl Engine {
        /// Parse, validate and solve the DC operating point. Throws EngineError with the Diags.
        #[wasm_bindgen(constructor)]
        pub fn new(bsc_json: &str) -> Result<Engine, JsValue> {
            let c = load(bsc_json)?;
            let mut load_diags = c.diags.clone();
            load_diags.extend(e::Live::setup_note(&c));
            let live = make_live(&c)?;
            let nop = to_js(&c.net_of_point);
            Ok(Engine { live, load_diags, last_diags: vec![], nop, fjs: None, rjs: ReportJs::new() })
        }

        /// Step until `sim_seconds` of simulated time passed or `max_steps` accepted steps were taken.
        /// Returns `{ steps, rejected, t, advanced, budget_hit, wall_ms, diags, stopped }`. The object is
        /// reused between calls (read it before the next call); no JSON on this path unless diags exist.
        pub fn advance(&mut self, sim_seconds: f64, max_steps: f64) -> JsValue {
            let r = self.live.advance(sim_seconds, max_steps.max(1.0));
            let out = self.rjs.fill(&r);
            self.last_diags = r.diags;
            out
        }

        /// Change the live max step (s) without a reload, e.g. when the timebase drops below the circuit's dt.
        /// `load` / `edit` restore the circuit's own `sim.dt`.
        #[wasm_bindgen(js_name = setDt)]
        pub fn set_dt(&mut self, dt: f64) {
            self.live.set_dt(dt);
        }

        /// Latest solution (cheap to call every animation frame):
        /// `{ t, dt, iters, nodeV: Float64Array, pinI: Float64Array[] (per part, views into pinIFlat),
        ///    pinIFlat: Float64Array, pinOffsets: Uint32Array, power, state, internalI: Float64Array, netOfPoint,
        ///    extra: { [partId]: { [readout]: number } }, extraNames: string[][] (per part), extraFlat, extraOffsets }`.
        /// The same object and typed arrays are refilled in place on every call (new ones only after a
        /// topology edit): copy values you want to keep.
        pub fn frame(&mut self) -> JsValue {
            if !self.fjs.as_ref().is_some_and(|j| j.fits(self.live.frame())) {
                let ids: Vec<String> = self.live.circuit().parts.iter().map(|p| p.id.clone()).collect();
                let f = self.live.frame();
                self.fjs = Some(FrameJs::new(f, &self.nop, &ids));
            }
            let j = self.fjs.as_mut().unwrap();
            j.fill(self.live.frame());
            j.obj.clone().into()
        }

        /// Scope / logic-analyzer sample without building the frame object (the live worker calls it after
        /// every advance chunk): `out[0]` = t, then the voltage of each net in `nets` (NaN for a negative id),
        /// then the current into one pin of each engine part in `parts` (`index | pin << 24`; NaN when out of range).
        /// Take a scope row on every engine step from now on, without returning to JS per row (Live::set_sampler).
        #[wasm_bindgen(js_name = setSampler)]
        pub fn set_sampler(&mut self, nets: &[i32], parts: &[u32], bin: f64) {
            self.live.set_sampler(nets, parts, bin);
        }
        /// Nets on the logic analyzer, thresholded on every engine step (Live::set_logic): `nets` engine net ids,
        /// `thr` volts per net. An empty list stops it.
        #[wasm_bindgen(js_name = setLogic)]
        pub fn set_logic(&mut self, nets: &[i32], thr: &[f64]) {
            self.live.set_logic(nets, thr);
        }
        /// Logic edges since the last call: `[t, channel, level]` triples, level 1, 0 or NaN.
        #[wasm_bindgen(js_name = takeLogic)]
        pub fn take_logic(&mut self) -> Vec<f64> {
            self.live.take_logic()
        }
        #[wasm_bindgen(js_name = setSamplerBin)]
        pub fn set_sampler_bin(&mut self, bin: f64) {
            self.live.set_sampler_bin(bin);
        }
        #[wasm_bindgen(js_name = sampledLen)]
        pub fn sampled_len(&self) -> usize {
            self.live.sampled_len()
        }
        #[wasm_bindgen(js_name = takeSamples)]
        pub fn take_samples(&mut self, out: &mut [f64]) -> usize {
            self.live.take_samples(out)
        }

        pub fn sample(&self, nets: &[i32], parts: &[u32], out: &mut [f64]) {
            let f = self.live.frame();
            if out.is_empty() {
                return;
            }
            out[0] = f.t;
            for (k, &n) in nets.iter().enumerate() {
                if let Some(o) = out.get_mut(1 + k) {
                    *o = if n >= 0 { f.node_v.get(n as usize).copied().unwrap_or(f64::NAN) } else { f64::NAN };
                }
            }
            // `index | pin << 24`: the current into that pin (pin 0 for most probes); with READOUT_ENTRY a readout
            for (k, &p) in parts.iter().enumerate() {
                if let Some(o) = out.get_mut(1 + nets.len() + k) {
                    *o = f.sample_entry(p);
                }
            }
        }

        /// Logic-analyzer channels: `[{ name: "U3.q0", width: 1, part: "U3" }, ...]`, index = channel id.
        /// Stable until load / edit.
        #[wasm_bindgen(js_name = digitalChannels)]
        pub fn digital_channels(&self) -> JsValue {
            let a = Array::new();
            for (n, w, part) in self.live.digital_channels() {
                let o = Object::new();
                set(&o, "name", &JsValue::from_str(&n));
                set(&o, "width", &JsValue::from_f64(w as f64));
                set(&o, "part", &JsValue::from_str(&part));
                a.push(&o);
            }
            a.into()
        }

        /// Digital edges since the last call (drains; the first call after load / edit includes every
        /// channel's value at t = 0): `{ t: Float64Array, ch: Uint32Array, value: Float64Array }`.
        /// Values are exact up to 2^53; NaN = unknown (X / Z).
        #[wasm_bindgen(js_name = takeDigital)]
        pub fn take_digital(&mut self) -> JsValue {
            let d = self.live.take_digital();
            let n = d.len() as u32;
            let t = Float64Array::new_with_length(n);
            let ch = Uint32Array::new_with_length(n);
            let v = Float64Array::new_with_length(n);
            for (k, x) in d.iter().enumerate() {
                t.set_index(k as u32, x.0);
                ch.set_index(k as u32, x.1 as u32);
                v.set_index(k as u32, if x.2 == u64::MAX { f64::NAN } else { x.2 as f64 });
            }
            let o = Object::new();
            set(&o, "t", &t);
            set(&o, "ch", &ch);
            set(&o, "value", &v);
            o.into()
        }

        /// Console lines from parts since the last call (drains): `[{ t, part, text }]`.
        #[wasm_bindgen(js_name = takeLogs)]
        pub fn take_logs(&mut self) -> JsValue {
            let a = Array::new();
            for (t, part, text) in self.live.take_logs() {
                let o = Object::new();
                set(&o, "t", &JsValue::from_f64(t));
                set(&o, "part", &JsValue::from_str(&part));
                set(&o, "text", &JsValue::from_str(&text));
                a.push(&o);
            }
            a.into()
        }

        /// `{ "x,y": netId }` for every connected grid point. Changes only after `edit`.
        #[wasm_bindgen(js_name = netOfPoint)]
        pub fn net_of_point(&self) -> JsValue {
            self.nop.clone()
        }

        #[wasm_bindgen(js_name = netNames)]
        pub fn net_names(&self) -> JsValue {
            to_js(&self.live.circuit().nets.iter().map(|n| n.name.clone()).collect::<Vec<_>>())
        }

        /// Part ids in engine order (the order of `frame().pinOffsets`, `power`, `state`).
        #[wasm_bindgen(js_name = partIds)]
        pub fn part_ids(&self) -> Array {
            self.live.circuit().parts.iter().map(|p| JsValue::from_str(&p.id)).collect()
        }

        /// Live parameter change (no re-netlist). Throws EngineError naming the part and key.
        #[wasm_bindgen(js_name = setParam)]
        pub fn set_param(&mut self, id: &str, key: &str, value: f64) -> Result<(), JsValue> {
            self.live.set_param(id, key, value).map_err(|d| throw(&[d]))
        }

        /// A slider dragged while running: the parameter moves to `value` linearly over the simulated time since the
        /// drag's previous value (`firstSpan` s for the first, at most `maxSpan` s) instead of jumping (Live::ramp_param).
        #[wasm_bindgen(js_name = rampParam)]
        pub fn ramp_param(&mut self, id: &str, key: &str, value: f64, first_span: f64, max_span: f64) -> Result<(), JsValue> {
            self.live.ramp_param(id, key, value, first_span, max_span).map_err(|d| throw(&[d]))
        }

        /// Text typed into the Console for a part (a USB-UART bridge sends it on TXD). Throws EngineError when the
        /// part takes no text.
        #[wasm_bindgen(js_name = sendText)]
        pub fn send_text(&mut self, id: &str, text: &str) -> Result<(), JsValue> {
            self.live.send_text(id, text).map_err(|d| throw(&[d]))
        }

        /// The program debugger of an MCU part (Live::debug): `cmd_json` is `{"op": "bp", "lines": [..]}`, `{"op":
        /// "pause"}`, `{"op": "step"}`, `{"op": "cont"}`, `{"op": "state"}` or `{"op": "off"}`. Returns the state
        /// (halted, line, vars, pins, buses, threads). Throws EngineError for a part without a program.
        pub fn debug(&mut self, id: &str, cmd_json: &str) -> Result<JsValue, JsValue> {
            let cmd: serde_json::Value = serde_json::from_str(cmd_json).unwrap_or(serde_json::Value::Null);
            self.live.debug(id, &cmd).map(|v| to_js(&v)).map_err(|d| throw(&[d]))
        }

        /// The id of the first MCU whose program is halted by its debugger, or "" (checked after each advance).
        #[wasm_bindgen(js_name = debugHalted)]
        pub fn debug_halted(&self) -> String {
            self.live.debug_halted().unwrap_or("").to_string()
        }

        /// Topology edit: keeps state where nets survive. Throws EngineError with the Diags.
        pub fn edit(&mut self, bsc_json: &str) -> Result<(), JsValue> {
            let c = load(bsc_json)?;
            self.load_diags = c.diags.clone();
            self.load_diags.extend(e::Live::setup_note(&c));
            self.nop = to_js(&c.net_of_point);
            self.fjs = None;
            self.live.edit(&c).map_err(|d| throw(&d))
        }

        /// Load warnings plus the diags of the last `advance`.
        pub fn diags(&self) -> JsValue {
            let mut all = self.load_diags.clone();
            all.extend(self.last_diags.iter().cloned());
            to_js(&all)
        }
    }

    pub fn op(json: &str) -> Result<JsValue, JsValue> {
        let c = load(json)?;
        e::analysis::op(&c).map(|r| to_js(&r)).map_err(|d| throw(&d))
    }
    /// Runs `body` with `progress` (a JS function taking 0..1) called at most every 100 ms while a transient or a DC
    /// sweep runs; a throw from it stops the run (cancelled). When the engine has finished it is called once more with 1:
    /// turning the result into JS values comes after, and takes seconds for a big result (a 1 s transient of 1 us
    /// steps: 4.5 s), which the progress line then shows as wrapping up, not as "Simulating 98 %" (HX2-2).
    fn reporting<T, E>(progress: Option<js_sys::Function>, body: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        let Some(f) = progress else { return body() };
        let done = f.clone();
        let mut last = f64::NEG_INFINITY;
        let r = e::analysis::run_state::with_hook(
            move |frac| {
                let now = js_sys::Date::now();
                if now - last < 100.0 {
                    return false;
                }
                last = now;
                f.call1(&JsValue::NULL, &JsValue::from_f64(frac)).is_err()
            },
            body,
        );
        if r.is_ok() {
            let _ = done.call1(&JsValue::NULL, &JsValue::from_f64(1.0));
        }
        r
    }
    pub fn tran(json: &str, stop: f64, max_step: f64, progress: Option<js_sys::Function>) -> Result<JsValue, JsValue> {
        let c = load(json)?;
        let w = reporting(progress, || e::analysis::tran(&c, stop, max_step)).map_err(|d| throw(&d))?;
        // the result goes over as one JSON text: past about 500 MB of text (some 25 million values) the browser cannot
        // make it a string and to_js gives null. Said as an error, never handed back as a null result (B2)
        let v = to_js(&w);
        if v.is_null() {
            let n = w.t.len();
            let d = e::Diag::error(
                "E_RESULT_SIZE",
                format!("The transient made {n} points of {} signals, too many for one JSON text.", w.series.len()),
                "Use tranArrays or tranPick, or a shorter stop time or a larger maximum step.",
            );
            return Err(throw(&[d]));
        }
        Ok(v)
    }
    /// `tran` with the waveforms as typed arrays (no JSON text, so no size limit but memory): `{ t: Float64Array,
    /// series: [{ name, unit, values: Float64Array }], x_name, diags }`. Each series is freed on the engine side once
    /// it is copied.
    pub fn tran_arrays(json: &str, stop: f64, max_step: f64, progress: Option<js_sys::Function>) -> Result<JsValue, JsValue> {
        let c = load(json)?;
        let w = reporting(progress, || e::analysis::tran(&c, stop, max_step)).map_err(|d| throw(&d))?;
        let o = Object::new();
        set(&o, "t", &Float64Array::from(&w.t[..]).into());
        set(&o, "x_name", &JsValue::from_str(&w.x_name));
        set(&o, "diags", &to_js(&w.diags));
        let list = Array::new();
        for s in w.series {
            let x = Object::new();
            set(&x, "name", &JsValue::from_str(&s.name));
            set(&x, "unit", &JsValue::from_str(&s.unit));
            set(&x, "values", &Float64Array::from(&s.values[..]).into());
            list.push(&x.into());
        }
        set(&o, "series", &list.into());
        Ok(o.into())
    }
    pub fn tran_pick(json: &str, stop: f64, max_step: f64, names: &Array, progress: Option<js_sys::Function>, thin: Option<u32>) -> Result<JsValue, JsValue> {
        let c = load(json)?;
        // only the named series are recorded (every net and pin current of a long run would not fit in memory)
        let all = e::analysis::series_names(&c);
        let pick: Vec<Option<usize>> = names
            .iter()
            .map(|n| {
                let n = n.as_string().unwrap_or_default();
                // a name ending in "." is a prefix: "I(U1." is the first pin current of U1 (pin 0)
                all.iter().position(|s| *s == n || (n.ends_with('.') && s.starts_with(&n)))
            })
            .collect();
        let mut keep = vec![false; all.len()];
        for &k in pick.iter().flatten() {
            keep[k] = true;
        }
        let buckets = thin.unwrap_or(0) as usize;
        let (w, all) = reporting(progress, || e::analysis::tran_thin(&c, stop, max_step, &e::analysis::SimOptions::for_circuit(&c), Some(&keep), buckets)).map_err(|d| throw(&d))?;
        let o = Object::new();
        set(&o, "t", &Float64Array::from(&w.t[..]).into());
        // every series at a coarse spacing (peak detect), on its own time axis
        if let Some(a) = all {
            set(&o, "allT", &Float64Array::from(&a.t[..]).into());
            let list = Array::new();
            for s in &a.series {
                let x = Object::new();
                set(&x, "name", &JsValue::from_str(&s.name));
                set(&x, "unit", &JsValue::from_str(&s.unit));
                set(&x, "values", &Float64Array::from(&s.values[..]).into());
                list.push(&x.into());
            }
            set(&o, "all", &list.into());
        }
        let out = Array::new();
        for k in &pick {
            match k {
                Some(k) => out.push(&Float64Array::from(&w.series[*k].values[..]).into()),
                None => out.push(&JsValue::NULL),
            };
        }
        set(&o, "series", &out.into());
        set(&o, "diags", &to_js(&w.diags));
        Ok(o.into())
    }
    pub fn net_map(json: &str) -> Result<JsValue, JsValue> {
        let c = load(json)?;
        let o = Object::new();
        set(&o, "netOfPoint", &to_js(&c.net_of_point));
        set(&o, "netNames", &to_js(&c.nets.iter().map(|n| n.name.clone()).collect::<Vec<_>>()));
        set(&o, "netPins", &to_js(&c.unlabelled_net_pins()));
        Ok(o.into())
    }
    pub fn noise(json: &str, output: &str, source: &str, f_start: f64, f_stop: f64, pts_per_dec: u32) -> Result<JsValue, JsValue> {
        let c = load(json)?;
        let o = e::analysis::SimOptions::for_circuit(&c);
        let r = e::noise::noise(&c, output, source, f_start, f_stop, pts_per_dec, &o).map_err(|d| throw(&d))?;
        Ok(to_js(&r))
    }
    pub fn loopgain(json: &str, at: &str, f_start: f64, f_stop: f64, pts_per_dec: u32) -> Result<JsValue, JsValue> {
        let c = load(json)?;
        let o = e::analysis::SimOptions::for_circuit(&c);
        let r = e::loopgain::loopgain(&c, at, f_start, f_stop, pts_per_dec, &o).map_err(|d| throw(&d))?;
        Ok(to_js(&r))
    }
    /// The failure estimate options' `structure`, read by the engine's parser: a group that leaves `k` out is parallel,
    /// as in the desktop app and bspice (a plain serde read refused the shipped examples, which leave it out).
    pub fn fmea_structure(o: &serde_json::Value) -> Result<Option<e::probability::Structure>, e::Diag> {
        match o.get("structure") {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(v) => e::probability::Structure::from_json(v).map(Some),
        }
    }
    /// Every part's failure modes, shares and rate as the failure estimate uses them (the setup's rates table).
    pub fn fmea_modes(json: &str) -> Result<String, JsValue> {
        let c = load(json)?;
        serde_json::to_string(&e::failure_modes::resolve(&c)).map_err(|e| JsValue::from_str(&e.to_string()))
    }
    /// The failure estimate (FMEA) of the app's Failure estimate tab: `bs_engine::fmea::run` over the saved
    /// measurements, answered as the same report JSON as `bspice app fmea --json` and the MCP fmea tool.
    /// `opts`: `{ base: "op" | { tran: { stop, maxStep } }, missionHours, temperature, maxDepth, rateSpread, failsAt, structure }`.
    pub fn fmea(json: &str, opts: &str, defs: &str) -> Result<String, JsValue> {
        let c = load(json)?;
        let o: serde_json::Value = serde_json::from_str(opts).map_err(|e| JsValue::from_str(&format!("bad fmea options: {e}")))?;
        let defs: Vec<e::measure::MeasureDef> = serde_json::from_str(defs).map_err(|e| JsValue::from_str(&format!("bad measurements: {e}")))?;
        let base = match o.get("base").and_then(|b| b.get("tran")) {
            Some(t) => e::tolerance::Base::Tran {
                stop: t.get("stop").and_then(|v| v.as_f64()).unwrap_or(0.2),
                max_step: t.get("maxStep").and_then(|v| v.as_f64()).unwrap_or(1e-6),
            },
            None => e::tolerance::Base::Op,
        };
        let f = |k: &str| o.get(k).and_then(|v| v.as_f64());
        let structure = fmea_structure(&o).map_err(|d| JsValue::from_str(format!("{} {}", d.message, d.fix).trim()))?;
        let opts = e::fmea::FmeaOptions {
            base,
            mission_hours: f("missionHours").unwrap_or(0.0),
            temperature: f("temperature"),
            max_depth: f("maxDepth").map(|d| d as usize).unwrap_or(e::fmea::DEFAULT_MAX_DEPTH),
            rate_spread: f("rateSpread").unwrap_or(1.0).max(1.0),
            structure,
            fails_at: f("failsAt").filter(|x| x.is_finite() && *x > 0.0).unwrap_or(1.0),
            ..Default::default()
        };
        let r = e::fmea::run(&c, &opts, &defs).map_err(|d| throw(&d))?;
        Ok(e::fmea::report_json(&r).to_string())
    }
    pub fn pz(json: &str, output: &str, source: &str) -> Result<JsValue, JsValue> {
        let c = load(json)?;
        let o = e::analysis::SimOptions::for_circuit(&c);
        let r = e::pz::pz(&c, output, source, &o).map_err(|d| throw(&d))?;
        Ok(to_js(&r))
    }
    pub fn tf(json: &str, output: &str, source: &str) -> Result<JsValue, JsValue> {
        let c = load(json)?;
        let o = e::analysis::SimOptions::for_circuit(&c);
        let r = e::tf::tf(&c, output, source, &o).map_err(|d| throw(&d))?;
        Ok(to_js(&r))
    }
    pub fn sens(json: &str, output: &str, params: &str) -> Result<JsValue, JsValue> {
        let c = load(json)?;
        let filter: Vec<String> = serde_json::from_str(params).map_err(|e| JsValue::from_str(&format!("bad sensitivity filter: {e}")))?;
        let o = e::analysis::SimOptions::for_circuit(&c);
        let r = e::sens::sens(&c, output, &filter, &o).map_err(|d| throw(&d))?;
        Ok(to_js(&r))
    }
    /// The period-locked Fourier harmonics of a sampled waveform: `bs_engine::fourier::four`, the engine's one Fourier
    /// core, so the app's THD tab and the report compute the same numbers. Each option that is `None` keeps its
    /// ngspice-47 default (harmonics 9, grid 200, periods 1, no settling guard).
    pub fn fourier(t: &[f64], y: &[f64], f0: f64, harmonics: Option<u32>, grid: Option<u32>, periods: Option<u32>, settle: Option<f64>) -> Result<JsValue, JsValue> {
        let mut o = e::fourier::FourOptions::at(f0);
        if let Some(v) = harmonics {
            o.harmonics = v as usize;
        }
        if let Some(v) = grid {
            o.grid = v as usize;
        }
        if let Some(v) = periods {
            o.periods = v as usize;
        }
        o.settle = settle;
        e::fourier::four(t, y, &o).map(|r| to_js(&r)).map_err(|d| throw(&d))
    }
    /// Waveform math (tracker item P1): the engine's [`e::wavemath`] on the typed arrays the UI already has
    /// (`tranArrays` / `tranPick`). One name - a plain series name or an expression such as `ddt(V(OUT))`,
    /// `avg(I(R1))`, `db(V(OUT))`, `xy(V(A),V(B))` - returned as the JSON text the UI parses:
    /// `{"kind":"series","name","unit","x","y"}` or
    /// `{"kind":"xy","name","xName","yName","xUnit","yUnit","x","y"}`. NaN reads as `null` (JSON has no NaN).
    pub fn wavemath(t: &[f64], series: &Array, name: &str) -> Result<String, JsValue> {
        let mut cols = Vec::with_capacity(series.length() as usize);
        for v in series.iter() {
            let get = |k: &str| Reflect::get(&v, &JsValue::from_str(k)).ok();
            let n = get("name").and_then(|x| x.as_string()).unwrap_or_default();
            let u = get("unit").and_then(|x| x.as_string()).unwrap_or_default();
            let values = get("values").map(|x| Float64Array::from(x).to_vec()).unwrap_or_default();
            cols.push(e::Series { name: n, unit: u, values });
        }
        wave_math_json(t, cols, name).map_err(|d| throw(&d))
    }
    /// The JSON text of one waveform-math name over typed arrays, as a pure function so the native tests can call it
    /// (the export only unpacks the JS array). `t` is the run's x axis; every series carries its own name and unit.
    pub fn wave_math_json(t: &[f64], series: Vec<e::Series>, name: &str) -> Result<String, Vec<e::Diag>> {
        let run = e::Waves { t: t.to_vec(), series, x_name: "time".into(), diags: Vec::new() };
        let v = match e::wavemath::eval(&run, name)? {
            e::wavemath::Wave::Series { name, unit, y } => serde_json::json!({"kind": "series", "name": name, "unit": unit, "x": &run.t, "y": y}),
            e::wavemath::Wave::Xy { name, x_name, y_name, x_unit, y_unit, x, y } => {
                serde_json::json!({"kind": "xy", "name": name, "xName": x_name, "yName": y_name, "xUnit": x_unit, "yUnit": y_unit, "x": x, "y": y})
            }
        };
        serde_json::to_string(&v).map_err(|err| {
            vec![e::Diag::error(
                "E_INTERNAL",
                format!("Could not write the waveform math as JSON: {err}."),
                "Report this with the expression and the circuit attached.",
            )]
        })
    }
    pub fn ac(json: &str, source: &str, f_start: f64, f_stop: f64, pts_per_dec: u32) -> Result<JsValue, JsValue> {
        let c = load(json)?;
        let r = e::analysis::ac(&c, source, f_start, f_stop, pts_per_dec).map_err(|d| throw(&d))?;
        let js = to_js(&r);
        // series with no AC response at all (magnitude clamped at -300 dB): flags: ["zero"]
        if let Ok(series) = Reflect::get(&js, &JsValue::from_str("series")) {
            let arr = Array::from(&series);
            for (k, s) in r.series.iter().enumerate() {
                let fl = Array::new();
                if s.is_zero() {
                    fl.push(&JsValue::from_str("zero"));
                }
                put(&arr.get(k as u32), &JsValue::from_str("flags"), &fl);
            }
        }
        Ok(js)
    }
    pub fn dc_sweep(json: &str, source: &str, start: f64, stop: f64, step: f64, names: Option<Array>, progress: Option<js_sys::Function>) -> Result<JsValue, JsValue> {
        let c = load(json)?;
        let Some(names) = names else {
            return reporting(progress, || e::analysis::dc_sweep(&c, source, start, stop, step)).map(|r| to_js(&r)).map_err(|d| throw(&d));
        };
        // only the named series are kept (as tranPick: a long sweep of a big circuit would not fit in memory)
        let all = e::analysis::series_names(&c);
        let mut keep = vec![false; all.len()];
        for n in names.iter() {
            let n = n.as_string().unwrap_or_default();
            if let Some(k) = all.iter().position(|s| *s == n || (n.ends_with('.') && s.starts_with(&n))) {
                keep[k] = true;
            }
        }
        reporting(progress, || e::analysis::dc_sweep_keep(&c, source, start, stop, step, &e::analysis::SimOptions::default(), Some(&keep))).map(|r| to_js(&r)).map_err(|d| throw(&d))
    }
    /// The toleranced part values of a circuit (`p.tol`, or the default of the part's kind).
    pub fn tol_parts(json: &str) -> Result<JsValue, JsValue> {
        let c = load(json)?;
        Ok(to_js(&e::tolerance::tol_parts(&c)))
    }
    /// Refuses a tolerance run that would leave a part out.
    pub fn tol_check(json: &str) -> Result<(), JsValue> {
        e::tolerance::check_live(&load(json)?).map_err(|d| throw(&d))
    }
    /// The part values of each run of a tolerance plan (see `bs_engine::tolerance`).
    pub fn tol_plan(parts_json: &str, kind: &str, n: u32, seed: f64, effect: Option<Vec<f64>>) -> Result<JsValue, JsValue> {
        let parts: Vec<e::tolerance::TolPart> = serde_json::from_str(parts_json).map_err(|er| JsValue::from_str(&format!("bad parts: {er}")))?;
        let runs = match kind {
            "mc" => e::tolerance::plan_mc(&parts, (n as usize).min(e::tolerance::MAX_RUNS), seed.max(0.0) as u64),
            "corners" => {
                if parts.len() > e::tolerance::WC_FULL_MAX {
                    return Err(JsValue::from_str("too many parts for every corner"));
                }
                e::tolerance::plan_corners(&parts)
            }
            "oat" => e::tolerance::plan_oat(&parts),
            "nested" => {
                let eff = effect.unwrap_or_default();
                if eff.len() != parts.len() {
                    return Err(JsValue::from_str("nested needs one effect per part"));
                }
                e::tolerance::plan_nested(&parts, &eff)
            }
            other => return Err(JsValue::from_str(&format!("unknown plan {other}"))),
        };
        Ok(to_js(&runs))
    }
    pub fn validate(json: &str) -> JsValue {
        match e::parse(json) {
            Err(d) => to_js(&d),
            Ok(c) => to_js(&e::validate(&c)),
        }
    }
}

#[cfg(not(feature = "engine"))]
mod imp {
    use super::*;
    const MSG: &str = "This WASM build has no simulation engine (bs-wasm feature `engine` is off). Rebuild with scripts/build-wasm.ps1.";
    fn missing() -> JsValue {
        engine_error(
            &format!(r#"[{{"severity":"Error","code":"E_ENGINE_MISSING","message":"{MSG}","fix":"Run scripts/build-wasm.ps1.","parts":[],"at":[]}}]"#),
            MSG,
        )
    }

    #[wasm_bindgen]
    pub struct Engine {}

    #[wasm_bindgen]
    impl Engine {
        #[wasm_bindgen(constructor)]
        pub fn new(_bsc_json: &str) -> Result<Engine, JsValue> {
            Err(missing())
        }
        pub fn advance(&mut self, _s: f64, _w: f64) -> JsValue {
            JsValue::NULL
        }
        #[wasm_bindgen(js_name = setDt)]
        pub fn set_dt(&mut self, _dt: f64) {}
        pub fn frame(&mut self) -> JsValue {
            JsValue::NULL
        }
        pub fn sample(&self, _nets: &[i32], _parts: &[u32], _out: &mut [f64]) {}
        #[wasm_bindgen(js_name = setSampler)]
        pub fn set_sampler(&mut self, _nets: &[i32], _parts: &[u32], _bin: f64) {}
        #[wasm_bindgen(js_name = setLogic)]
        pub fn set_logic(&mut self, _nets: &[i32], _thr: &[f64]) {}
        #[wasm_bindgen(js_name = takeLogic)]
        pub fn take_logic(&mut self) -> Vec<f64> {
            Vec::new()
        }
        #[wasm_bindgen(js_name = setSamplerBin)]
        pub fn set_sampler_bin(&mut self, _bin: f64) {}
        #[wasm_bindgen(js_name = sampledLen)]
        pub fn sampled_len(&self) -> usize {
            0
        }
        #[wasm_bindgen(js_name = takeSamples)]
        pub fn take_samples(&mut self, _out: &mut [f64]) -> usize {
            0
        }
        #[wasm_bindgen(js_name = digitalChannels)]
        pub fn digital_channels(&self) -> JsValue {
            JsValue::NULL
        }
        #[wasm_bindgen(js_name = takeDigital)]
        pub fn take_digital(&mut self) -> JsValue {
            JsValue::NULL
        }
        #[wasm_bindgen(js_name = takeLogs)]
        pub fn take_logs(&mut self) -> JsValue {
            JsValue::NULL
        }
        #[wasm_bindgen(js_name = netOfPoint)]
        pub fn net_of_point(&self) -> JsValue {
            JsValue::NULL
        }
        #[wasm_bindgen(js_name = netNames)]
        pub fn net_names(&self) -> JsValue {
            JsValue::NULL
        }
        #[wasm_bindgen(js_name = partIds)]
        pub fn part_ids(&self) -> Array {
            Array::new()
        }
        #[wasm_bindgen(js_name = setParam)]
        pub fn set_param(&mut self, _id: &str, _key: &str, _value: f64) -> Result<(), JsValue> {
            Err(missing())
        }
        #[wasm_bindgen(js_name = rampParam)]
        pub fn ramp_param(&mut self, _id: &str, _key: &str, _value: f64, _first: f64, _max: f64) -> Result<(), JsValue> {
            Err(missing())
        }
        #[wasm_bindgen(js_name = sendText)]
        pub fn send_text(&mut self, _id: &str, _text: &str) -> Result<(), JsValue> {
            Err(missing())
        }
        pub fn debug(&mut self, _id: &str, _cmd_json: &str) -> Result<JsValue, JsValue> {
            Err(missing())
        }
        #[wasm_bindgen(js_name = debugHalted)]
        pub fn debug_halted(&self) -> String {
            String::new()
        }
        pub fn edit(&mut self, _bsc_json: &str) -> Result<(), JsValue> {
            Err(missing())
        }
        pub fn diags(&self) -> JsValue {
            JsValue::NULL
        }
    }
    pub fn op(_j: &str) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn tran(_j: &str, _a: f64, _b: f64, _p: Option<js_sys::Function>) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn tran_arrays(_j: &str, _a: f64, _b: f64, _p: Option<js_sys::Function>) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn tran_pick(_j: &str, _a: f64, _b: f64, _n: &Array, _p: Option<js_sys::Function>, _t: Option<u32>) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn net_map(_j: &str) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn ac(_j: &str, _s: &str, _a: f64, _b: f64, _c: u32) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn noise(_j: &str, _o: &str, _s: &str, _a: f64, _b: f64, _c: u32) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn loopgain(_j: &str, _a: &str, _b: f64, _c: f64, _d: u32) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn pz(_j: &str, _o: &str, _s: &str) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn fmea(_j: &str, _o: &str, _d: &str) -> Result<String, JsValue> {
        Err(missing())
    }
    pub fn fmea_modes(_j: &str) -> Result<String, JsValue> {
        Err(missing())
    }
    pub fn tf(_j: &str, _o: &str, _s: &str) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn sens(_j: &str, _o: &str, _p: &str) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn fourier(_t: &[f64], _y: &[f64], _f0: f64, _h: Option<u32>, _g: Option<u32>, _p: Option<u32>, _s: Option<f64>) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn wavemath(_t: &[f64], _s: &Array, _n: &str) -> Result<String, JsValue> {
        Err(missing())
    }
    pub fn dc_sweep(_j: &str, _s: &str, _a: f64, _b: f64, _c: f64, _n: Option<Array>, _p: Option<js_sys::Function>) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn tol_parts(_j: &str) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn tol_check(_j: &str) -> Result<(), JsValue> {
        Err(missing())
    }
    pub fn tol_plan(_p: &str, _k: &str, _n: u32, _s: f64, _e: Option<Vec<f64>>) -> Result<JsValue, JsValue> {
        Err(missing())
    }
    pub fn validate(_j: &str) -> JsValue {
        JsValue::NULL
    }
}

pub use imp::Engine;

/// DC operating point (OpResult). Throws EngineError.
#[wasm_bindgen]
pub fn op(bsc_json: &str) -> Result<JsValue, JsValue> {
    imp::op(bsc_json)
}

/// The failure estimate (FMEA): the report JSON of `bspice app fmea --json`. Throws EngineError.
#[wasm_bindgen]
pub fn fmea(bsc_json: &str, opts_json: &str, measures_json: &str) -> Result<String, JsValue> {
    imp::fmea(bsc_json, opts_json, measures_json)
}

/// Every part's failure modes, shares and rate as the failure estimate uses them: JSON. Throws EngineError.
#[wasm_bindgen]
pub fn fmea_modes(bsc_json: &str) -> Result<String, JsValue> {
    imp::fmea_modes(bsc_json)
}

/// Transient 0..stop (Waves). `progress(fraction)`, when given, is called at most every 100 ms; a throw from it
/// cancels the run. Throws EngineError (E_RESULT_SIZE when the result is too big for one JSON text: use `tranArrays`).
#[wasm_bindgen]
pub fn tran(bsc_json: &str, stop: f64, max_step: f64, progress: Option<js_sys::Function>) -> Result<JsValue, JsValue> {
    imp::tran(bsc_json, stop, max_step, progress)
}

/// Every signal of a transient like `tran`, as typed arrays instead of one JSON text: `{ t: Float64Array, series:
/// [{ name, unit, values: Float64Array }], x_name, diags }`. A long run of a large circuit (hundreds of thousands of
/// points over every net and part current) is too big for JSON.parse; this hands it over whole. Throws EngineError.
#[wasm_bindgen(js_name = tranArrays)]
pub fn tran_arrays(bsc_json: &str, stop: f64, max_step: f64, progress: Option<js_sys::Function>) -> Result<JsValue, JsValue> {
    imp::tran_arrays(bsc_json, stop, max_step, progress)
}

/// Transient 0..stop like `tran`, returning only the named series (`"V(OUT)"`, `"I(R1)"`) as typed
/// arrays: `{ t: Float64Array, series: (Float64Array | null)[], diags }` (null = no such series; a name
/// ending in "." matches the first series with that prefix, e.g. "I(U1." = pin 0 of U1). Avoids
/// serializing every node and pin current of a large circuit. Throws EngineError.
/// `progress` as for `tran`. `thin` (> 0): also every series of the run as a peak-detect copy in `thin` time slices
/// (two points each, the lowest and highest value), returned as `allT` (its time axis) and `all` (`{name, unit, values}`).
#[wasm_bindgen(js_name = tranPick)]
pub fn tran_pick(bsc_json: &str, stop: f64, max_step: f64, names: &Array, progress: Option<js_sys::Function>, thin: Option<u32>) -> Result<JsValue, JsValue> {
    imp::tran_pick(bsc_json, stop, max_step, names, progress, thin)
}

/// `{ netOfPoint: { "x,y": netId }, netNames: string[] }` without solving: maps probe points to the
/// `V(name)` series of `tran` / `dcSweep`. Throws EngineError when the circuit does not load.
/// The toleranced part values of a circuit: `[{ id, key, nominal, tol, dist, explicit }]`, `tol` a fraction. Throws EngineError.
#[wasm_bindgen(js_name = tolParts)]
pub fn tol_parts(bsc_json: &str) -> Result<JsValue, JsValue> {
    imp::tol_parts(bsc_json)
}

/// Throws EngineError when a tolerance run would leave a part out: a vendor part with no live model.
#[wasm_bindgen(js_name = tolCheck)]
pub fn tol_check(bsc_json: &str) -> Result<(), JsValue> {
    imp::tol_check(bsc_json)
}

/// The runs of a tolerance analysis, each the absolute value of every part in `parts_json` (the `tolParts` array):
/// kind `mc` (n runs, seed), `corners` (every corner, up to 8 parts), `oat` (each part low then high) or `nested`
/// (sensitivity-ordered corners from `effect`, one number per part).
#[wasm_bindgen(js_name = tolPlan)]
pub fn tol_plan(parts_json: &str, kind: &str, n: u32, seed: f64, effect: Option<Vec<f64>>) -> Result<JsValue, JsValue> {
    imp::tol_plan(parts_json, kind, n, seed, effect)
}

#[wasm_bindgen(js_name = netMap)]
pub fn net_map(bsc_json: &str) -> Result<JsValue, JsValue> {
    imp::net_map(bsc_json)
}

/// Small-signal AC (AcResult). Throws EngineError.
#[wasm_bindgen]
pub fn ac(bsc_json: &str, source: &str, f_start: f64, f_stop: f64, pts_per_dec: u32) -> Result<JsValue, JsValue> {
    imp::ac(bsc_json, source, f_start, f_stop, pts_per_dec)
}

/// Noise analysis (bs_engine::noise::NoiseResult): output noise density at `output` ("OUT", "V(OUT)", "V(OUT,REF)"),
/// input-referred to `source`, each part's share and the totals over the sweep. Throws EngineError.
#[wasm_bindgen]
pub fn noise(bsc_json: &str, output: &str, source: &str, f_start: f64, f_stop: f64, pts_per_dec: u32) -> Result<JsValue, JsValue> {
    imp::noise(bsc_json, output, source, f_start, f_stop, pts_per_dec)
}

/// Loop-gain analysis (bs_engine::loopgain::LoopGainResult): the loop broken at `at` (a 0 V source in series, PART.PIN,
/// a net joining two pins, wire:x,y), T(f) by double injection, crossover, phase and gain margin. Throws EngineError.
#[wasm_bindgen]
pub fn loopgain(bsc_json: &str, at: &str, f_start: f64, f_stop: f64, pts_per_dec: u32) -> Result<JsValue, JsValue> {
    imp::loopgain(bsc_json, at, f_start, f_stop, pts_per_dec)
}

/// Pole-zero analysis (bs_engine::pz::PzResult) of V(output) / source. Throws EngineError.
#[wasm_bindgen]
pub fn pz(bsc_json: &str, output: &str, source: &str) -> Result<JsValue, JsValue> {
    imp::pz(bsc_json, output, source)
}

/// DC transfer function (bs_engine::tf::TfResult) from `source` to `output` at the operating point: gain, input and
/// output resistance (input null when the source drives an insulated input). Throws EngineError.
#[wasm_bindgen]
pub fn tf(bsc_json: &str, output: &str, source: &str) -> Result<JsValue, JsValue> {
    imp::tf(bsc_json, output, source)
}

/// DC sensitivity (bs_engine::sens::SensResult) of `output` to every part parameter at the operating point.
/// `params_json`: a JSON list of names that filters the rows (R1, R1.r or r), empty for every row. Throws EngineError.
#[wasm_bindgen]
pub fn sens(bsc_json: &str, output: &str, params_json: &str) -> Result<JsValue, JsValue> {
    imp::sens(bsc_json, output, params_json)
}

/// Period-locked Fourier harmonics of samples `t`/`y` at `f0` (bs_engine::fourier::four, the engine's one Fourier core,
/// the one the `.four` analysis and the report use): the last `periods` whole periods, linearly interpolated onto `grid`
/// points per period, harmonics 1..=`harmonics`, normalised magnitude and phase, and THD. `harmonics`, `grid`, `periods`
/// and `settle` may be left out (undefined): each then keeps its ngspice-47 default (9, 200, 1, no settling guard). The
/// result is `{ f0, grid, periods, from, to, harmonics: [{ n, freq, mag, phase_deg, norm_mag, norm_phase_deg }], thd }`,
/// `thd` a fraction (0.01 = 1 %). Throws EngineError with the core's diagnostic.
#[wasm_bindgen]
pub fn fourier(t: &[f64], y: &[f64], f0: f64, harmonics: Option<u32>, grid: Option<u32>, periods: Option<u32>, settle: Option<f64>) -> Result<JsValue, JsValue> {
    imp::fourier(t, y, f0, harmonics, grid, periods, settle)
}

/// Waveform math (tracker item P1): `ddt`, `integ`, `avg`, `rms`, `db` and `xy` on the typed arrays the app already
/// has. `t` is the run's x axis, `series` is the `tranArrays` shape `[{ name, unit, values: Float64Array }]`, and
/// `name` is a plain series name or an expression (`ddt(V(OUT))`, `avg(I(R1))`, `db(V(OUT))`, `xy(V(A),V(B))`).
/// The result is the JSON text of the evaluated wave: `{"kind":"series","name","unit","x","y"}` or
/// `{"kind":"xy","name","xName","yName","xUnit","yUnit","x","y"}` (no time axis for a curve). NaN reads as `null`
/// because JSON has no NaN. Throws EngineError with the engine's Diags. The engine twin is `bs_engine::wavemath::eval`;
/// the UI keeps its own plot math until it switches to this export.
#[wasm_bindgen]
pub fn wavemath(t: &[f64], series: &Array, name: &str) -> Result<String, JsValue> {
    imp::wavemath(t, series, name)
}

/// DC sweep of a source (Waves). `names` (optional): keep only these series (`"V(OUT)"`, `"I(R1)"`, a name ending in
/// "." matches the first series with that prefix). `progress(fraction)`, when given, as for `tran`. Throws EngineError.
#[wasm_bindgen(js_name = dcSweep)]
pub fn dc_sweep(bsc_json: &str, source: &str, start: f64, stop: f64, step: f64, names: Option<Array>, progress: Option<js_sys::Function>) -> Result<JsValue, JsValue> {
    imp::dc_sweep(bsc_json, source, start, stop, step, names, progress)
}

/// Every Diag (errors and warnings) for a circuit. Never throws.
#[wasm_bindgen]
pub fn validate(bsc_json: &str) -> JsValue {
    imp::validate(bsc_json)
}

/// ngspice netlist of a circuit (File -> Export SPICE netlist). Flat by default; `hier: true` writes the hierarchical
/// deck instead: one `.subckt` per sheet definition, one `X` line per placement, globals and power flags inside a
/// sheet as extra ports. Flat and hierarchical keep the shape of this entry point (`.end`); a vendor (`subckt`) part
/// is refused with the part named (there is no hierarchical vendor deck). Sheets must be embedded: a browser build has
/// no folder to read a sheet `file` from, and the engine reports the file it could not read. Throws EngineError.
#[cfg(feature = "engine")]
#[wasm_bindgen(js_name = exportSpice)]
pub fn export_spice(bsc_json: &str, hier: Option<bool>) -> Result<String, JsValue> {
    export_spice_deck(bsc_json, hier.unwrap_or(false)).map_err(|d| imp::throw(&d))
}

/// The text [`export_spice`] returns; separate so the native tests can call it (constructing a `JsValue` error off wasm
/// panics). `hier: false` is the flat deck exactly as before (the same `to_spice_deck` call).
#[cfg(feature = "engine")]
fn export_spice_deck(bsc_json: &str, hier: bool) -> Result<String, Vec<bs_engine::Diag>> {
    if hier {
        // the engine writer emits no `.end` (the CLI shape); this entry point has always written one
        let mut deck = bs_engine::export_hier::to_spice_hier(bsc_json, std::path::Path::new("."))?;
        if !deck.ends_with('\n') {
            deck.push('\n');
        }
        deck.push_str(".end\n");
        return Ok(deck);
    }
    let c = bs_engine::load(bsc_json)?;
    Ok(bs_engine::export::to_spice_deck(&c, &[]))
}

/// Faust program of an audio circuit (File -> Export Faust): `opts_json` holds the options of `bspice export-faust`
/// (`{"method": "dk", "source": ["V1"], "outputs": ["OUT"], "controls": ["P1"], "sr": [48000], "iters": 8}`, every key
/// optional, bs_engine::export_faust::FaustOpts::from_json). Returns `{text, method, notes, controls}`. Throws
/// EngineError when the circuit does not load or cannot be exported.
#[cfg(feature = "engine")]
#[wasm_bindgen(js_name = exportFaust)]
pub fn export_faust(bsc_json: &str, opts_json: &str) -> Result<JsValue, JsValue> {
    let c = bs_engine::load(bsc_json).map_err(|d| imp::throw(&d))?;
    let v: serde_json::Value = if opts_json.trim().is_empty() { serde_json::Value::Null } else { serde_json::from_str(opts_json).map_err(|e| imp::throw(&[bs_engine::Diag::error(bs_engine::diag::codes::E_PARAM, format!("The Faust export options are not JSON: {e}."), "Pass an object such as {\"method\": \"dk\"}.")]))? };
    let o = bs_engine::export_faust::FaustOpts::from_json(&v).map_err(|d| imp::throw(&d))?;
    let x = bs_engine::export_faust::to_faust(&c, &o).map_err(|d| imp::throw(&d))?;
    Ok(to_js(&x.to_json()))
}

/// What the app's Faust tab plays and renders a program against (bs_engine::export_faust::drive): the circuit's own input
/// sources at `sr` over its simulation time less their operating-point values, the export's model run on them, and with
/// `with_tran` the transient analysis. `opts_json` as for exportFaust. Returns `{method, sr, inputs, outputs, u, sine,
/// uOp, yOp, model, tran, lag, from, modelVsTran, noTran}`. Throws EngineError when the circuit cannot be exported.
#[cfg(feature = "engine")]
#[wasm_bindgen(js_name = faustDrive)]
pub fn faust_drive(bsc_json: &str, opts_json: &str, sr: f64, with_tran: bool) -> Result<JsValue, JsValue> {
    let c = bs_engine::load(bsc_json).map_err(|d| imp::throw(&d))?;
    let v: serde_json::Value = if opts_json.trim().is_empty() { serde_json::Value::Null } else { serde_json::from_str(opts_json).map_err(|e| imp::throw(&[bs_engine::Diag::error(bs_engine::diag::codes::E_PARAM, format!("The Faust export options are not JSON: {e}."), "Pass an object such as {\"method\": \"dk\"}.")]))? };
    let o = bs_engine::export_faust::FaustOpts::from_json(&v).map_err(|d| imp::throw(&d))?;
    let d = bs_engine::export_faust::drive::drive(&c, &o, sr, with_tran).map_err(|d| imp::throw(&d))?;
    Ok(to_js(&d))
}

/// What a Faust program of the circuit can take and give (the Export Faust dialog): `{inputs, outputs, controls,
/// linearized, ports, method}`, each input and output with `default`, each control with `live` (bs_engine::export_faust::
/// interface). Throws EngineError when the circuit does not load.
#[cfg(feature = "engine")]
#[wasm_bindgen(js_name = faustInterface)]
pub fn faust_interface(bsc_json: &str) -> Result<JsValue, JsValue> {
    let c = bs_engine::load(bsc_json).map_err(|d| imp::throw(&d))?;
    Ok(to_js(&bs_engine::export_faust::interface(&c)))
}

/// Types the engine simulates: `{ "res": [], "diode": ["rectifier", ...], ... }`; any other type is symbol only.
#[cfg(feature = "engine")]
#[wasm_bindgen]
pub fn capabilities() -> JsValue {
    let o = Object::new();
    for (t, vs) in bs_engine::devices::capabilities() {
        let a = Array::new();
        for v in vs {
            a.push(&JsValue::from_str(v));
        }
        set(&o, t, &a);
    }
    o.into()
}

/// Crate version and whether the real engine is linked.
#[wasm_bindgen]
pub fn version() -> String {
    format!("bs-wasm {} (engine: {})", env!("CARGO_PKG_VERSION"), if cfg!(feature = "engine") { "linked" } else { "missing" })
}

/// Quick model (crates/bs-parts quick.rs): fits device parameters from datasheet basics.
/// `quickModel("diode", '{"vf":1.0,"if":1.0}')` -> `{ type, variant?, p, notes }`; throws an Error named
/// "QuickModelError" with `field`, `code`, `fix` when an input is missing or impossible.
#[wasm_bindgen(js_name = quickModel)]
pub fn quick_model(kind: &str, fields_json: &str) -> Result<JsValue, JsValue> {
    let fields: serde_json::Map<String, serde_json::Value> = serde_json::from_str(fields_json).map_err(|e| {
        let err = js_sys::Error::new(&format!("fields are not a JSON object: {e}"));
        err.set_name("QuickModelError");
        JsValue::from(err)
    })?;
    match bs_parts::quick_model(kind, &fields) {
        Ok(q) => Ok(to_js(&q)),
        Err(d) => {
            let err = js_sys::Error::new(&format!("{} {}", d.message, d.fix));
            err.set_name("QuickModelError");
            put(&err, &JsValue::from_str("field"), &JsValue::from_str(&d.field));
            put(&err, &JsValue::from_str("code"), &JsValue::from_str(d.code));
            put(&err, &JsValue::from_str("fix"), &JsValue::from_str(&d.fix));
            Err(err.into())
        }
    }
}

/// Transmission-line calculator (`tlineCalc("tline", "microstrip", '{"w":3e-3,"h":1.6e-3,"er":4.5}')`):
/// `{ ok, error?, z0, epsEff, vf, delayPerM, td, l, c, rDc, rF, gF, fLoss, rTotal, lossDb, z0e?, z0o?,
/// zdiff?, zcm?, epsE?, epsO?, tdE?, tdO?, warnings }` in SI units. Parameters are the part's `p`.
#[wasm_bindgen(js_name = tlineCalc)]
pub fn tline_calc(kind: &str, variant: Option<String>, params_json: &str) -> JsValue {
    let m: serde_json::Map<String, serde_json::Value> = serde_json::from_str(params_json).unwrap_or_default();
    to_js(&bs_engine::devices::ext::tline_geom::calc(kind, variant.as_deref(), &m))
}

/// Common-mode choke curves (`cmcFit('{"dcr":0.05,"zcm":[[1e4,50],...],"zdm":[...],"lidc":[[0,1e-3],...]}')`): the fitted network, the
/// fitted curves on a log grid and the errors, `{ ok, error?, freq, cm, cmPhaseDeg, dm, cmFit, dmFit, zm, zo, rdc, llk, li, elements }`.
#[wasm_bindgen(js_name = cmcFit)]
pub fn cmc_fit(params_json: &str) -> JsValue {
    let m: serde_json::Map<String, serde_json::Value> = serde_json::from_str(params_json).unwrap_or_default();
    let part = bs_engine::circuit::Part { id: "L".into(), kind: "cmc".into(), variant: None, pins: vec![], nets: vec![], p: m };
    to_js(&bs_engine::devices::ext::cmc_curve::fit_report(&part))
}

/// Default parameters of a transmission-line geometry (what the engine assumes for missing keys).
#[wasm_bindgen(js_name = tlineDefaults)]
pub fn tline_defaults(kind: &str, variant: Option<String>) -> JsValue {
    let d = bs_engine::devices::ext::tline_geom::defaults(kind == "tline_diff", variant.as_deref().unwrap_or("ideal"));
    let m: serde_json::Map<String, serde_json::Value> = d.iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect();
    to_js(&m)
}

/// Typical parameters for a basic variant (`basicDefaults("diode", "zener")`), or null when unknown.
#[wasm_bindgen(js_name = basicDefaults)]
pub fn basic_defaults(device: &str, variant: Option<String>) -> JsValue {
    match bs_parts::basic_defaults(device, variant.as_deref()) {
        Some(m) => to_js(&m),
        None => JsValue::NULL,
    }
}

/// Import a KiCad / EasyEDA Pro schematic (AG8, crates/bs-import).
/// `importFile(bytes: Uint8Array, name: string, options?: '{"flat":false,"addSupplies":true}')`
/// -> `{ doc (the .bsc object), report, diags: Diag[] }`. Multi-sheet KiCad projects: pass a .zip of the folder, or the other
/// files picked with the schematic as `extra_names` (Array of names) + `extra_data` (Array of Uint8Array).
/// Throws an Error named "ImportError" with `diags` when the file cannot be read.
#[wasm_bindgen(js_name = importFile)]
pub fn import_file(bytes: &[u8], name: &str, options: Option<String>, extra_names: Option<Vec<String>>, extra_data: Option<js_sys::Array>) -> Result<JsValue, JsValue> {
    let o: serde_json::Value = options.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(serde_json::Value::Null);
    let opts = bs_import::Options {
        add_supplies: o.get("addSupplies").and_then(|v| v.as_bool()).unwrap_or(true),
        flat: o.get("flat").and_then(|v| v.as_bool()).unwrap_or(false),
        schematic: o.get("schematic").and_then(|v| v.as_str()).map(|s| s.to_string()),
    };
    // files picked together with the schematic (.asy, .lib, sub-sheets): the importer finds them like neighbours on a disk
    let mut files = bs_import::MemFiles::default();
    if let (Some(names), Some(data)) = (extra_names, extra_data) {
        for (i, n) in names.iter().enumerate() {
            if let Some(b) = data.get(i as u32).dyn_ref::<js_sys::Uint8Array>() {
                files.insert(n, b.to_vec());
            }
        }
    }
    match bs_import::import(name, bytes, &files, &opts) {
        Ok(r) => {
            let out = serde_json::json!({ "doc": r.doc, "report": r.report, "diags": r.diags });
            Ok(to_js(&out))
        }
        Err(d) => {
            let first = d.first().map(|x| format!("{} {}", x.message, x.fix)).unwrap_or_else(|| format!("{name} could not be imported."));
            let e = js_sys::Error::new(&first);
            e.set_name("ImportError");
            put(&e, &JsValue::from_str("diags"), &to_js(&d));
            Err(e.into())
        }
    }
}

#[cfg(test)]
mod tests {
    /// The web failure estimate reads the reliability structure of the shipped example, whose group leaves `k` out
    /// (parallel). It refused it with "bad fmea structure: missing field `k`" before.
    #[cfg(feature = "engine")]
    #[test]
    fn web_failure_estimate_reads_the_example_structure_without_k() {
        let f = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/power-management/high-side-shunt-failure-estimate.bsc");
        let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(f).expect("the example")).expect("json");
        let st = doc["sim"]["failure"]["structure"].clone();
        assert!(st["groups"][0].get("k").is_none(), "the example still leaves k out: {st}");
        // the old read (plain serde) refuses it: "missing field `k`"
        assert!(serde_json::from_value::<bs_engine::probability::Structure>(st.clone()).is_err());
        let s = super::imp::fmea_structure(&serde_json::json!({ "structure": st })).expect("the structure is read").expect("one");
        assert_eq!(s.groups[0].k, s.groups[0].parts.len(), "k left out means parallel");
        assert!(super::imp::fmea_structure(&serde_json::json!({})).unwrap().is_none());
    }

    /// Every shipped example with a failure structure is read by the web failure estimate.
    #[cfg(feature = "engine")]
    #[test]
    fn web_failure_estimate_reads_every_example_structure() {
        fn walk(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() { walk(&p, out) } else if p.extension().is_some_and(|x| x == "bsc") { out.push(p) }
            }
        }
        let mut files = Vec::new();
        walk(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples")), &mut files);
        let mut n = 0;
        for f in files {
            let Ok(doc) = serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&f).unwrap()) else { continue };
            let st = &doc["sim"]["failure"]["structure"];
            if st.is_null() { continue }
            n += 1;
            super::imp::fmea_structure(&serde_json::json!({ "structure": st }))
                .unwrap_or_else(|d| panic!("{}: {} {}", f.display(), d.message, d.fix));
        }
        assert!(n >= 1, "no example has a failure structure");
    }

    #[cfg(feature = "engine")]
    use super::export_spice_deck;

    /// P17: `exportSpice` keeps its old flat deck with no second argument, and `hier: true` writes one `.subckt` for a
    /// sheet placed twice plus two `X` lines, with the `.end` this entry point has always written.
    #[cfg(feature = "engine")]
    #[test]
    fn export_spice_writes_the_flat_deck_by_default_and_a_hierarchical_one_when_asked() {
        let amp = r#"{"bsc":1,"parts":[{"id":"R1","type":"res","pins":[[0,0],[8,0]],"p":{"r":2000}},
                        {"id":"R2","type":"res","pins":[[8,0],[8,4]],"p":{"r":1000}},
                        {"id":"G","type":"gnd","pins":[[8,4]]}],
                    "ports":[{"name":"IN","at":[0,0]},{"name":"OUT","at":[8,0]}]}"#;
        let doc = r#"{"bsc":1,"name":"t",
              "parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
                       {"id":"RL","type":"res","pins":[[46,2],[46,6]],"p":{"r":1000}},
                       {"id":"G1","type":"gnd","pins":[[0,4]]},{"id":"G2","type":"gnd","pins":[[46,6]]}],
              "labels":[{"name":"VIN","at":[0,0]},{"name":"VIN","at":[20,2]},{"name":"MID","at":[26,2]},
                        {"name":"MID","at":[40,2]},{"name":"OUT","at":[46,2]}],
              "sheets":[
                {"id":"S1","name":"Amp","at":[20,0],"size":[6,4],
                 "pins":[{"name":"IN","side":"l","offset":2},{"name":"OUT","side":"r","offset":2}],"doc":__AMP__},
                {"id":"S2","name":"Amp","at":[40,0],"size":[6,4],
                 "pins":[{"name":"IN","side":"l","offset":2},{"name":"OUT","side":"r","offset":2}],"doc":__AMP__}]}"#
            .replace("__AMP__", amp);
        let flat = export_spice_deck(&doc, false).unwrap();
        assert!(flat.ends_with(".end\n") && !flat.contains(".subckt"), "{flat}");
        assert!(flat.contains("RS1_R1 VIN MID 2e3") && flat.contains("RS2_R1 MID OUT 2e3"), "{flat}");
        let hier = export_spice_deck(&doc, true).unwrap();
        assert_eq!(hier.matches(".subckt ").count(), 1, "{hier}");
        assert_eq!(hier.lines().filter(|l| l.starts_with("XS")).count(), 2, "{hier}");
        assert!(hier.ends_with(".end\n"), "{hier}");
        assert!(hier.contains(".subckt Amp IN OUT"), "{hier}");
    }

    /// P17: a vendor (`subckt`) part has no hierarchical form; `hier` is refused with the part named rather than
    /// writing a flat or behavioural deck. The flat export keeps its old shape (the part as a comment).
    #[cfg(feature = "engine")]
    #[test]
    fn export_spice_refuses_a_vendor_part_with_hier() {
        let doc = r#"{"bsc":1,"name":"vendor",
          "parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
                   {"id":"U1","type":"subckt","pins":[[0,0],[6,0]],
                    "p":{"model":"LM358","pinmap":[0,1],"modelText":".subckt LM358 in out\nE1 out 0 in 0 1\n.ends\n"}},
                   {"id":"G","type":"gnd","pins":[[0,4]]}],
          "labels":[{"name":"IN","at":[0,0]}]}"#;
        let e = export_spice_deck(doc, true).expect_err("hier must refuse a vendor part");
        let all = format!("{e:?}");
        assert!(all.contains("U1") && all.contains("LM358") && all.contains("does not write vendor models"), "{all}");
        assert!(export_spice_deck(doc, false).unwrap().contains("not exported"));
    }

    /// P1: the WASM `wavemath` export's JSON text: a plain expression is the `{kind:"series",…,x,y}` shape with the
    /// closed-form numbers, `xy` is `{kind:"xy",xName,yName,x,y}`, and a bad name is an `Err` carrying the engine's one
    /// `E_PARAM` Diag (the export throws it as an EngineError).
    #[cfg(feature = "engine")]
    #[test]
    fn wavemath_export_shapes_the_series_and_the_curve() {
        let h = 5e-6;
        let t: Vec<f64> = (0..=1000).map(|k| k as f64 * h).collect();
        let w = 2.0 * std::f64::consts::PI * 1e3;
        let series = vec![
            bs_engine::Series { name: "V(S)".into(), unit: "V".into(), values: t.iter().map(|&x| 2.0 * (w * x).sin()).collect() },
            bs_engine::Series { name: "V(C)".into(), unit: "V".into(), values: t.iter().map(|&x| (w * x).cos()).collect() },
        ];
        let v: serde_json::Value = serde_json::from_str(&super::imp::wave_math_json(&t, series.clone(), "ddt(V(S))").unwrap()).unwrap();
        assert_eq!(v["kind"], "series");
        assert_eq!(v["unit"], "V/s");
        let x = v["x"].as_array().unwrap();
        let y = v["y"].as_array().unwrap();
        assert_eq!(x.len(), t.len());
        assert_eq!(y.len(), t.len());
        let tol = 2.0 * w.powi(3) * h * h / 2.0;
        for k in 0..t.len() {
            let want = 2.0 * w * (w * t[k]).cos();
            assert!((y[k].as_f64().unwrap() - want).abs() <= tol, "ddt at sample {k}: {} for {want} (tolerance {tol})", y[k]);
        }
        let xy: serde_json::Value = serde_json::from_str(&super::imp::wave_math_json(&t, series.clone(), "xy(V(S),V(C))").unwrap()).unwrap();
        assert_eq!(xy["kind"], "xy");
        assert_eq!(xy["xName"], "V(S)");
        assert_eq!(xy["yName"], "V(C)");
        assert_eq!(xy["x"].as_array().unwrap().len(), t.len());
        assert_eq!(xy["y"].as_array().unwrap().len(), t.len());
        let bad = super::imp::wave_math_json(&t, series, "ddt(V(NOPE))").expect_err("a missing signal is a Diag");
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0].code, "E_PARAM");
        assert!(bad[0].message.contains("V(NOPE)"), "{}", bad[0].message);
    }
}
