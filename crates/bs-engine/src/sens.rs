//! DC sensitivity analysis (ngspice `.sens`): the derivative of one output at the operating point with respect to every
//! part parameter, by the adjoint method.
//!
//! The operating point satisfies `F(x, p) = 0`; `A = dF/dx` is the small-signal matrix the AC, noise and pole-zero
//! analyses use (`Engine::linearize`, with the gmin shunts of the operating point included and the independent sources
//! already zeroed in the matrix). For an output that is a linear functional of the solution, `y = c^T x` (a node
//! voltage, a difference of two nodes, a branch current or a pin current):
//!
//! ```text
//! A^T lambda = c        one LU factor of A^T and one solve, for the whole table
//! dy/dp      = -lambda^T dF/dp
//! ```
//!
//! `dF/dp` is one part's own load difference: `F` receives `G_k(p) x - b_k(p)` from device `k`, so at the fixed
//! operating point `dF_k/dp = (dG_k/dp) x - db_k/dp`. The analysis swaps the parameter in place (`Device::update`, the
//! live editor's path) and takes the device's load before and after (`Engine::device_load`). A parameter whose stamp is
//! exactly linear in the value (a resistor's conductance, a source's value, a controlled source's gain) uses the exact
//! coefficient of that stamp instead of a difference, which is what makes the linear rows exact to round-off. So each
//! parameter costs one or two device loads and one dot product while the factorization and solve happen once: a direct
//! (tangent) method would need one sparse solve per parameter and a perturbation method a whole operating point per
//! parameter.
//!
//! A two-terminal part's current (not an unknown of the solution) is its pin current: its derivative is
//! `s dF_k/dp[a] - w^T dF/dp`, with `w` from one more transposed solve of the part's own Jacobian row `a` (the explicit
//! `dI/dp` at fixed `x` plus the `dI/dx` term), so `I(R1)` works as well as `I(V1)`.
//!
//! A parameter the model cannot change in place (`Device::update` refuses: an explicit `esr: 0` that would gain a
//! presence, a part whose model would have to be rebuilt), or one whose derivative is not a finite number, is left out
//! of the table with a `W_SENS` warning naming it; the rest of the table is still reported.
//!
//! `A` is the AC/noise/pole-zero linearization (`Engine::linearize`), which is the DC Jacobian exactly for every
//! memoryless part, but the small-signal matrix of a device that branches on the analysis mode: an IGBT's tail, a
//! regulator's ripple, a PWM block, a transmission line's history seeding. On those parts a row is the derivative of
//! the matrix the other small-signal analyses use, not of the strict DC operating-point equations; the transfer
//! function takes its matrix the same way, so the two agree with each other.
use crate::analysis::SimOptions;
use crate::circuit::{Circuit, Part};
use crate::diag::{codes, Diag};
use crate::engine::Engine;
use crate::matrix::{Lu, Pattern};
use serde::{Deserialize, Serialize};

/// A parameter whose sensitivity could not be taken: its row is left out of the table. The code lives in
/// [`codes`](crate::diag::codes) with the other analyses' warnings and is re-exported here for the callers.
pub use crate::diag::codes::W_SENS;

/// One row of a sensitivity table: the derivative of the output with respect to one parameter of one part.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SensRow {
    /// `<part>.<parameter>`, for example `R1.r`.
    pub name: String,
    /// The part id.
    pub part: String,
    /// The part kind (`res`, `vdc`, ...).
    pub kind: String,
    /// The parameter key as the file has it (`r`, `is`, ...).
    pub param: String,
    /// The nominal value in SI units.
    pub value: f64,
    /// The SI unit of the parameter (`ohm`, `V`, `S`, `F`, `1` for a pure number, empty when unknown).
    pub unit: String,
    /// d(output)/d(parameter), in output unit per parameter unit.
    pub sensitivity: f64,
    /// d(output)/d(ln parameter) = sensitivity * value (ngspice's `_scale` column): the change per unit relative
    /// change of the parameter, 0 when the value is 0 (ln 0 does not exist).
    pub normalized_relative: f64,
}

/// A DC sensitivity result: the output, its operating-point value and one row per parameter.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SensResult {
    /// `V(OUT)`, `V(OUT,REF)` or `I(V1)`.
    pub output: String,
    /// `V` for a node voltage, `A` for a current.
    pub output_unit: String,
    /// The output at the operating point (V or A).
    pub output_value: f64,
    /// One row per parameter, in part order and then the order of the part's keys.
    pub rows: Vec<SensRow>,
    #[serde(default)]
    pub diags: Vec<Diag>,
}

/// The sensitivity of `output` to every numeric parameter the parts set, at the DC operating point.
///
/// `output` is `V(<net>)`, `V(<net>,<ref>)` (a difference) or `I(<part>)`: the branch current of a part whose current
/// is an unknown of the solution (a voltage source, a VCVS/CCVS or an inductor), or the pin current of a two-terminal
/// part. `params` is the row filter: empty is every row, `R1` (all of R1), `R1.r` (one row) and `r` (every `r` row)
/// are matched case-insensitively, and a filter entry that matches no row is an `E_PARAM` - a typo and an AC-only
/// parameter are named, not answered with an empty table.
pub fn sens(c: &Circuit, output: &str, params: &[String], o: &SimOptions) -> Result<SensResult, Vec<Diag>> {
    let spec = Spec::parse(c, output)?;
    let picked = pick_rows(c, params)?;
    let mut e = crate::analysis::engine_for(c, o)?;
    e.op().map_err(|d| vec![d])?;
    let mut diags = std::mem::take(&mut e.diags);
    let x = e.x.clone();
    let (g, _cap) = e.linearize().map_err(|d| vec![d])?;
    let n = e.n_unknowns();
    let pos = e.pattern().pos.clone();
    let target = Target::resolve(c, &mut e, &spec, &x)?;
    if !target.value.is_finite() {
        return Err(vec![Diag::error(
            codes::E_NUMERIC,
            format!("The sensitivity output {} is {} at the operating point, not a finite number.", target.name, target.value),
            "Check for a part value at a limit. Run the operating point first.",
        )]);
    }
    // A^T: the same entries as A with row and column swapped, factored once for the whole table
    let mut pat_t = Pattern::new();
    let tmap: Vec<usize> = pos.iter().map(|&(r, cc)| pat_t.entry(cc, r)).collect();
    let mut g_t = vec![0.0f64; pat_t.len()];
    for h in 1..g.len() {
        g_t[tmap[h]] += g[h];
    }
    g_t[0] = 0.0;
    let mut lu: Lu<f64> = Lu::new(n, &pat_t);
    lu.factor(&g_t).map_err(|_| {
        vec![Diag::error(
            codes::E_SINGULAR,
            format!("The sensitivity of {} could not be computed. The small-signal matrix is singular.", target.name),
            "Look for a floating net or a loop of voltage sources. If W_GMIN_SHUNT was needed, that node has no DC path.",
        )]
    })?;
    // the adjoint vector of the output: c^T A^-1 (a node pair or a branch) or, for a pin current, the part's own row
    let mut lambda = vec![0.0f64; n + 1];
    match &target.pin {
        None => {
            for &(i, k) in &target.functional {
                lambda[i] += k;
            }
            lu.solve(&mut lambda);
        }
        Some(p) => {
            let (g_out, _b_out) = e.device_load(p.part);
            for h in 1..g_out.len() {
                if pos[h].0 == p.node && g_out[h] != 0.0 {
                    lambda[pos[h].1] += p.sign * g_out[h];
                }
            }
            lu.solve(&mut lambda);
        }
    }
    let mut rows = Vec::new();
    for (k, keys) in picked {
        let part = &c.parts[k];
        let (g0, b0) = e.device_load(k);
        let f0 = residual(&g0, &b0, &x, &pos);
        let mut usable = true;
        let total = keys.len();
        for (i, key) in keys.into_iter().enumerate() {
            if !usable {
                // the nominal part could not be put back after an earlier perturbation: no further key of this part
                // can be differentiated, and the table says so instead of dropping the rest silently
                diags.push(
                    Diag::warning(
                        W_SENS,
                        format!(
                            "{}.{} and the other parameters of {} are left out of the sensitivity table. The part could not be put back after an earlier perturbation, {} of {total} rows kept.",
                            part.id, key, part.id, i
                        ),
                        "The rest of the table is unaffected. Check the part's values and run the operating point first.",
                    )
                    .with_parts([part.id.clone()]),
                );
                break;
            }
            let value = part.num(&key, f64::NAN);
            if !value.is_finite() {
                continue;
            }
            let method = method_of(&part.kind, &key);
            // a proportional stamp whose part also stamps a constant (a current-limited VCCS at its limit) is not
            // proportional at all: fall back to the difference. Index 0 is the ground slot, where the load may keep
            // a value that no equation reads.
            let proportional = method == Method::Scale && b0.iter().skip(1).all(|v| *v == 0.0);
            let df = if method == Method::Zero {
                vec![0.0; n + 1]
            } else if method == Method::InvScale && value < 1e-9 {
                // a resistor at or past its 1e-9 ohm clamp: the model's slope is 0 there
                vec![0.0; n + 1]
            } else if method == Method::InvScale {
                f0.iter().map(|v| -v / value).collect()
            } else if proportional && value != 0.0 {
                // the whole load is the value times a fixed coefficient
                f0.iter().map(|v| v / value).collect()
            } else if method == Method::Affine || proportional {
                // an affine stamp: the same stamp at the base value cancels bit for bit, so the difference is exact
                let base = if value != 0.0 { 0.0 } else { 1.0 };
                match load_perturbed(&mut e, c, k, &key, base, &mut usable) {
                    Ok((gb, bb)) => {
                        let fb = residual(&gb, &bb, &x, &pos);
                        let d = value - base;
                        f0.iter().zip(&fb).map(|(a, b)| (a - b) / d).collect()
                    }
                    Err(why) => {
                        diags.push(cannot_perturb(part, &key, &why));
                        continue;
                    }
                }
            } else {
                match difference(&mut e, c, k, &key, value, &x, &pos, &f0, &mut usable) {
                    Ok(df) => df,
                    Err(why) => {
                        diags.push(cannot_perturb(part, &key, &why));
                        continue;
                    }
                }
            };
            let mut sensitivity = -dot(&lambda, &df);
            if let Some(p) = &target.pin {
                if p.part == k {
                    // the pin current's own dependence on the parameter, at the fixed operating point
                    sensitivity += p.sign * df[p.node];
                }
            }
            if !sensitivity.is_finite() {
                diags.push(Diag::warning(
                    W_SENS,
                    format!("{}.{} is left out of the sensitivity table: its derivative is not a finite number.", part.id, key),
                    "Check the part's value and run the operating point first.",
                )
                .with_parts([part.id.clone()]));
                continue;
            }
            rows.push(SensRow {
                name: format!("{}.{}", part.id, key),
                part: part.id.clone(),
                kind: part.kind.clone(),
                param: key.clone(),
                value,
                unit: unit_of(&part.kind, &key).to_string(),
                sensitivity,
                normalized_relative: if value != 0.0 { sensitivity * value } else { 0.0 },
            });
        }
    }
    Ok(SensResult { output: target.name, output_unit: target.unit.to_string(), output_value: target.value, rows, diags })
}

/// The output of a `.sens` card before the engine exists: the names are resolved, a part's branch is not (its current
/// is only known once the model is built).
enum Spec {
    Voltage { out: usize, reference: usize },
    Current { part: usize },
}

impl Spec {
    fn parse(c: &Circuit, output: &str) -> Result<Spec, Vec<Diag>> {
        let s = output.trim();
        if s.is_empty() {
            return Err(vec![Diag::error(
                codes::E_PARAM,
                "The sensitivity analysis needs an output.",
                "Name the output: V(OUT) for a node, V(OUT,REF) for a difference, or I(V1) for a part current.",
            )]);
        }
        if let Some(inner) = current_inner(s) {
            let id = inner.trim();
            if let Some(part) = c.part_index(id) {
                return Ok(Spec::Current { part });
            }
            if let Some(why) = crate::circuit::bypass_reason(c, id) {
                return Err(vec![Diag::error(
                    codes::E_PARAM,
                    format!("Sensitivity output {s} names a part that {why}, so it is not in the simulated circuit."),
                    "Put the part back in the circuit, or name another one.",
                )]);
            }
            return Err(vec![Diag::error(
                codes::E_PARAM,
                format!("Sensitivity output {s} names no part of the circuit."),
                "Name the part by its id, I(V1), or use V(OUT) for a node voltage.",
            )]);
        }
        let (on, oref) = crate::noise::split_output_in(c, s);
        if on.is_empty() {
            return Err(vec![Diag::error(
                codes::E_PARAM,
                format!("The sensitivity output {s} names no net."),
                "Name the net, V(OUT) or V(OUT,REF), or a part current I(V1).",
            )]);
        }
        let Some(out) = crate::noise::net_index(c, &on) else {
            return Err(vec![Diag::error(
                codes::E_PARAM,
                format!("There is no net {on} in the circuit for the sensitivity output."),
                "Label and name the output net: V(OUT), or V(OUT,REF) for a difference.",
            )]);
        };
        let reference = match &oref {
            Some(r) => match crate::noise::net_index(c, r) {
                Some(k) => k,
                None => {
                    return Err(vec![Diag::error(
                        codes::E_PARAM,
                        format!("There is no net {r} in the circuit for the sensitivity reference."),
                        "Name a labelled net as the reference, or leave it out for ground.",
                    )])
                }
            },
            None => 0,
        };
        if out == reference {
            return Err(vec![Diag::error(
                codes::E_PARAM,
                format!("The sensitivity output {s} is the reference node itself."),
                "Pick an output net other than ground, and a reference other than the output.",
            )]);
        }
        Ok(Spec::Voltage { out, reference })
    }
}

/// The `(...)` of `I(...)`, case-insensitively; None when the text is not a part current.
fn current_inner(s: &str) -> Option<&str> {
    let t = s.trim();
    let b = t.as_bytes();
    if b.len() >= 3 && (b[0] == b'I' || b[0] == b'i') && b[1] == b'(' && t.ends_with(')') {
        Some(&t[2..t.len() - 1])
    } else {
        None
    }
}

/// The output functional `c` (one entry per unknown), its name, unit and operating-point value, and, for a pin current,
/// the part's residual row that carries the current.
struct Target {
    name: String,
    unit: &'static str,
    value: f64,
    /// `c` of `y = c^T x`; empty for a pin current (its adjoint comes from the part's own row).
    functional: Vec<(usize, f64)>,
    pin: Option<PinRow>,
}

/// A two-terminal part's current: its own residual row (node, sign) carries the explicit `dI/dp` term.
struct PinRow {
    part: usize,
    node: usize,
    sign: f64,
}

impl Target {
    fn resolve(c: &Circuit, e: &mut Engine, spec: &Spec, x: &[f64]) -> Result<Target, Vec<Diag>> {
        match *spec {
            Spec::Voltage { out, reference } => {
                let v = e.node_v();
                let name = if reference == 0 {
                    format!("V({})", c.nets[out].name)
                } else {
                    format!("V({},{})", c.nets[out].name, c.nets[reference].name)
                };
                let mut functional = vec![(out, 1.0)];
                if reference != 0 {
                    functional.push((reference, -1.0));
                }
                Ok(Target { name, unit: "V", value: v[out] - v[reference], functional, pin: None })
            }
            Spec::Current { part } => {
                let id = c.parts[part].id.clone();
                let kind = c.parts[part].kind.clone();
                if let Some(br) = e.devs[part].branch() {
                    return Ok(Target { name: format!("I({id})"), unit: "A", value: x[br], functional: vec![(br, 1.0)], pin: None });
                }
                if c.parts[part].nets.len() != 2 {
                    return Err(vec![Diag::error(
                        codes::E_PARAM,
                        format!("Sensitivity output I({id}) cannot be taken: a {kind} has no current of its own in the DC solution."),
                        "Name a voltage source, controlled voltage source, inductor or two-terminal part. V(OUT) gives a node voltage.",
                    )
                    .with_parts([id])]);
                }
                // a two-terminal part: its pin-0 current; a pin-0 on ground uses the other pin with the sign flipped
                let (node, sign) = if c.parts[part].nets[0] != 0 { (c.parts[part].nets[0], 1.0) } else { (c.parts[part].nets[1], -1.0) };
                let mut buf = Vec::new();
                let value = e.pin_current(part, 0, &mut buf);
                Ok(Target { name: format!("I({id})"), unit: "A", value, functional: Vec::new(), pin: Some(PinRow { part, node, sign }) })
            }
        }
    }
}

/// The rows the filter selects, as part index and parameter keys, in part order and key order. A filter entry that
/// matches no row is an `E_PARAM` naming it.
fn pick_rows(c: &Circuit, filter: &[String]) -> Result<Vec<(usize, Vec<String>)>, Vec<Diag>> {
    let mut picked: Vec<(usize, Vec<String>)> = Vec::new();
    let mut matched = vec![false; filter.len()];
    for (k, part) in c.parts.iter().enumerate() {
        let mut keys = Vec::new();
        for key in part.p.keys() {
            if !is_value(part, key) {
                continue;
            }
            let mut hit = filter.is_empty();
            let name = format!("{}.{}", part.id, key);
            for (i, f) in filter.iter().enumerate() {
                let f = f.trim();
                if f.is_empty() {
                    continue;
                }
                if name.eq_ignore_ascii_case(f) || (!f.contains('.') && (part.id.eq_ignore_ascii_case(f) || key.eq_ignore_ascii_case(f))) {
                    hit = true;
                    matched[i] = true;
                }
            }
            if hit {
                keys.push(key.clone());
            }
        }
        if !keys.is_empty() {
            picked.push((k, keys));
        }
    }
    if let Some(i) = matched.iter().position(|m| !m) {
        let shown: String = filter[i].trim().chars().take(40).collect();
        return Err(vec![Diag::error(
            codes::E_PARAM,
            format!("No sensitivity row matches `{shown}`."),
            "Name a part (R1), a part and parameter (R1.r), or a parameter (r).",
        )]);
    }
    Ok(picked)
}

/// Is this key a circuit value the part sets? A tolerance or an initial condition is an analysis setting, an internal
/// flag starts with `_`, and only a JSON number (or a boolean flag) is a value. A text field is a display label (the
/// `value` most parts carry), a POLY coefficient list, a model name or a file path, and `Part::num` would read what
/// looks like a number at its start (`"33nF"` is 33e-9, `"12 V input"` is 12): a fabricated value with a meaningless
/// derivative is worse than no row, so such a key gets none.
fn is_value(part: &Part, key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    let analysis_only = k == "ic" || k == "ic_v" || k == "ic_i" || k.starts_with("tol") || k.ends_with("_tol");
    !analysis_only && !key.starts_with('_') && part.p.get(key).is_some_and(|v| v.is_number() || v.is_boolean())
}

/// How the derivative of one parameter's load is taken.
#[derive(Clone, Copy, PartialEq)]
enum Method {
    /// The parameter does not enter the DC matrix at all (a capacitor's value, an inductor's value): the row is 0.
    Zero,
    /// The whole load is the value times a fixed coefficient (a VCCS's transconductance).
    Scale,
    /// The stamp is the inverse of the value (a resistor's conductance, clamped at 1e-9 ohm).
    InvScale,
    /// The load is affine in the value (an independent source's DC value): a difference against the base value is
    /// exact, because the rest of the stamp cancels bit for bit.
    Affine,
    /// Anything else: a central difference of the two loads (one-sided at 0, where the model may clamp).
    Difference,
}

/// The parameters whose stamp is exactly linear in the value (or in its inverse). Everything else is differentiated
/// numerically: a difference of a linear stamp cannot reach the 1e-12 the linear rows are held to, and for a nonlinear
/// model it is the right local slope anyway.
fn method_of(kind: &str, key: &str) -> Method {
    match (kind, key) {
        // open at DC: the value never enters the matrix (the row is reported as 0)
        ("cap", "c") | ("ind", "l") => Method::Zero,
        ("res", "r") => Method::InvScale,
        ("vccs", "gm") => Method::Scale,
        // the DC value of an independent source at t = 0 is affine in these keys
        ("vdc" | "battery", "v") | ("idc", "i") => Method::Affine,
        ("vsin" | "isin", "offset" | "amp") | ("vpulse" | "vsquare", "v1" | "v2" | "vlo" | "vhi") => Method::Affine,
        _ => Method::Difference,
    }
}

/// Why a parameter could not be perturbed: the reason a `W_SENS` warning names. Kept as a small type instead of the
/// `String` the helpers used to return, so the table code never formats a message for a row it does not have to skip.
#[derive(Debug)]
enum Why {
    /// `Device::update` refused the change in place (a presence change such as an explicit `esr: 0` gaining a value).
    InPlace,
    /// The part would have to be rebuilt for the change.
    Rebuild,
    /// The model's own diagnostic (boxed so the error stays small).
    Model(Box<Diag>),
    /// The part could not be put back after the perturbation.
    Restore,
    /// The step is below the resolution of the parameter's number.
    Resolution,
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::InPlace => f.write_str("the model cannot take the change in place"),
            Why::Rebuild => f.write_str("the part model would have to be rebuilt"),
            Why::Model(d) => f.write_str(format!("{} {}", d.message.trim(), d.fix.trim()).trim()),
            Why::Restore => f.write_str("the part could not be put back after the perturbation"),
            Why::Resolution => f.write_str("the perturbation is below the resolution of the number"),
        }
    }
}

/// The load of device `k` with `key` set to `value`, and the nominal part put back afterwards: `Err` is the reason the
/// model refused (the parameter is skipped with `W_SENS`); `usable` turns false when the part could not be restored,
/// after which no further parameter of the part may be differentiated.
fn load_perturbed(e: &mut Engine, c: &Circuit, k: usize, key: &str, value: f64, usable: &mut bool) -> Result<(Vec<f64>, Vec<f64>), Why> {
    let nominal = &c.parts[k];
    let mut np = nominal.clone();
    np.p.insert(key.to_string(), serde_json::Value::from(value));
    if crate::devices::needs_rebuild(nominal, &np) {
        return Err(Why::Rebuild);
    }
    match e.devs[k].update(&np) {
        Ok(true) => {}
        Ok(false) => return Err(Why::InPlace),
        Err(d) => return Err(Why::Model(Box::new(d))),
    }
    let load = e.device_load(k);
    match e.devs[k].update(nominal) {
        Ok(true) => Ok(load),
        _ => {
            *usable = false;
            Err(Why::Restore)
        }
    }
}

/// The difference of device `k`'s load with respect to `key`, central and Richardson-extrapolated:
/// `D(h) = (F(p + h) - F(p - h)) / 2h` and `(4 D(h) - D(2h)) / 3`, which cancels the O(h^2) truncation of a smooth
/// model. `h = 2e-4 |p|` balances two errors that pull in opposite directions: a smaller step makes the difference of
/// two nearly equal stamps (a series resistance's current, 0.63 A of which 0.37 mA is the parameter's share) drown in
/// the stamps' own round-off, a larger one lets the model's curvature show. The derivative of a *linear* parameter is
/// taken from the stamp itself (see [`method_of`]) and needs none of this.
///
/// At `p = 0` the difference is one-sided (the model may clamp the value at 0, so a negative side is not the same
/// function), `2 D(h) - D(2h)`, which cancels the O(h) term the same way; the second load is taken at `2h`, never at
/// `h` again, or the extrapolation would be a no-op and the row would keep the O(h) error.
fn difference(e: &mut Engine, c: &Circuit, k: usize, key: &str, value: f64, x: &[f64], pos: &[(usize, usize)], f0: &[f64], usable: &mut bool) -> Result<Vec<f64>, Why> {
    let h = if value != 0.0 { 2e-4 * value.abs() } else { 2e-4 };
    if value + 2.0 * h == value {
        return Err(Why::Resolution);
    }
    let slope = |e: &mut Engine, step: f64, usable: &mut bool| -> Result<Vec<f64>, Why> {
        let (gu, bu) = load_perturbed(e, c, k, key, value + step, usable)?;
        let fu = residual(&gu, &bu, x, pos);
        if value == 0.0 {
            Ok(fu.iter().zip(f0).map(|(a, b)| (a - b) / step).collect())
        } else {
            let (gd, bd) = load_perturbed(e, c, k, key, value - step, usable)?;
            let fd = residual(&gd, &bd, x, pos);
            Ok(fu.iter().zip(&fd).map(|(a, b)| (a - b) / (2.0 * step)).collect())
        }
    };
    let d1 = slope(e, h, usable)?;
    let d2 = slope(e, 2.0 * h, usable)?;
    Ok(if value == 0.0 { d1.iter().zip(&d2).map(|(a, b)| 2.0 * a - b).collect() } else { d1.iter().zip(&d2).map(|(a, b)| (4.0 * a - b) / 3.0).collect() })
}

/// `F_k(x) = G_k x - b_k` of one device's load: its share of the operating-point residual.
fn residual(g: &[f64], b: &[f64], x: &[f64], pos: &[(usize, usize)]) -> Vec<f64> {
    let mut f = vec![0.0f64; x.len()];
    for h in 1..g.len() {
        let v = g[h];
        if v != 0.0 {
            let (r, col) = pos[h];
            f[r] += v * x[col];
        }
    }
    for r in 1..f.len() {
        f[r] -= b[r];
    }
    f
}

/// `sum(a[i] * b[i])` over the unknowns (index 0 is the ground slot).
fn dot(a: &[f64], b: &[f64]) -> f64 {
    let mut s = 0.0;
    for i in 1..a.len().min(b.len()) {
        s += a[i] * b[i];
    }
    s
}

/// A diagnostic for a row that had to be left out, naming the part and the key.
fn cannot_perturb(part: &Part, key: &str, why: &Why) -> Diag {
    Diag::warning(
        W_SENS,
        format!("{}.{} is left out of the sensitivity table: {why}.", part.id, key),
        format!("The rest of the table is unaffected. Set {} {} to a value the model can take in place, or leave the part out.", part.id, key),
    )
    .with_parts([part.id.clone()])
}

/// The SI unit of a parameter. A few names mean different things on different kinds - a MOSFET's `l` is a length in
/// metres where an inductor's `l` is a value in henries, a diode's `fc` is a capacitance coefficient where a filter's
/// `fc` is a frequency - so those are matched on the pair; the rest by the key alone. Empty when the unit is not
/// known: an empty unit is allowed by the docs, a wrong one ("2e-6 H" for a 2 um channel) is not.
fn unit_of(kind: &str, key: &str) -> &'static str {
    match (kind, key) {
        ("vcvs", "gain") => "V/V",
        ("cccs", "gain") => "A/A",
        // MOSFET geometry and model parameters: lengths in metres, areas in m^2, a junction capacitance in F, the
        // built-in potentials in V, the forward-bias coefficient dimensionless and the transconductance parameters in A/V^2
        ("nmos" | "pmos", "l" | "w" | "ld" | "tox") => "m",
        ("nmos" | "pmos", "ad" | "as") => "m^2",
        ("nmos" | "pmos", "cj") => "F",
        ("nmos" | "pmos", "pb" | "phi") => "V",
        ("nmos" | "pmos" | "diode" | "led", "fc") => "1",
        ("nmos" | "pmos" | "njf" | "pjf", "kp" | "beta") => "A/V^2",
        ("diode" | "led", "pb" | "phi") => "V",
        // a source's amplitude is a voltage for a voltage source and a current for a current source
        ("vsin", "amp") => "V",
        ("isin", "amp") => "A",
        // a controlled source's current limit, in A
        ("vccs", "imax" | "imin") => "A",
        _ => match key {
            "r" | "rs" | "esr" | "dcr" | "rp" | "r_end" | "rt" | "ron" | "roff" | "rd" | "rg" | "rb" | "rc" | "re" | "r_iso" => "ohm",
            "c" | "cj0" | "cjo" | "cp" | "c_iso" | "cgd" | "cgdmin" | "cgdmax" | "cgs" | "cbd" | "cbs" => "F",
            "l" | "esl" | "ls" | "lp" => "H",
            "v" | "v1" | "v2" | "vlo" | "vhi" | "offset" | "vto" | "bv" | "vmax" | "vmin" | "vo" | "va" | "vpp" | "vcm" => "V",
            "i" | "is" | "ipp" | "ibv" | "icc" => "A",
            "gm" | "gds" | "gfs" | "gos" => "S",
            "freq" | "f0" | "fm" | "fc" | "fs" => "Hz",
            "temp" | "t_amb" | "dtemp" | "tnom" => "degC",
            "tt" | "tf" | "tr" | "delay" | "rise" | "fall" | "width" | "period" | "td1" | "td2" | "tau1" | "tau2" => "s",
            "n" | "nf" | "nr" | "m" | "area" | "pos" | "duty" | "kp" | "beta" => "1",
            "lambda" => "1/V",
            _ => "",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load_json(parts: &str, labels: &str) -> Circuit {
        let json = format!(r#"{{"bsc":1,"name":"t","parts":[{parts}],"labels":[{labels}]}}"#);
        crate::load(&json).unwrap_or_else(|d| panic!("{d:#?}"))
    }

    /// V1 10 V, R1 1 k IN-OUT, R2 2 k OUT-0 (the engine's `.sens` divider), with extra parts and labels on the right.
    fn divider(extra_parts: &str, extra_labels: &str) -> Circuit {
        let parts = format!(
            r#"{{"id":"V1","type":"vdc","pins":[[2,0],[4,0]],"p":{{"v":10,"tol":0}}}},
               {{"id":"R1","type":"res","pins":[[6,0],[8,0]],"p":{{"r":1000,"tol":0}}}},
               {{"id":"R2","type":"res","pins":[[10,0],[12,0]],"p":{{"r":2000,"tol":0}}}},
               {{"id":"GND","type":"gnd","pins":[[4,0]]}}{extra_parts}"#
        );
        let labels = format!(
            r#"{{"name":"IN","at":[2,0]}},{{"name":"0","at":[4,0]}},
               {{"name":"IN","at":[6,0]}},{{"name":"OUT","at":[8,0]}},
               {{"name":"OUT","at":[10,0]}},{{"name":"0","at":[12,0]}}{extra_labels}"#
        );
        load_json(&parts, &labels)
    }

    fn row<'a>(r: &'a SensResult, name: &str) -> &'a SensRow {
        r.rows.iter().find(|x| x.name == name).unwrap_or_else(|| panic!("no row {name}: {:?}", r.rows.iter().map(|x| &x.name).collect::<Vec<_>>()))
    }

    fn close_rel(a: f64, want: f64, rel: f64) -> bool {
        a.is_finite() && (a - want).abs() <= rel * want.abs() + 1e-15
    }

    /// A two-terminal part's current is a sensitivity output too: its own residual row (the explicit dI/dp at fixed x)
    /// and one more transposed solve carry the pin current's derivative. Closed form on the divider:
    /// I(R1) = Vin/(R1+R2) = 3.3333 mA, dI/dR1 = dI/dR2 = -Vin/(R1+R2)^2, dI/dVin = 1/(R1+R2).
    #[test]
    fn a_two_terminal_parts_current_is_differentiated() {
        let c = divider("", "");
        let r = sens(&c, "I(R1)", &[], &SimOptions::default()).unwrap_or_else(|d| panic!("{d:#?}"));
        assert_eq!(r.output, "I(R1)");
        assert_eq!(r.output_unit, "A");
        assert!(close_rel(r.output_value, 10.0 / 3000.0, 1e-12), "I(R1) {}", r.output_value);
        let v = row(&r, "V1.v");
        let r1 = row(&r, "R1.r");
        let r2 = row(&r, "R2.r");
        assert!(close_rel(r1.sensitivity, -10.0 / 9e6, 1e-12), "dI/dR1 {}", r1.sensitivity);
        assert!(close_rel(r2.sensitivity, -10.0 / 9e6, 1e-12), "dI/dR2 {}", r2.sensitivity);
        assert!(close_rel(v.sensitivity, 1.0 / 3000.0, 1e-12), "dI/dVin {}", v.sensitivity);
    }

    /// An explicit `esr: 0` that would gain a presence is a perturbation the model refuses: the row is left out with
    /// `W_SENS` naming it, and every other row is still there.
    #[test]
    fn a_parameter_that_cannot_be_perturbed_is_left_out_with_w_sens() {
        let c = divider(
            r#",{"id":"C1","type":"cap","pins":[[14,0],[16,0]],"p":{"c":1e-6,"esr":0}}"#,
            r#",{"name":"OUT","at":[14,0]},{"name":"0","at":[16,0]}"#,
        );
        let r = sens(&c, "V(OUT)", &[], &SimOptions::default()).unwrap_or_else(|d| panic!("{d:#?}"));
        let names: Vec<&str> = r.rows.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["V1.v", "R1.r", "R2.r", "C1.c"], "the esr row is left out, the c row is 0 at DC");
        assert!(row(&r, "C1.c").sensitivity.abs() < 1e-15, "C1.c {}", row(&r, "C1.c").sensitivity);
        let warn = r.diags.iter().find(|d| d.code == W_SENS).unwrap_or_else(|| panic!("no W_SENS in {:#?}", r.diags));
        assert_eq!(warn.severity, crate::diag::Severity::Warning);
        assert!(warn.message.contains("C1.esr"), "{}", warn.message);
        assert!(!warn.fix.trim().is_empty());
        assert!(!r.diags.iter().any(|d| d.severity == crate::diag::Severity::Error), "{:#?}", r.diags);
    }

    /// A text-valued part field is not a numeric parameter: a POLY coefficient list (`"0 0.002"`) is not a scalar and
    /// its first number is not the parameter, and the display label most parts carry in `value` ("100k", "33nF") is
    /// text, not a circuit value. Neither is a row - the old rule read both through `Part::num` and reported a
    /// fabricated value and a meaningless derivative (`G1.poly` -9000, `R_TOP.value` 100000 in the shipped example).
    #[test]
    fn text_fields_are_not_sensitivity_rows() {
        let c = divider(
            r#",{"id":"V2","type":"vdc","pins":[[14,0],[16,0]],"p":{"v":1}},
               {"id":"G1","type":"vccs","pins":[[18,0],[20,0],[22,0],[24,0]],"p":{"gm":0.001,"poly":"0 0.002"}},
               {"id":"R3","type":"res","pins":[[26,0],[28,0]],"p":{"r":1000,"value":"100k"}},
               {"id":"C1","type":"cap","pins":[[30,0],[32,0]],"p":{"c":1e-6,"value":"33nF"}}"#,
            r#",{"name":"0","at":[14,0]},{"name":"C","at":[16,0]},
                {"name":"GOUT","at":[18,0]},{"name":"0","at":[20,0]},{"name":"C","at":[22,0]},{"name":"0","at":[24,0]},
                {"name":"GOUT","at":[26,0]},{"name":"0","at":[28,0]},
                {"name":"GOUT","at":[30,0]},{"name":"0","at":[32,0]}"#,
        );
        let r = sens(&c, "V(GOUT)", &[], &SimOptions::default()).unwrap_or_else(|d| panic!("{d:#?}"));
        let names: Vec<&str> = r.rows.iter().map(|x| x.name.as_str()).collect();
        assert!(names.contains(&"G1.gm"), "the numeric gm key is still a row: {names:?}");
        assert!(!names.iter().any(|n| n.ends_with(".poly")), "the POLY coefficient list is not a parameter: {names:?}");
        assert!(!names.iter().any(|n| n.ends_with(".value")), "a display label is not a parameter: {names:?}");
        assert_eq!(row(&r, "R3.r").value, 1000.0);
        assert_eq!(row(&r, "C1.c").value, 1e-6);
        // a filter naming one of them finds no row and says so, instead of answering with a fabricated one
        assert!(sens(&c, "V(GOUT)", &["G1.poly".to_string()], &SimOptions::default()).is_err(), "G1.poly is no row");
        assert!(sens(&c, "V(GOUT)", &["value".to_string()], &SimOptions::default()).is_err(), "value is no row");
    }

    /// M1 (level 1) in a common-source stage: VDD 10 V, RL 5 k, gate at `gate` volts and threshold `vto`; the output
    /// is V(D). Its `vto` is a Difference-class nonlinear parameter, so a zero-valued one is what exercises the
    /// one-sided branch of [`difference`].
    fn mos_deck(vto: f64, gate: f64) -> Circuit {
        let parts = format!(
            r#"{{"id":"VDD","type":"vdc","pins":[[2,0],[4,0]],"p":{{"v":10}}}},
               {{"id":"VG","type":"vdc","pins":[[6,0],[8,0]],"p":{{"v":{gate}}}}},
               {{"id":"RL","type":"res","pins":[[10,0],[12,0]],"p":{{"r":5000}}}},
               {{"id":"M1","type":"nmos","pins":[[14,0],[16,0],[18,0]],"p":{{"level":1,"vto":{vto},"kp":0.00011,"gamma":0.45,"phi":0.7,"lambda":0.03,"rd":15,"rs":12,"l":2e-06,"w":4e-05,"tox":2e-08,"cj":0.0003,"cjsw":3e-10,"fc":0.5,"ad":1e-10,"as":1e-10,"pb":0.75}}}},
               {{"id":"GND","type":"gnd","pins":[[4,0]]}}"#
        );
        let labels = r#"{"name":"VDD","at":[2,0]},{"name":"0","at":[4,0]},{"name":"G","at":[6,0]},{"name":"0","at":[8,0]},
                        {"name":"VDD","at":[10,0]},{"name":"D","at":[12,0]},{"name":"D","at":[14,0]},{"name":"G","at":[16,0]},
                        {"name":"0","at":[18,0]}"#;
        load_json(&parts, labels)
    }

    /// The operating-point value of `net` in a fresh engine (the whole-operating-point check of one row).
    fn op_voltage(c: &Circuit, net: &str) -> f64 {
        let mut e = crate::analysis::engine_for(c, &SimOptions::default()).unwrap_or_else(|d| panic!("{d:#?}"));
        e.op().unwrap_or_else(|d| panic!("{d:#?}"));
        let i = crate::noise::net_index(c, net).unwrap_or_else(|| panic!("no net {net}"));
        e.node_v()[i]
    }

    /// A zero-valued nonlinear parameter is differentiated one-sided *and* Richardson-extrapolated: the second load is
    /// at `2h`, not `h` again (the old `p = 0` branch called `D(h)` twice, so `2D(h) - D(2h)` was just `D(h)` and the
    /// row kept the O(h) one-sided error, 1.26e-4 on a zero-`vto` MOS). Compared with a whole-operating-point central
    /// difference of V(D) against vto at 1e-4 V.
    #[test]
    fn a_zero_valued_parameter_is_extrapolated_one_sided() {
        let c = mos_deck(0.0, 0.8);
        let r = sens(&c, "V(D)", &["M1.vto".to_string()], &SimOptions::default()).unwrap_or_else(|d| panic!("{d:#?}"));
        let m = row(&r, "M1.vto");
        assert_eq!(m.value, 0.0);
        let d = 1e-4;
        let whole = (op_voltage(&mos_deck(d, 0.8), "D") - op_voltage(&mos_deck(-d, 0.8), "D")) / (2.0 * d);
        assert!(close_rel(m.sensitivity, whole, 1e-6), "M1.vto {} vs whole-op central {whole}", m.sensitivity);
    }

    /// The unit follows the kind where a key's name means different things: a MOSFET's `l` is a length in metres, not
    /// the inductor's henry (the name-only table said "H", "2e-6 H" for a 2 um channel); `fc` is a capacitance
    /// coefficient, not a frequency; the transconductance parameters are A/V^2, not a bare number.
    #[test]
    fn units_follow_the_kind_for_colliding_keys() {
        for (kind, key, unit) in [
            ("nmos", "l", "m"),
            ("nmos", "w", "m"),
            ("nmos", "tox", "m"),
            ("nmos", "ld", "m"),
            ("nmos", "ad", "m^2"),
            ("nmos", "as", "m^2"),
            ("nmos", "cj", "F"),
            ("nmos", "pb", "V"),
            ("nmos", "phi", "V"),
            ("nmos", "fc", "1"),
            ("nmos", "kp", "A/V^2"),
            ("nmos", "beta", "A/V^2"),
            ("diode", "fc", "1"),
            ("diode", "pb", "V"),
            ("ind", "l", "H"),
            ("res", "r", "ohm"),
            ("cap", "c", "F"),
            ("vcvs", "gain", "V/V"),
            ("cccs", "gain", "A/A"),
            ("vsin", "amp", "V"),
            ("isin", "amp", "A"),
            ("vccs", "imax", "A"),
        ] {
            assert_eq!(unit_of(kind, key), unit, "{kind}.{key}");
        }
    }

    /// A non-finite output is `E_NUMERIC`, naming the output and giving a fix (a difference of two huge node voltages
    /// overflows even though each node voltage is finite).
    #[test]
    fn a_non_finite_output_is_e_numeric() {
        let c = load_json(
            r#"{"id":"V1","type":"vdc","pins":[[2,0],[4,0]],"p":{"v":1e308}},
               {"id":"V2","type":"vdc","pins":[[6,0],[8,0]],"p":{"v":-1e308}},
               {"id":"GND","type":"gnd","pins":[[4,0]]}"#,
            r#"{"name":"A","at":[2,0]},{"name":"0","at":[4,0]},{"name":"B","at":[6,0]},{"name":"0","at":[8,0]}"#,
        );
        let err = sens(&c, "V(A,B)", &[], &SimOptions::default()).err().unwrap_or_else(|| panic!("V(A,B) is inf"));
        assert_eq!(err[0].code, codes::E_NUMERIC);
        assert!(err[0].message.contains("V(A,B)"), "{}", err[0].message);
        assert!(!err[0].fix.trim().is_empty());
    }

    /// A small-signal matrix that is singular after a successful operating point is `E_SINGULAR` with the floating-net
    /// fix. The circuit holds one end of C1 on a net nothing else touches: with `gmin = 0` the DC point itself is
    /// singular, the operating point's rshunt retry (W_GMIN_SHUNT, 1 nS from every net) solves it, and the `A` the
    /// sensitivity differentiates (no rshunt) is singular again.
    #[test]
    fn a_singular_small_signal_matrix_is_e_singular() {
        let c = divider(
            r#",{"id":"C1","type":"cap","pins":[[14,0],[16,0]],"p":{"c":1e-6}}"#,
            r#",{"name":"OUT","at":[14,0]},{"name":"MCAP","at":[16,0]}"#,
        );
        let o = SimOptions { gmin: 0.0, ..SimOptions::default() };
        let err = sens(&c, "V(OUT)", &[], &o).err().unwrap_or_else(|| panic!("the small-signal matrix should be singular"));
        assert_eq!(err[0].code, codes::E_SINGULAR);
        assert!(err[0].message.contains("V(OUT)"), "{}", err[0].message);
        assert!(!err[0].fix.trim().is_empty());
    }
}
