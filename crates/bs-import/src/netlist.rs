//! Geometric netlisting of the intermediate schematic with union-find, following KiCad's rules:
//! wire endpoints, pins, labels and junctions on the same point connect; a junction, a wire endpoint, a
//! pin or a label lying on the interior of a wire connects to it; labels join by name (local: per sheet
//! instance, global and power: everywhere), hierarchical labels join the matching sheet pin on the parent,
//! hidden power-input pins join the global net named after the pin.

use std::collections::{BTreeMap, HashMap};

use crate::ir::*;

pub struct Uf {
    p: Vec<usize>,
}
impl Uf {
    pub fn new() -> Uf {
        Uf { p: Vec::new() }
    }
    pub fn add(&mut self) -> usize {
        self.p.push(self.p.len());
        self.p.len() - 1
    }
    pub fn find(&mut self, mut x: usize) -> usize {
        while self.p[x] != x {
            self.p[x] = self.p[self.p[x]];
            x = self.p[x];
        }
        x
    }
    pub fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.p[a.max(b)] = a.min(b);
        }
    }
}

impl Default for Uf {
    fn default() -> Self {
        Uf::new()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Net {
    /// Display / label name, unique within the netlist.
    pub name: String,
    /// True when the net carries an explicit name (label, power symbol, sheet pin).
    pub named: bool,
    /// Ground net (joined to node 0 in the simulation).
    pub ground: bool,
    /// (sym index, pin index) members.
    pub pins: Vec<(usize, usize)>,
    /// All names seen on the net (priority, name).
    pub aliases: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Netlist {
    pub nets: Vec<Net>,
    /// Net of each pin: `pin_net[sym][pin]`.
    pub pin_net: Vec<Vec<usize>>,
    /// Net of every connection point (sheet, point).
    pub point_net: HashMap<(usize, Pt), usize>,
}

/// Names of the main ground, node 0 (case-insensitive).
pub fn is_ground_name(n: &str) -> bool {
    let u = n.trim().trim_start_matches('/').to_ascii_uppercase();
    matches!(u.as_str(), "GND" | "0" | "GROUND")
}

/// Names of a ground other than the main one (AGND, SGND, GND2, EARTH ...): its own ground domain, tied to node 0
/// only through the isolated ground's barrier (docs/DEVICES.md `gnd`). A circuit with no main ground name uses
/// these as its main ground.
pub fn is_other_ground_name(n: &str) -> bool {
    let u = n.trim().trim_start_matches('/').to_ascii_uppercase();
    !is_ground_name(&u) && (u.starts_with("GND") || u.ends_with("GND") || matches!(u.as_str(), "GNDREF" | "EARTH" | "PE"))
}

fn on_segment(p: Pt, a: Pt, b: Pt) -> bool {
    // strictly inside the segment (endpoints excluded)
    if p == a || p == b {
        return false;
    }
    let (px, py) = (p.0 as i128, p.1 as i128);
    let (ax, ay, bx, by) = (a.0 as i128, a.1 as i128, b.0 as i128, b.1 as i128);
    let cross = (bx - ax) * (py - ay) - (by - ay) * (px - ax);
    if cross != 0 {
        return false;
    }
    px >= ax.min(bx) && px <= ax.max(bx) && py >= ay.min(by) && py <= ay.max(by)
}

/// Net name a power symbol creates (`BS.PowerNet` set by the reader, else the value, else the pin name).
pub fn power_net_name(s: &Sym) -> String {
    if let Some(n) = s.fields.get("BS.PowerNet") {
        return n.clone();
    }
    if !s.value.trim().is_empty() {
        s.value.clone()
    } else {
        s.pins.first().map(|p| p.name.clone()).unwrap_or_default()
    }
}

/// Byte index of the `{` that pairs with the `}` ending `n`, if `n` ends with `}`.
fn group_open(n: &str) -> Option<usize> {
    if !n.ends_with('}') {
        return None;
    }
    let mut depth = 0i32;
    for (i, c) in n.char_indices().rev() {
        match c {
            '}' => depth += 1,
            '{' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// KiCad bus names: `D[0..7]` -> D0..D7, `USB{DP DM}` -> USB.DP, USB.DM, `{SDA SCL}` -> SDA, SCL
/// (groups may contain vectors). `None` for a plain net name.
pub fn expand_bus(name: &str) -> Option<Vec<String>> {
    expand_bus_with(name, &BTreeMap::new())
}

/// [`expand_bus`] with bus aliases (an alias name used alone or inside a group expands to its members).
pub fn expand_bus_with(name: &str, aliases: &BTreeMap<String, Vec<String>>) -> Option<Vec<String>> {
    let n = name.trim();
    if let Some(ms) = aliases.get(n) {
        let mut out = Vec::new();
        for m in ms {
            out.extend(expand_bus_with(m, aliases).unwrap_or_else(|| vec![m.clone()]));
        }
        return Some(out);
    }
    // the member list is the `{...}` that closes the name; earlier braces are text markup kept in the prefix
    // (`PCIe_{C5x4}{PCIe}` is the group `PCIe_{C5x4}` with the members of alias PCIe)
    if let Some(i) = group_open(n) {
        if !n[..i].ends_with('~') && !n[..i].ends_with('_') && !n[..i].ends_with('^') {
            let prefix = &n[..i];
            let inner = &n[i + 1..n.len() - 1];
            let mut out = Vec::new();
            for part in inner.split_whitespace() {
                let ms = expand_bus_with(part, aliases).unwrap_or_else(|| vec![part.to_string()]);
                for m in ms {
                    out.push(if prefix.is_empty() { m } else { format!("{prefix}.{m}") });
                }
            }
            return if out.is_empty() { None } else { Some(out) };
        }
    }
    let (Some(a), true) = (n.find('['), n.ends_with(']')) else { return None };
    let prefix = &n[..a];
    let range = &n[a + 1..n.len() - 1];
    let (x, y) = range.split_once("..")?;
    let (x, y): (i64, i64) = (x.trim().parse().ok()?, y.trim().parse().ok()?);
    // checked: the ends of i64 overflow `x - y` (and `abs(i64::MIN)`), and a wrapped small difference would let the
    // range below run 2^64 times. A range outside the limit is not a bus range: the name stays a plain label.
    if x.checked_sub(y).and_then(i64::checked_abs).is_none_or(|d| d > 4096) {
        return None;
    }
    let v: Vec<String> = if x <= y { (x..=y).map(|k| format!("{prefix}{k}")).collect() } else { (y..=x).rev().map(|k| format!("{prefix}{k}")).collect() };
    Some(v)
}

pub fn build(ir: &Ir) -> Netlist {
    let ci = ir.format.starts_with("easyeda");
    let mut uf = Uf::new();
    let mut pt_id: HashMap<(usize, Pt), usize> = HashMap::new();
    fn id(pt_id: &mut HashMap<(usize, Pt), usize>, uf: &mut Uf, k: (usize, Pt)) -> usize {
        *pt_id.entry(k).or_insert_with(|| uf.add())
    }

    // wires: endpoints join
    for w in &ir.wires {
        let a = id(&mut pt_id, &mut uf, (w.sheet, w.a));
        let b = id(&mut pt_id, &mut uf, (w.sheet, w.b));
        uf.union(a, b);
    }
    // segment index per sheet: horizontal by y, vertical by x, others in a list
    let mut hz: HashMap<(usize, i64), Vec<usize>> = HashMap::new();
    let mut vt: HashMap<(usize, i64), Vec<usize>> = HashMap::new();
    let mut diag: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, w) in ir.wires.iter().enumerate() {
        if w.a.1 == w.b.1 {
            hz.entry((w.sheet, w.a.1)).or_default().push(i);
        } else if w.a.0 == w.b.0 {
            vt.entry((w.sheet, w.a.0)).or_default().push(i);
        } else {
            diag.entry(w.sheet).or_default().push(i);
        }
    }
    let attach = |uf: &mut Uf, pid: usize, sheet: usize, p: Pt, pt_id: &HashMap<(usize, Pt), usize>| {
        let mut hits: Vec<usize> = Vec::new();
        if let Some(v) = hz.get(&(sheet, p.1)) {
            hits.extend(v.iter().copied().filter(|&i| on_segment(p, ir.wires[i].a, ir.wires[i].b)));
        }
        if let Some(v) = vt.get(&(sheet, p.0)) {
            hits.extend(v.iter().copied().filter(|&i| on_segment(p, ir.wires[i].a, ir.wires[i].b)));
        }
        if let Some(v) = diag.get(&sheet) {
            hits.extend(v.iter().copied().filter(|&i| on_segment(p, ir.wires[i].a, ir.wires[i].b)));
        }
        for i in hits {
            let a = pt_id[&(sheet, ir.wires[i].a)];
            uf.union(pid, a);
        }
    };
    // connection points that attach to wire interiors
    let mut cps: Vec<(usize, Pt)> = Vec::new();
    for w in &ir.wires {
        cps.push((w.sheet, w.a));
        cps.push((w.sheet, w.b));
    }
    for &(s, p) in &ir.junctions {
        cps.push((s, p));
    }
    for l in &ir.labels {
        cps.push((l.sheet, l.at));
    }
    for s in &ir.syms {
        for p in &s.pins {
            cps.push((s.sheet, p.at));
        }
    }
    for &(s, p) in &cps {
        id(&mut pt_id, &mut uf, (s, p));
    }
    for &(s, p) in &cps {
        let pid = pt_id[&(s, p)];
        attach(&mut uf, pid, s, p, &pt_id);
    }

    // name keys
    let mut keys: HashMap<String, usize> = HashMap::new();
    // EasyEDA net names are case-insensitive
    let mut key = |uf: &mut Uf, k: String| -> usize {
        let k = if ci { k.to_lowercase() } else { k };
        *keys.entry(k).or_insert_with(|| uf.add())
    };
    // which point ids carry which names (priority, display)
    let mut names: Vec<(usize, u8, String)> = Vec::new();
    for l in &ir.labels {
        let pid = pt_id[&(l.sheet, l.at)];
        match &l.kind {
            LabelKind::Hier | LabelKind::Local if expand_bus_with(&l.name, &ir.bus_aliases).is_some() => continue,
            LabelKind::Local => {
                let k = key(&mut uf, format!("L|{}|{}", l.sheet, l.name));
                uf.union(pid, k);
                let disp = if ir.sheets[l.sheet].parent.is_none() { l.name.clone() } else { format!("{}{}", ir.sheets[l.sheet].path, l.name) };
                names.push((pid, 3, disp));
            }
            LabelKind::Global => {
                if expand_bus_with(&l.name, &ir.bus_aliases).is_some() {
                    continue;
                }
                let k = key(&mut uf, format!("G|{}", l.name));
                uf.union(pid, k);
                names.push((pid, 1, l.name.clone()));
            }
            LabelKind::Hier => {
                let k = key(&mut uf, format!("L|{}|{}", l.sheet, l.name));
                if ir.sheets[l.sheet].parent.is_none() {
                    // a hierarchical label on the root sheet has no parent pin: KiCad treats it as global
                    let g = key(&mut uf, format!("G|{}", l.name));
                    uf.union(k, g);
                }
                uf.union(pid, k);
                let disp = format!("{}{}", ir.sheets[l.sheet].path, l.name);
                names.push((pid, 4, disp));
            }
            LabelKind::SheetPin { child } => {
                if expand_bus_with(&l.name, &ir.bus_aliases).is_some() {
                    continue;
                }
                let k = key(&mut uf, format!("L|{}|{}", child, l.name));
                uf.union(pid, k);
                let disp = if ir.sheets[l.sheet].parent.is_none() { l.name.clone() } else { format!("{}{}", ir.sheets[l.sheet].path, l.name) };
                names.push((pid, 3, disp));
            }
        }
    }
    bus_links(ir, &mut uf, &mut key);
    // EasyEDA "short" symbols join their nets (the board treats them as one net)
    for s in ir.syms.iter().filter(|s| s.fields.contains_key("BS.Short")) {
        let first = s.pins.first().map(|p| pt_id[&(s.sheet, p.at)]);
        if let Some(f0) = first {
            for p in &s.pins[1..] {
                uf.union(f0, pt_id[&(s.sheet, p.at)]);
            }
        }
    }
    for s in &ir.syms {
        if let Some(pk) = &s.power {
            let nm = power_net_name(s);
            for p in s.pins.iter().filter(|p| p.etype == "power_in") {
                let pid = pt_id[&(s.sheet, p.at)];
                let k = match pk {
                    PowerKind::Global => key(&mut uf, format!("G|{nm}")),
                    PowerKind::Local => key(&mut uf, format!("L|{}|{nm}", s.sheet)),
                };
                uf.union(pid, k);
                names.push((pid, 0, nm.clone()));
            }
        } else {
            for p in &s.pins {
                if p.hidden && p.etype == "power_in" && !p.name.trim().is_empty() && p.name != "~" {
                    let pid = pt_id[&(s.sheet, p.at)];
                    let k = key(&mut uf, format!("G|{}", p.name));
                    uf.union(pid, k);
                    names.push((pid, 2, p.name.clone()));
                }
            }
        }
    }
    // KiCad: a local label joins the global power net of the same name when that power symbol is on the same
    // sheet (kicad-cli 10 joins them; a power symbol of that name on another sheet does not)
    if ir.format == "kicad" {
        let mut on_sheet: std::collections::HashSet<(usize, String)> = std::collections::HashSet::new();
        for s in ir.syms.iter().filter(|s| matches!(s.power, Some(PowerKind::Global))) {
            on_sheet.insert((s.sheet, power_net_name(s)));
        }
        for l in ir.labels.iter().filter(|l| matches!(l.kind, LabelKind::Local)) {
            if on_sheet.contains(&(l.sheet, l.name.clone())) {
                let pid = pt_id[&(l.sheet, l.at)];
                let k = key(&mut uf, format!("G|{}", l.name));
                uf.union(pid, k);
            }
        }
    }
    // explicit wire nets (EasyEDA V3)
    for w in &ir.wires {
        if let Some(n) = &w.net {
            if !n.is_empty() {
                let pid = pt_id[&(w.sheet, w.a)];
                let k = key(&mut uf, format!("G|{n}"));
                uf.union(pid, k);
                names.push((pid, 1, n.clone()));
            }
        }
    }

    // assign net ids: every root that has a pin, a wire or a name
    let mut root_net: BTreeMap<usize, usize> = BTreeMap::new();
    let mut nl = Netlist::default();
    let mut new_net = |root: usize, nets: &mut Vec<Net>| -> usize {
        *root_net.entry(root).or_insert_with(|| {
            nets.push(Net::default());
            nets.len() - 1
        })
    };
    for (si, s) in ir.syms.iter().enumerate() {
        let mut v = Vec::new();
        for (pi, p) in s.pins.iter().enumerate() {
            let r = uf.find(pt_id[&(s.sheet, p.at)]);
            let n = new_net(r, &mut nl.nets);
            nl.nets[n].pins.push((si, pi));
            v.push(n);
        }
        nl.pin_net.push(v);
    }
    let all_pts: Vec<((usize, Pt), usize)> = pt_id.iter().map(|(k, v)| (*k, *v)).collect();
    for (k, pid) in all_pts {
        let r = uf.find(pid);
        let n = new_net(r, &mut nl.nets);
        nl.point_net.insert(k, n);
    }
    // names
    let rev: HashMap<usize, (usize, Pt)> = pt_id.iter().map(|(k, v)| (*v, *k)).collect();
    let mut best: HashMap<usize, (u8, String)> = HashMap::new();
    for (pid, prio, nm) in names {
        let n = nl.point_net[&rev[&pid]];
        nl.nets[n].aliases.push(nm.clone());
        let e = best.entry(n).or_insert((u8::MAX, String::new()));
        if prio < e.0 || (prio == e.0 && nm < e.1) {
            *e = (prio, nm);
        }
    }
    let mut used: HashMap<String, usize> = HashMap::new();
    for i in 0..nl.nets.len() {
        let (named, base) = match best.get(&i) {
            Some((_, n)) => (true, clean_name(n)),
            None => (false, String::new()),
        };
        let base = if base.is_empty() { format!("N{}", i + 1) } else { base };
        let mut nm = base.clone();
        let mut k = 2;
        while used.contains_key(&nm) {
            nm = format!("{base}_{k}");
            k += 1;
        }
        used.insert(nm.clone(), i);
        nl.nets[i].ground = nl.nets[i].aliases.iter().any(|a| is_ground_name(a));
        nl.nets[i].name = nm;
        nl.nets[i].named = named;
        nl.nets[i].aliases.sort();
        nl.nets[i].aliases.dedup();
    }
    // no main ground name anywhere: the other ground names are the main ground (a drawing with only AGND)
    if !nl.nets.iter().any(|n| n.ground) {
        for n in nl.nets.iter_mut() {
            n.ground = n.aliases.iter().any(|a| is_other_ground_name(a));
        }
    }
    nl
}

/// Resolve buses: every bus-named label, sheet pin and hierarchical label touching the same bus (or sitting
/// alone) contributes member names; members are joined by index with the bus's driver label (a local or
/// global bus label on the bus wire, else the hierarchical label, else the sheet pin).
fn bus_links(ir: &Ir, uf: &mut Uf, key: &mut dyn FnMut(&mut Uf, String) -> usize) {
    // union-find over bus segments
    let mut bu = Uf::new();
    let mut pid: HashMap<(usize, Pt), usize> = HashMap::new();
    let mut seg_of: Vec<usize> = Vec::new();
    for &(s, a, b) in &ir.buses {
        let ia = *pid.entry((s, a)).or_insert_with(|| bu.add());
        let ib = *pid.entry((s, b)).or_insert_with(|| bu.add());
        bu.union(ia, ib);
        seg_of.push(ia);
    }
    // segments touching each other's interior
    for (i, &(s, a, b)) in ir.buses.iter().enumerate() {
        for (j, &(s2, c, d)) in ir.buses.iter().enumerate() {
            if i != j && s == s2 && (on_segment(c, a, b) || on_segment(d, a, b)) {
                bu.union(seg_of[i], seg_of[j]);
            }
        }
    }
    let find_bus = |bu: &mut Uf, sheet: usize, p: Pt| -> Option<usize> {
        if let Some(&i) = pid.get(&(sheet, p)) {
            return Some(bu.find(i));
        }
        for (i, &(s, a, b)) in ir.buses.iter().enumerate() {
            if s == sheet && on_segment(p, a, b) {
                return Some(bu.find(seg_of[i]));
            }
        }
        None
    };
    let local_names: std::collections::HashSet<(usize, String)> =
        ir.labels.iter().filter(|l| matches!(l.kind, LabelKind::Local | LabelKind::Hier)).map(|l| (l.sheet, l.name.clone())).collect();
    // groups: bus id (or a unique id per lone label)
    let mut groups: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    let mut lone = 1usize << 30;
    for (li, l) in ir.labels.iter().enumerate() {
        if expand_bus_with(&l.name, &ir.bus_aliases).is_none() {
            continue;
        }
        let g = match find_bus(&mut bu, l.sheet, l.at) {
            Some(b) => (l.sheet, b),
            None => {
                lone += 1;
                (l.sheet, lone)
            }
        };
        groups.entry(g).or_default().push(li);
    }
    for (gk, ls) in groups {
        let rank = |k: &LabelKind| match k {
            LabelKind::Local | LabelKind::Global => 0,
            LabelKind::Hier => 1,
            LabelKind::SheetPin { .. } => 2,
        };
        // same priority: the alphabetically first name drives (KiCad's tie-break)
        let drv = *ls.iter().min_by_key(|&&i| (rank(&ir.labels[i].kind), ir.labels[i].name.clone(), i)).unwrap();
        let dl = &ir.labels[drv];
        let dm = expand_bus_with(&dl.name, &ir.bus_aliases).unwrap_or_default();
        // driver member key in this sheet
        // a bus driven only by sheet pins has no names of its own on this sheet: members get bus-private keys,
        // joined to same-named local labels on the sheet when such labels exist
        let lone_group = gk.1 > (1usize << 30);
        let pin_driven = !lone_group && matches!(dl.kind, LabelKind::SheetPin { .. });
        let dkey = |m: &str| if pin_driven { format!("B|{}|{}|{}", gk.0, gk.1, m) } else { format!("L|{}|{}", dl.sheet, m) };
        for &i in &ls {
            let l = &ir.labels[i];
            let ms = expand_bus_with(&l.name, &ir.bus_aliases).unwrap_or_default();
            let by_index = ms.len() == dm.len();
            for (k, m) in ms.iter().enumerate() {
                let target = if by_index { dm[k].clone() } else if dm.contains(m) { m.clone() } else { continue };
                let a = key(uf, dkey(&target));
                let other = match &l.kind {
                    LabelKind::Local | LabelKind::Hier => format!("L|{}|{}", l.sheet, m),
                    LabelKind::Global => format!("G|{m}"),
                    LabelKind::SheetPin { child } => format!("L|{child}|{m}"),
                };
                let b = key(uf, other);
                uf.union(a, b);
                if pin_driven && matches!(l.kind, LabelKind::SheetPin { .. }) && local_names.contains(&(l.sheet, m.clone())) {
                    let c = key(uf, format!("L|{}|{}", l.sheet, m));
                    uf.union(a, c);
                }
                if matches!(l.kind, LabelKind::Global) {
                    let c = key(uf, format!("G|{target}"));
                    uf.union(a, c);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_gnd_ground_and_0_are_the_main_ground() {
        for n in ["GND", "gnd", "/GND", "0", "Ground"] {
            assert!(is_ground_name(n), "{n}");
            assert!(!is_other_ground_name(n), "{n}");
        }
        for n in ["SGND", "PGND", "AGND", "DGND", "GND2", "CGND", "GNDA", "Earth", "PE"] {
            assert!(!is_ground_name(n), "{n}");
            assert!(is_other_ground_name(n), "{n}");
        }
        for n in ["+5V", "VCC", "VSS", "SIGNAL"] {
            assert!(!is_ground_name(n) && !is_other_ground_name(n), "{n}");
        }
    }
}
