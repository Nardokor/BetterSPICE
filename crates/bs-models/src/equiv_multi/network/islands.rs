//! Parts of a vendor network that reach no pin and no ground: `C1 #SUB #SUB2 1E-12` beside a transistor pair (NPN1Sub1). No pin sees them, and their nodes
//! have no voltage: ngspice gives them one through its gmin, the live engine rightly calls the circuit singular. The network goes without them.

use super::*;

/// Leave out the units whose nodes, control pins included, connect to no box pin and not to the circuit ground.
pub(super) fn drop_islands(net: &mut Network) {
    let total = net.npins + net.nodes + 1;
    let mut on = vec![false; total];
    on[..net.npins].fill(true);
    on[total - 1] = true;
    loop {
        let mut moved = false;
        for u in &net.units {
            if !u.pins.iter().any(|&k| on[k]) {
                continue;
            }
            for &k in &u.pins {
                moved |= !std::mem::replace(&mut on[k], true);
            }
        }
        if !moved {
            break;
        }
    }
    if on.iter().all(|x| *x) {
        return;
    }
    let keep: Vec<bool> = net.units.iter().map(|u| u.pins.iter().any(|&k| on[k])).collect();
    // the nodes that are left, numbered without gaps
    let mut at = 0;
    let number: Vec<usize> = on.iter().map(|&x| { at += x as usize; at.saturating_sub(1) }).collect();
    let mut k = keep.iter();
    net.units.retain(|_| k.next() == Some(&true));
    if net.dmodel.len() == keep.len() {
        let mut k = keep.iter();
        net.dmodel.retain(|_| k.next() == Some(&true));
    }
    for p in net.units.iter_mut().flat_map(|u| u.pins.iter_mut()) {
        *p = number[*p];
    }
    net.nodes = at - net.npins - 1;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capacitor_between_two_nodes_of_its_own_is_left_out() {
        let unit = |pins: &[usize]| NetUnit { ty: "res", variant: None, p: Map::new(), pins: pins.to_vec() };
        // pins 0 and 1, inner nodes 2 to 5, ground 6: 3 and 4 are an island
        let mut n = Network { units: vec![unit(&[0, 2]), unit(&[3, 4]), unit(&[2, 5]), unit(&[5, 6])], nodes: 4, npins: 2, dmodel: vec![None; 4], ..Default::default() };
        drop_islands(&mut n);
        assert_eq!((n.nodes, n.dmodel.len()), (2, 3));
        assert_eq!(n.units.iter().map(|u| u.pins.clone()).collect::<Vec<_>>(), [vec![0, 2], vec![2, 3], vec![3, 4]]);
        let same = n.clone();
        drop_islands(&mut n);
        assert_eq!((n.units, n.nodes), (same.units, same.nodes));
    }
}
