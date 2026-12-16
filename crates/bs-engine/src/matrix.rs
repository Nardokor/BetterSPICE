//! MNA matrix pattern and LU solvers.
//!
//! Devices get *handles* into a flat value array during setup (index 0 is a
//! trash slot used for every ground row/column, so stamping is branchless).
//! The solver keeps the pattern: the sparse LU orders pivots once
//! (Markowitz with a threshold, on the first numeric values) and computes the
//! fill pattern; every later factorization reuses ordering and pattern and
//! only re-orders when the factorization's growth (multipliers, or stored
//! upper entries against the assembled scale) has become far larger than the
//! growth of the factorization the order was chosen on.

use std::collections::HashMap;

use crate::num::Scalar;

/// Builds the sparsity pattern. Rows/cols are unknown indices 1..=n; 0 = ground.
#[derive(Default, Clone)]
pub struct Pattern {
    map: HashMap<(usize, usize), usize>,
    /// (row, col) of each handle, 1-based; handle 0 = trash.
    pub pos: Vec<(usize, usize)>,
}

impl Pattern {
    pub fn new() -> Pattern {
        Pattern { map: HashMap::new(), pos: vec![(0, 0)] }
    }
    /// Handle for entry (r, c). Ground rows/cols map to the trash slot.
    pub fn entry(&mut self, r: usize, c: usize) -> usize {
        if r == 0 || c == 0 {
            return 0;
        }
        if let Some(&h) = self.map.get(&(r, c)) {
            return h;
        }
        let h = self.pos.len();
        self.pos.push((r, c));
        self.map.insert((r, c), h);
        h
    }
    pub fn len(&self) -> usize {
        self.pos.len()
    }
    pub fn is_empty(&self) -> bool {
        self.pos.len() <= 1
    }
}

/// Factorization failure: the pivot for unknown `col` (1-based) vanished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Singular {
    pub col: usize,
}

/// LU solver for a fixed pattern.
pub enum Lu<T: Scalar> {
    Dense(DenseLu<T>),
    Sparse(SparseLu<T>),
}

/// Size at which the sparse solver takes over. MNA rows hold a handful of entries, so the sparse LU
/// wins from a few unknowns on: at 40 the dense one cost 10.6 us per factor + solve on a 37-unknown
/// circuit (sparse 0.9 us) and 0.63 us on 8 unknowns (sparse 0.2 us).
pub const SPARSE_MIN: usize = 3;

/// Growth above which a factorization re-orders, when it is also 100x the growth of the factorization the order
/// was chosen on. Growth is `max(max |l|, max |U| / amax)`: the largest multiplier |l| (dimensionless) and the
/// largest stored |U| entry over the largest assembled entry `amax`. The multipliers alone miss cancellation in the
/// upper entries; the upper entries alone would divide the multipliers by the assembled scale and hide a large
/// multiplier when a large conductance (a closed switch, a 1e9 source) is in the matrix.
pub const MAX_GROWTH: f64 = 1e5;

/// A pivot below this fraction of the magnitudes that formed it is the round-off of a cancelled row (an exact
/// zero in exact arithmetic), not a value. Round-off is a few units of 2^-53 of them, so 2 eps: a real pivot may
/// sit just above it (1 uohm in series with 4990 ohm and 1 Gohm to ground: 1e-15, which 1e-14 called singular).
pub const CANCEL_TOL: f64 = 2.0 * f64::EPSILON;

impl<T: Scalar> Lu<T> {
    pub fn new(n: usize, pat: &Pattern) -> Lu<T> {
        if n < SPARSE_MIN {
            Lu::Dense(DenseLu::new(n, pat))
        } else {
            Lu::Sparse(SparseLu::new(n, pat))
        }
    }
    pub fn new_sparse(n: usize, pat: &Pattern) -> Lu<T> {
        Lu::Sparse(SparseLu::new(n, pat))
    }
    pub fn new_dense(n: usize, pat: &Pattern) -> Lu<T> {
        Lu::Dense(DenseLu::new(n, pat))
    }
    /// Factor the matrix given by `vals` (indexed by handle).
    pub fn factor(&mut self, vals: &[T]) -> Result<(), Singular> {
        match self {
            Lu::Dense(d) => d.factor(vals),
            Lu::Sparse(s) => s.factor(vals),
        }
    }
    /// Solve in place: `b[1..=n]` holds the rhs on entry and x on exit; b[0] = 0.
    pub fn solve(&mut self, b: &mut [T]) {
        match self {
            Lu::Dense(d) => d.solve(b),
            Lu::Sparse(s) => s.solve(b),
        }
        b[0] = T::zero();
    }
    pub fn n(&self) -> usize {
        match self {
            Lu::Dense(d) => d.n,
            Lu::Sparse(s) => s.n,
        }
    }
    /// Stored LU entries including fill (sparse), n^2 (dense).
    pub fn lu_nnz(&self) -> usize {
        match self {
            Lu::Dense(d) => d.n * d.n,
            Lu::Sparse(s) => s.cols.len(),
        }
    }
    /// Number of re-orderings done so far (sparse only).
    pub fn reorders(&self) -> u32 {
        match self {
            Lu::Dense(_) => 0,
            Lu::Sparse(s) => s.reorders,
        }
    }
}

/// Dense LU with partial pivoting (small circuits).
pub struct DenseLu<T: Scalar> {
    n: usize,
    a: Vec<T>,
    perm: Vec<usize>,
    didx: Vec<usize>,
    work: Vec<T>,
    /// per entry: |assembled value| + sum of |l u| subtracted from it: the singularity reference
    mag: Vec<f64>,
}

impl<T: Scalar> DenseLu<T> {
    fn new(n: usize, pat: &Pattern) -> DenseLu<T> {
        let didx = pat
            .pos
            .iter()
            .map(|&(r, c)| if r == 0 || c == 0 { usize::MAX } else { (r - 1) * n + (c - 1) })
            .collect();
        DenseLu { n, a: vec![T::zero(); n * n], perm: (0..n).collect(), didx, work: vec![T::zero(); n], mag: vec![0.0; n * n] }
    }
    fn factor(&mut self, vals: &[T]) -> Result<(), Singular> {
        let n = self.n;
        let a = &mut self.a;
        for x in a.iter_mut() {
            *x = T::zero();
        }
        for (h, &d) in self.didx.iter().enumerate().skip(1) {
            a[d] += vals[h];
        }
        for (i, p) in self.perm.iter_mut().enumerate() {
            *p = i;
        }
        // singularity test (CANCEL_TOL): measured against what was subtracted, not against the row's
        // largest entry: a gain row [1, -1, -1e14] has a true pivot 1
        let mag = &mut self.mag;
        for (m, v) in mag.iter_mut().zip(a.iter()) {
            *m = v.mag();
        }
        for k in 0..n {
            let mut piv = k;
            let mut max = a[k * n + k].mag();
            for r in k + 1..n {
                let v = a[r * n + k].mag();
                if v > max {
                    max = v;
                    piv = r;
                }
            }
            if max == 0.0 || !max.is_finite() || max < CANCEL_TOL * mag[piv * n + k] {
                return Err(Singular { col: k + 1 });
            }
            if piv != k {
                for c in 0..n {
                    a.swap(k * n + c, piv * n + c);
                    mag.swap(k * n + c, piv * n + c);
                }
                self.perm.swap(k, piv);
            }
            let d = a[k * n + k];
            for r in k + 1..n {
                let f = a[r * n + k];
                if f != T::zero() {
                    let f = f / d;
                    a[r * n + k] = f;
                    let fm = f.mag();
                    for c in k + 1..n {
                        let u = a[k * n + c];
                        a[r * n + c] -= f * u;
                        mag[r * n + c] += fm * u.mag();
                    }
                }
            }
        }
        Ok(())
    }
    fn solve(&mut self, b: &mut [T]) {
        let n = self.n;
        let a = &self.a;
        let w = &mut self.work;
        for i in 0..n {
            w[i] = b[self.perm[i] + 1];
        }
        for i in 0..n {
            let mut s = w[i];
            for k in 0..i {
                s -= a[i * n + k] * w[k];
            }
            w[i] = s;
        }
        for i in (0..n).rev() {
            let mut s = w[i];
            for k in i + 1..n {
                s -= a[i * n + k] * w[k];
            }
            w[i] = s / a[i * n + i];
        }
        b[1..=n].copy_from_slice(&w[..n]);
    }
}

/// Sparse LU with static pivoting, Markowitz ordering and pattern reuse.
pub struct SparseLu<T: Scalar> {
    n: usize,
    /// Input entries (row, col), 0-based, per handle (usize::MAX for trash).
    inp: Vec<(usize, usize)>,
    ordered: bool,
    /// step -> original row / col (0-based)
    rperm: Vec<usize>,
    cperm: Vec<usize>,
    rowptr: Vec<usize>,
    cols: Vec<usize>,
    diag: Vec<usize>,
    lu: Vec<T>,
    /// handle -> index into lu
    scat: Vec<usize>,
    /// per stored entry of the L part (row i, column k < i): index of U entry (k, i), usize::MAX
    /// when (k, i) is not stored (the singularity reference without a search per update)
    ut: Vec<usize>,
    /// The row updates of `numeric` as index lists: for every stored L entry (row i, column k), in storage order, and
    /// every U entry (k, j > k) of row k, in storage order, the offset of (i, j) inside row i (the fill pattern holds
    /// it). The factor then works on the stored row itself, with no dense work row to fill, copy back and clear.
    upd: Vec<u32>,
    work: Vec<T>,
    pub reorders: u32,
    /// growth of the first factorization after the last ordering (the reference the later ones are compared with)
    growth0: f64,
}

/// Largest system whose pivot selection runs on dense arrays (n x n bools and values: 96 x 96 stays in cache).
const DENSE_PICK_MAX: usize = 96;

/// One row-length bucket of the flat pick's queue: bit `r` set when row `r` has this length, and a summary
/// bit per 64-word block of `words` so the next row is found without scanning empty stretches.
struct LengthBucket {
    words: Vec<u64>,
    summary: Vec<u64>,
    count: usize,
}

impl LengthBucket {
    fn new(words: usize) -> LengthBucket {
        LengthBucket { words: vec![0; words], summary: vec![0; (words + 63) / 64], count: 0 }
    }
    fn set(&mut self, r: usize) {
        self.words[r >> 6] |= 1u64 << (r & 63);
        self.summary[(r >> 6) >> 6] |= 1u64 << ((r >> 6) & 63);
        self.count += 1;
    }
    fn clear(&mut self, r: usize) {
        self.words[r >> 6] &= !(1u64 << (r & 63));
        if self.words[r >> 6] == 0 {
            self.summary[(r >> 6) >> 6] &= !(1u64 << ((r >> 6) & 63));
        }
        self.count -= 1;
    }
}

/// The row-length queue of the flat pick: rows in `(length, row)` order - the order of the
/// `BTreeSet<(length, row)>` it replaces - as one bitset bucket per row length. A summary word per 64 words and
/// a cursor at the smallest non-empty length keep the pivot search from scanning a whole bitset per step (a
/// plain bitset per length made the no-fill chain three times slower than the tree queue). A bucket is
/// allocated when a row first takes that length; memory is `(max row length reached + 1) * n / 8` bytes, 160 KB
/// on the 4097-row mesh and 726 KB on the 10001-row one, and grows with a dense row as `length * n / 8`.
struct LengthQueue {
    n: usize,
    words: usize,
    buckets: Vec<LengthBucket>,
    min_len: usize,
}

impl LengthQueue {
    fn new(n: usize) -> LengthQueue {
        let words = (n + 63) / 64;
        LengthQueue { n, words, buckets: vec![LengthBucket::new(words)], min_len: usize::MAX }
    }
    fn ensure(&mut self, len: usize) {
        while self.buckets.len() <= len {
            self.buckets.push(LengthBucket::new(self.words));
        }
    }
    fn insert(&mut self, len: usize, r: usize) {
        self.ensure(len);
        self.buckets[len].set(r);
        if len < self.min_len {
            self.min_len = len;
        }
    }
    fn remove(&mut self, len: usize, r: usize) {
        self.ensure(len);
        self.buckets[len].clear(r);
        if len == self.min_len && self.buckets[len].count == 0 {
            while self.min_len < self.buckets.len() && self.buckets[self.min_len].count == 0 {
                self.min_len += 1;
            }
        }
    }
    fn iter(&self) -> LengthQueueIter<'_> {
        LengthQueueIter { queue: self, len: self.min_len, word: 0, cur: 0, first: true }
    }
}

struct LengthQueueIter<'a> {
    queue: &'a LengthQueue,
    len: usize,
    word: usize,
    cur: u64,
    first: bool,
}

impl Iterator for LengthQueueIter<'_> {
    type Item = usize;
    fn next(&mut self) -> Option<usize> {
        loop {
            if self.cur != 0 {
                let b = self.cur.trailing_zeros() as usize;
                self.cur &= self.cur - 1;
                let r = self.word * 64 + b;
                if r < self.queue.n {
                    return Some(r);
                }
                continue;
            }
            if self.len >= self.queue.buckets.len() || self.len == usize::MAX {
                return None;
            }
            if self.first {
                self.first = false;
            } else {
                self.word += 1;
            }
            if self.word >= self.queue.words {
                self.len += 1;
                self.word = 0;
                self.first = true;
                continue;
            }
            let bucket = &self.queue.buckets[self.len];
            let mut sw = self.word >> 6;
            let mut mask = bucket.summary[sw] & (!0u64 << (self.word & 63));
            let mut empty_bucket = false;
            while mask == 0 {
                sw += 1;
                if sw >= bucket.summary.len() {
                    empty_bucket = true;
                    break;
                }
                mask = bucket.summary[sw];
            }
            if empty_bucket {
                self.len += 1;
                self.word = 0;
                self.first = true;
                continue;
            }
            self.word = sw * 64 + mask.trailing_zeros() as usize;
            self.cur = bucket.words[self.word];
        }
    }
}

/// Largest `|value|` in column `c` of the flat pick. Every row of a column set holds the column, so the value
/// is a binary search in the row; the reference reads it from the row's map.
fn flat_column_max<T: Scalar>(row_cols: &[Vec<u32>], row_vals: &[Vec<T>], colset: &[Vec<u32>], c: usize) -> f64 {
    let mut m = 0.0f64;
    for &r in &colset[c] {
        let ru = r as usize;
        let i = row_cols[ru].binary_search(&(c as u32)).expect("column set row holds the column");
        m = m.max(row_vals[ru][i].mag());
    }
    m
}

/// Markowitz pivot selection on flat sorted arrays (large n): the same rule, the same candidates and the same
/// tie-break as the tree pick this replaces - cost `(row_len-1)*(col_len-1)`, only entries with
/// `|a|/colmax >= 1e-3`, at most 4 offering rows examined, ties by larger relative pivot, rows visited
/// sparsest first as `(row_len, row)`. Rows are sorted column arrays with parallel values, column sets are
/// sorted row arrays; the pivot row is merged into each row of the pivot column as a two-way merge (the same
/// `old - f*v` and `0 - f*v` expressions, one entry at a time, so the values stay bit-identical), and the
/// length queue is [`LengthQueue`]. Pivot-row and merge buffers are swapped and reused, no per-step
/// allocation. Columns are `u32`: the engine's matrices are far below 2^32 unknowns.
fn pick_flat<T: Scalar>(n: usize, inp: &[(usize, usize)], vals: &[T]) -> Result<(Vec<usize>, Vec<usize>), Singular> {
    debug_assert!(n <= u32::MAX as usize, "the flat pick indexes rows and columns with u32");
    // rows as (column, value) pairs, sorted; every (row, column) exists once, so the sum is `0 + value`
    let mut pairs: Vec<Vec<(u32, T)>> = vec![Vec::new(); n];
    for (h, &(r, c)) in inp.iter().enumerate() {
        if r == usize::MAX {
            continue;
        }
        let mut v = T::zero();
        v += vals[h];
        pairs[r].push((c as u32, v));
    }
    let mut row_cols: Vec<Vec<u32>> = Vec::with_capacity(n);
    let mut row_vals: Vec<Vec<T>> = Vec::with_capacity(n);
    for mut row in pairs {
        row.sort_unstable_by_key(|e| e.0);
        let mut cols = Vec::with_capacity(row.len());
        let mut vs = Vec::with_capacity(row.len());
        for (c, v) in row {
            cols.push(c);
            vs.push(v);
        }
        row_cols.push(cols);
        row_vals.push(vs);
    }
    let mut colset: Vec<Vec<u32>> = vec![Vec::new(); n];
    for (r, cols) in row_cols.iter().enumerate() {
        for &c in cols {
            colset[c as usize].push(r as u32);
        }
    }
    let mut col_done = vec![false; n];
    let mut colmax: Vec<f64> = (0..n).map(|c| flat_column_max(&row_cols, &row_vals, &colset, c)).collect();
    let mut by_len = LengthQueue::new(n);
    for (r, cols) in row_cols.iter().enumerate() {
        by_len.insert(cols.len(), r);
    }
    let mut rperm = Vec::with_capacity(n);
    let mut cperm = Vec::with_capacity(n);
    // reused buffers: the pivot row, the merge output swapped into each updated row, the new columns of a merge
    let mut prow_cols: Vec<u32> = Vec::new();
    let mut prow_vals: Vec<T> = Vec::new();
    let mut merged_cols: Vec<u32> = Vec::new();
    let mut merged_vals: Vec<T> = Vec::new();
    let mut new_cols: Vec<u32> = Vec::new();
    // rows examined (that offered a usable pivot) before the best candidate is taken
    const SEARCH_ROWS: usize = 4;
    for _step in 0..n {
        let mut best: Option<(usize, usize)> = None;
        let mut best_cost = usize::MAX;
        let mut best_rel = 0.0f64;
        let mut seen = 0;
        for r in by_len.iter() {
            if best.is_some() && (seen >= SEARCH_ROWS || best_cost == 0) {
                break;
            }
            let rc = row_cols[r].len().saturating_sub(1);
            let mut offered = false;
            for i in 0..row_cols[r].len() {
                let c = row_cols[r][i] as usize;
                let m = row_vals[r][i].mag();
                if m == 0.0 || colmax[c] == 0.0 {
                    continue;
                }
                let rel = m / colmax[c];
                if rel < 1e-3 {
                    continue;
                }
                offered = true;
                let cost = rc * (colset[c].len() - 1);
                if cost < best_cost || (cost == best_cost && rel > best_rel) {
                    best_cost = cost;
                    best_rel = rel;
                    best = Some((r, c));
                    if cost == 0 && rel >= 0.999 {
                        break;
                    }
                }
            }
            if offered {
                seen += 1;
            }
        }
        let Some((pr, pc)) = best else {
            let c = (0..n).find(|&c| !col_done[c]).unwrap_or(0);
            return Err(Singular { col: c + 1 });
        };
        let (pr32, pc32) = (pr as u32, pc as u32);
        // take the pivot row out: its storage becomes the next step's buffer (the tree pick clears the row)
        by_len.remove(row_cols[pr].len(), pr);
        std::mem::swap(&mut prow_cols, &mut row_cols[pr]);
        std::mem::swap(&mut prow_vals, &mut row_vals[pr]);
        row_cols[pr].clear();
        row_vals[pr].clear();
        let piv = prow_vals[prow_cols.binary_search(&pc32).expect("the pivot column is in the pivot row")];
        let mut others = std::mem::take(&mut colset[pc]);
        others.retain(|&r| r != pr32);
        for &orow in &others {
            let r = orow as usize;
            let r_old_len = row_cols[r].len();
            let f = match row_cols[r].binary_search(&pc32) {
                Ok(i) => row_vals[r][i] / piv,
                Err(_) => T::zero() / piv,
            };
            merged_cols.clear();
            merged_vals.clear();
            new_cols.clear();
            {
                let (oc, ov) = (&row_cols[r], &row_vals[r]);
                let (mut a, mut b) = (0usize, 0usize);
                while a < oc.len() || b < prow_cols.len() {
                    while a < oc.len() && oc[a] == pc32 {
                        a += 1;
                    }
                    while b < prow_cols.len() && prow_cols[b] == pc32 {
                        b += 1;
                    }
                    if a >= oc.len() && b >= prow_cols.len() {
                        break;
                    }
                    if b >= prow_cols.len() || (a < oc.len() && oc[a] < prow_cols[b]) {
                        merged_cols.push(oc[a]);
                        merged_vals.push(ov[a]);
                        a += 1;
                    } else if a >= oc.len() || prow_cols[b] < oc[a] {
                        merged_cols.push(prow_cols[b]);
                        merged_vals.push(T::zero() - f * prow_vals[b]);
                        new_cols.push(prow_cols[b]);
                        b += 1;
                    } else {
                        merged_cols.push(oc[a]);
                        merged_vals.push(ov[a] - f * prow_vals[b]);
                        a += 1;
                        b += 1;
                    }
                }
            }
            std::mem::swap(&mut row_cols[r], &mut merged_cols);
            std::mem::swap(&mut row_vals[r], &mut merged_vals);
            for &c in &new_cols {
                let cs = &mut colset[c as usize];
                if let Err(pos) = cs.binary_search(&orow) {
                    cs.insert(pos, orow);
                }
            }
            let new_len = row_cols[r].len();
            if new_len != r_old_len {
                by_len.remove(r_old_len, r);
                by_len.insert(new_len, r);
            }
        }
        for &c in &prow_cols {
            let cs = &mut colset[c as usize];
            if let Ok(pos) = cs.binary_search(&pr32) {
                cs.remove(pos);
            }
        }
        // colset[pc] was taken above: it is empty now, like the reference's colset[pc].clear()
        col_done[pc] = true;
        rperm.push(pr);
        cperm.push(pc);
        for &c in &prow_cols {
            let cu = c as usize;
            if cu != pc {
                colmax[cu] = flat_column_max(&row_cols, &row_vals, &colset, cu);
            }
        }
    }
    Ok((rperm, cperm))
}

impl<T: Scalar> SparseLu<T> {
    fn new(n: usize, pat: &Pattern) -> SparseLu<T> {
        let inp = pat
            .pos
            .iter()
            .map(|&(r, c)| if r == 0 || c == 0 { (usize::MAX, usize::MAX) } else { (r - 1, c - 1) })
            .collect();
        SparseLu {
            n,
            inp,
            ordered: false,
            rperm: vec![],
            cperm: vec![],
            rowptr: vec![],
            cols: vec![],
            diag: vec![],
            lu: vec![],
            scat: vec![],
            ut: vec![],
            upd: vec![],
            work: vec![T::zero(); n],
            reorders: 0,
            growth0: 1.0,
        }
    }

    fn factor(&mut self, vals: &[T]) -> Result<(), Singular> {
        let mut fresh = false;
        if !self.ordered {
            self.order(vals)?;
            fresh = true;
        }
        match self.numeric(vals) {
            Ok(g) if fresh => {
                self.growth0 = g;
                Ok(())
            }
            // the pivots chosen on earlier values have become poor (a BJT turning on in a DC sweep):
            // the multipliers or the stored entries grew far past those of the ordering, and so does the round-off
            // (dense partial pivoting never had this; at reltol 1e-6 Newton then could not converge).
            // Re-order on the present values, like Sparse 1.3's threshold re-pivoting.
            Ok(g) if g > MAX_GROWTH && g > 100.0 * self.growth0 => self.refactor(vals),
            Ok(_) => Ok(()),
            Err(_) => self.refactor(vals),
        }
    }

    fn refactor(&mut self, vals: &[T]) -> Result<(), Singular> {
        self.order(vals)?;
        match self.numeric(vals) {
            Ok(g) => {
                self.growth0 = g;
                Ok(())
            }
            Err(step) => Err(Singular { col: self.cperm[step] + 1 }),
        }
    }

    /// The same selection as `pick_flat` on dense arrays (small n): the same pivots, the same arithmetic in the
    /// same order, without the per-entry map and set nodes (the ordering was repeated thousands of times in one
    /// operating point of a high-gain loop).
    fn pick_dense(&self, vals: &[T]) -> Result<(Vec<usize>, Vec<usize>), Singular> {
        let n = self.n;
        let mut a: Vec<T> = vec![T::zero(); n * n];
        let mut has = vec![false; n * n];
        let mut rlen = vec![0usize; n];
        let mut clen = vec![0usize; n];
        for (h, &(r, c)) in self.inp.iter().enumerate() {
            if r == usize::MAX {
                continue;
            }
            if !has[r * n + c] {
                has[r * n + c] = true;
                rlen[r] += 1;
                clen[c] += 1;
            }
            a[r * n + c] += vals[h];
        }
        let mut active = vec![true; n];
        let mut col_done = vec![false; n];
        let mut rperm = Vec::with_capacity(n);
        let mut cperm = Vec::with_capacity(n);
        let col_max = |a: &[T], has: &[bool], active: &[bool], c: usize| -> f64 {
            let mut m = 0.0f64;
            for r in 0..n {
                if active[r] && has[r * n + c] {
                    m = m.max(a[r * n + c].mag());
                }
            }
            m
        };
        let mut colmax: Vec<f64> = (0..n).map(|c| col_max(&a, &has, &active, c)).collect();
        const SEARCH_ROWS: usize = 4;
        let mut prow: Vec<(usize, T)> = Vec::with_capacity(n);
        for _step in 0..n {
            let mut best: Option<(usize, usize)> = None;
            let mut best_cost = usize::MAX;
            let mut best_rel = 0.0f64;
            let mut seen = 0;
            let mut last: Option<(usize, usize)> = None;
            'search: loop {
                let mut nxt: Option<(usize, usize)> = None;
                for r in 0..n {
                    if !active[r] {
                        continue;
                    }
                    let key = (rlen[r], r);
                    if last.is_none_or(|l| key > l) && nxt.is_none_or(|x| key < x) {
                        nxt = Some(key);
                    }
                }
                let Some((_, r)) = nxt else { break };
                last = nxt;
                if best.is_some() && (seen >= SEARCH_ROWS || best_cost == 0) {
                    break;
                }
                let rc = rlen[r].saturating_sub(1);
                let mut offered = false;
                for c in 0..n {
                    if !has[r * n + c] {
                        continue;
                    }
                    let m = a[r * n + c].mag();
                    if m == 0.0 || colmax[c] == 0.0 {
                        continue;
                    }
                    let rel = m / colmax[c];
                    if rel < 1e-3 {
                        continue;
                    }
                    offered = true;
                    let cost = rc * (clen[c] - 1);
                    if cost < best_cost || (cost == best_cost && rel > best_rel) {
                        best_cost = cost;
                        best_rel = rel;
                        best = Some((r, c));
                        if cost == 0 && rel >= 0.999 {
                            break 'search;
                        }
                    }
                }
                if offered {
                    seen += 1;
                }
            }
            let Some((pr, pc)) = best else {
                let c = (0..n).find(|&c| !col_done[c]).unwrap_or(0);
                return Err(Singular { col: c + 1 });
            };
            prow.clear();
            for c in 0..n {
                if has[pr * n + c] {
                    prow.push((c, a[pr * n + c]));
                }
            }
            let piv = a[pr * n + pc];
            for r in 0..n {
                if r == pr || !active[r] || !has[r * n + pc] {
                    continue;
                }
                let f = a[r * n + pc] / piv;
                has[r * n + pc] = false;
                rlen[r] -= 1;
                for &(c, v) in &prow {
                    if c == pc {
                        continue;
                    }
                    if !has[r * n + c] {
                        has[r * n + c] = true;
                        a[r * n + c] = T::zero();
                        rlen[r] += 1;
                        clen[c] += 1;
                    }
                    a[r * n + c] -= f * v;
                }
            }
            for &(c, _) in &prow {
                clen[c] -= 1;
            }
            clen[pc] = 0;
            active[pr] = false;
            col_done[pc] = true;
            rperm.push(pr);
            cperm.push(pc);
            for &(c, _) in &prow {
                if c != pc {
                    colmax[c] = col_max(&a, &has, &active, c);
                }
            }
        }
        Ok((rperm, cperm))
    }

    /// Markowitz pivot selection on the current values, then symbolic fill.
    fn order(&mut self, vals: &[T]) -> Result<(), Singular> {
        let n = self.n;
        self.reorders += 1;
        let (rperm, cperm) = if n <= DENSE_PICK_MAX { self.pick_dense(vals)? } else { pick_flat(n, &self.inp, vals)? };
        let mut rinv = vec![0; n];
        let mut cinv = vec![0; n];
        for k in 0..n {
            rinv[rperm[k]] = k;
            cinv[cperm[k]] = k;
        }
        // symbolic fill in pivot order
        let (rowptr, cols, diag) = symbolic_fill(n, &self.inp, &rinv, &cinv);
        // scatter map
        let mut scat = Vec::with_capacity(self.inp.len());
        for &(r, c) in &self.inp {
            if r == usize::MAX {
                scat.push(usize::MAX);
                continue;
            }
            let (i, j) = (rinv[r], cinv[c]);
            let row = &cols[rowptr[i]..rowptr[i + 1]];
            let k = row.binary_search(&j).expect("pattern entry");
            scat.push(rowptr[i] + k);
        }
        let mut ut = vec![usize::MAX; cols.len()];
        for i in 0..n {
            for p in rowptr[i]..diag[i] {
                let k = cols[p];
                let (ks, ke) = (diag[k] + 1, rowptr[k + 1]);
                if let Ok(q) = cols[ks..ke].binary_search(&i) {
                    ut[p] = ks + q;
                }
            }
        }
        // where each update of `numeric` lands in its row (column j -> offset in row i through a dense map)
        let mut at = vec![u32::MAX; n];
        let mut upd = Vec::new();
        for i in 0..n {
            let (a, b, d) = (rowptr[i], rowptr[i + 1], diag[i]);
            for (o, &c) in cols[a..b].iter().enumerate() {
                at[c] = u32::try_from(o).expect("row length fits in u32");
            }
            for &k in &cols[a..d] {
                upd.extend(cols[diag[k] + 1..rowptr[k + 1]].iter().map(|&j| {
                    debug_assert!(at[j] != u32::MAX, "fill pattern holds every update");
                    at[j]
                }));
            }
            for &c in &cols[a..b] {
                at[c] = u32::MAX;
            }
        }
        self.upd = upd;
        self.ut = ut;
        self.lu = vec![T::zero(); cols.len()];
        self.rperm = rperm;
        self.cperm = cperm;
        self.rowptr = rowptr;
        self.cols = cols;
        self.diag = diag;
        self.scat = scat;
        self.ordered = true;
        Ok(())
    }

    /// Numeric factorization with the stored order. Ok(growth): `max(max |l|, max |U| / amax)`, the largest
    /// multiplier or the largest stored |U| entry over the largest assembled entry; Err(step) on a bad pivot.
    fn numeric(&mut self, vals: &[T]) -> Result<f64, usize> {
        let n = self.n;
        let lu = &mut self.lu;
        let cols = &self.cols;
        let rowptr = &self.rowptr;
        let diag = &self.diag;
        let upd = &self.upd;
        for x in lu.iter_mut() {
            *x = T::zero();
        }
        for (&k, &v) in self.scat.iter().zip(vals) {
            if k != usize::MAX {
                lu[k] += v;
            }
        }
        // largest assembled entry: the scale the stored upper entries are measured against
        let mut amax = 0.0f64;
        for x in lu.iter() {
            amax = amax.max(x.mag());
        }
        // two maxima, kept apart: the largest multiplier |l| (dimensionless, not divided by `amax`) and the largest
        // stored |U| entry. `max(lmax, umax / amax)` is the growth the round-off is amplified by.
        let mut lmax = 0.0f64;
        let mut umax = 0.0f64;
        // cursor into `upd`: the updates of every L entry, in the order the loops below take them
        let mut t = 0;
        for i in 0..n {
            let (a, b, d) = (rowptr[i], rowptr[i + 1], diag[i]);
            // rows 0..i are done (`done`); row i is updated in place (`row`, offsets from `a`)
            let (done, rest) = lu.split_at_mut(a);
            let row = &mut rest[..b - a];
            // singularity reference: |assembled pivot| + sum of |l u| subtracted from it. A pivot below
            // CANCEL_TOL of that is the round-off of a cancelled row (an island the LU cannot see). The
            // row's largest entry is no reference: a gain row [1, -1, -1e15] has a true pivot 1
            let mut pm = row[d - a].mag();
            for p in a..d {
                let k = cols[p];
                let (ks, ke) = (diag[k] + 1, rowptr[k + 1]);
                let l = row[p - a] / done[diag[k]];
                row[p - a] = l;
                if l != T::zero() {
                    lmax = lmax.max(l.mag());
                    for (&o, &u) in upd[t..t + (ke - ks)].iter().zip(&done[ks..ke]) {
                        row[o as usize] -= l * u;
                    }
                    let q = self.ut[p];
                    if q != usize::MAX {
                        pm += l.mag() * done[q].mag();
                    }
                }
                t += ke - ks;
            }
            let pv = row[d - a].mag();
            if pv == 0.0 || !pv.is_finite() || pv < CANCEL_TOL * pm {
                return Err(i);
            }
            // the multipliers are counted above; scan only the diagonal and upper entries
            for p in (d - a)..(b - a) {
                umax = umax.max(row[p].mag());
            }
        }
        let elem = if amax > 0.0 { umax / amax } else { 1.0 };
        Ok(lmax.max(elem))
    }

    fn solve(&mut self, b: &mut [T]) {
        let n = self.n;
        let w = &mut self.work;
        let (lu, cols, rowptr, diag) = (&self.lu, &self.cols, &self.rowptr, &self.diag);
        for i in 0..n {
            w[i] = b[self.rperm[i] + 1];
        }
        for i in 0..n {
            let mut s = w[i];
            let (a, d) = (rowptr[i], diag[i]);
            for (&c, &v) in cols[a..d].iter().zip(&lu[a..d]) {
                s -= v * w[c];
            }
            w[i] = s;
        }
        for i in (0..n).rev() {
            let (d, e) = (diag[i], rowptr[i + 1]);
            let mut s = w[i];
            for (&c, &v) in cols[d + 1..e].iter().zip(&lu[d + 1..e]) {
                s -= v * w[c];
            }
            w[i] = s / lu[d];
        }
        for i in 0..n {
            b[self.cperm[i] + 1] = w[i];
        }
    }
}

/// Symbolic fill in pivot order: `row_i = A_i ∪ ⋃_{k < i, k ∈ row_i} upper_k` with `upper_i = row_i ∩ (i, n)`,
/// emitted as the CSR pattern (`rowptr`, `cols`, `diag`).
///
/// The reference held a `BTreeSet` per row and grew it with `range(k..i).next()`: every fill entry was a tree-node
/// insert with a comparison chain. Here a row is a worklist over a stamp array: `marks[j] == stamp` says column `j`
/// is in the row, so adding a fill entry is one comparison and one push, and the row is sorted once when it is
/// emitted. The worklist visits every element of the closure once - the result is the least fixed point of the same
/// recurrence - so it emits the same set.
fn symbolic_fill(n: usize, inp: &[(usize, usize)], rinv: &[usize], cinv: &[usize]) -> (Vec<usize>, Vec<usize>, Vec<usize>) {
    debug_assert!(n <= u32::MAX as usize, "pattern columns are held in u32");
    let mut arow: Vec<Vec<u32>> = vec![Vec::new(); n];
    for &(r, c) in inp {
        if r != usize::MAX {
            arow[rinv[r]].push(cinv[c] as u32);
        }
    }
    // column -> stamp of the row that holds it: no clearing pass between rows
    let mut marks = vec![0u32; n];
    let mut upper: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut list: Vec<u32> = Vec::new();
    let mut rowptr = Vec::with_capacity(n + 1);
    let mut cols = Vec::new();
    let mut diag = Vec::with_capacity(n);
    rowptr.push(0);
    for i in 0..n {
        let stamp = i as u32 + 1;
        list.clear();
        marks[i] = stamp;
        list.push(i as u32);
        for &j in &arow[i] {
            if marks[j as usize] != stamp {
                marks[j as usize] = stamp;
                list.push(j);
            }
        }
        // every earlier row that is in this row adds its upper part; new columns join the worklist
        let mut q = 0;
        while q < list.len() {
            let k = list[q] as usize;
            q += 1;
            if k < i {
                for &j in &upper[k] {
                    if marks[j as usize] != stamp {
                        marks[j as usize] = stamp;
                        list.push(j);
                    }
                }
            }
        }
        list.sort_unstable();
        let split = list.partition_point(|&c| (c as usize) <= i);
        upper[i].extend_from_slice(&list[split..]);
        for &c in list.iter() {
            if c as usize == i {
                diag.push(cols.len());
            }
            cols.push(c as usize);
        }
        rowptr.push(cols.len());
    }
    (rowptr, cols, diag)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::num::C64;
    use std::collections::{BTreeMap, BTreeSet};

    fn build(a: &[&[f64]]) -> (Pattern, Vec<f64>) {
        let mut p = Pattern::new();
        let mut v = vec![0.0];
        for (r, row) in a.iter().enumerate() {
            for (c, &x) in row.iter().enumerate() {
                if x != 0.0 {
                    let h = p.entry(r + 1, c + 1);
                    if h >= v.len() {
                        v.resize(h + 1, 0.0);
                    }
                    v[h] += x;
                }
            }
        }
        (p, v)
    }

    #[test]
    fn pattern_handles_unique() {
        let mut p = Pattern::new();
        let a = p.entry(1, 1);
        let b = p.entry(1, 2);
        let a2 = p.entry(1, 1);
        assert_eq!(a, a2);
        assert_ne!(a, b);
        assert_eq!(p.entry(0, 3), 0);
        assert_eq!(p.len(), 3);
    }

    #[test]
    fn dense_and_sparse_agree() {
        // MNA-like matrix with a zero diagonal (voltage source branch)
        let a: [&[f64]; 4] = [&[2.0, -1.0, 0.0, 1.0], &[-1.0, 2.0, -1.0, 0.0], &[0.0, -1.0, 1.5, 0.0], &[1.0, 0.0, 0.0, 0.0]];
        let (p, v) = build(&a);
        let rhs = [0.0, 0.0, 1.0, 0.5, 5.0];
        for sparse in [false, true] {
            let mut lu: Lu<f64> = if sparse { Lu::new_sparse(4, &p) } else { Lu::new_dense(4, &p) };
            lu.factor(&v).unwrap();
            let mut b = rhs;
            lu.solve(&mut b);
            // check A x = rhs
            for (r, row) in a.iter().enumerate() {
                let s: f64 = row.iter().enumerate().map(|(c, &x)| x * b[c + 1]).sum();
                assert!((s - rhs[r + 1]).abs() < 1e-12, "row {r}: {s}");
            }
            // refactor with same pattern
            lu.factor(&v).unwrap();
        }
    }

    #[test]
    fn sparse_ladder_and_complex() {
        let n = 300;
        let mut p = Pattern::new();
        let mut v = vec![0.0];
        let mut add = |p: &mut Pattern, r, c, x: f64| {
            let h = p.entry(r, c);
            if h >= v.len() {
                v.resize(h + 1, 0.0);
            }
            v[h] += x;
        };
        for i in 1..=n {
            add(&mut p, i, i, 2.0 + 1e-3);
            if i > 1 {
                add(&mut p, i, i - 1, -1.0);
                add(&mut p, i - 1, i, -1.0);
            }
        }
        let mut lu: Lu<f64> = Lu::new(n, &p);
        assert!(matches!(lu, Lu::Sparse(_)));
        lu.factor(&v).unwrap();
        let mut b = vec![1.0; n + 1];
        b[0] = 0.0;
        let rhs = b.clone();
        lu.solve(&mut b);
        for i in 1..=n {
            let mut s = (2.0 + 1e-3) * b[i];
            if i > 1 {
                s -= b[i - 1];
            }
            if i < n {
                s -= b[i + 1];
            }
            assert!((s - rhs[i]).abs() < 1e-9);
        }
        // complex
        let cv: Vec<C64> = v.iter().map(|&x| C64::new(x, 0.1 * x)).collect();
        let mut clu: Lu<C64> = Lu::new(n, &p);
        clu.factor(&cv).unwrap();
        let mut cb = vec![C64::new(1.0, 0.0); n + 1];
        clu.solve(&mut cb);
        assert!(cb[5].norm() > 0.0);
    }

    #[test]
    fn sparse_reorders_when_old_pivots_become_poor() {
        // ordered on [[1, 1], [1, 2]] (pivot a00), then a00 drops to 1e-9: keeping the old order makes
        // the multiplier 1e9 and loses 7 digits; the LU re-orders instead (as dense partial pivoting does)
        let (p, v) = build(&[&[1.0, 1.0], &[1.0, 2.0]]);
        let mut lu: Lu<f64> = Lu::new_sparse(2, &p);
        lu.factor(&v).unwrap();
        assert_eq!(lu.reorders(), 1);
        let (_, v2) = build(&[&[1e-9, 1.0], &[1.0, 1.0]]);
        lu.factor(&v2).unwrap();
        assert_eq!(lu.reorders(), 2, "a 1e9 multiplier re-orders");
        let mut b = [0.0, 1.0, 2.0];
        lu.solve(&mut b);
        let r = [1e-9 * b[1] + b[2] - 1.0, b[1] + b[2] - 2.0];
        assert!(r.iter().all(|x| x.abs() < 1e-15), "{r:?}");
        // small value changes keep the order
        let (_, v3) = build(&[&[2e-9, 1.0], &[1.0, 1.0]]);
        lu.factor(&v3).unwrap();
        assert_eq!(lu.reorders(), 2);
    }

    /// The pick as the engine had it before the flat arrays: a `BTreeMap` per row, a `BTreeSet` per column and a
    /// `BTreeSet<(length, row)>` queue. Kept verbatim as the reference the flat pick must reproduce pivot for pivot
    /// (the same tie-break and the same singular column).
    fn pick_btree_reference<T: Scalar>(n: usize, inp: &[(usize, usize)], vals: &[T]) -> Result<(Vec<usize>, Vec<usize>), Singular> {
        let mut rows: Vec<BTreeMap<usize, T>> = vec![BTreeMap::new(); n];
        for (h, &(r, c)) in inp.iter().enumerate() {
            if r == usize::MAX {
                continue;
            }
            *rows[r].entry(c).or_insert(T::zero()) += vals[h];
        }
        let mut colset: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
        for (r, row) in rows.iter().enumerate() {
            for &c in row.keys() {
                colset[c].insert(r);
            }
        }
        let mut col_done = vec![false; n];
        let mut rperm = Vec::with_capacity(n);
        let mut cperm = Vec::with_capacity(n);
        let col_max = |rows: &[BTreeMap<usize, T>], colset: &[BTreeSet<usize>], c: usize| -> f64 {
            let mut m = 0.0f64;
            for &r in &colset[c] {
                m = m.max(rows[r][&c].mag());
            }
            m
        };
        let mut colmax: Vec<f64> = (0..n).map(|c| col_max(&rows, &colset, c)).collect();
        let mut by_len: BTreeSet<(usize, usize)> = (0..n).map(|r| (rows[r].len(), r)).collect();
        const SEARCH_ROWS: usize = 4;
        for _step in 0..n {
            let mut best: Option<(usize, usize)> = None;
            let mut best_cost = usize::MAX;
            let mut best_rel = 0.0f64;
            let mut seen = 0;
            'search: for &(_, r) in &by_len {
                if best.is_some() && (seen >= SEARCH_ROWS || best_cost == 0) {
                    break;
                }
                let rc = rows[r].len().saturating_sub(1);
                let mut offered = false;
                for (&c, v) in &rows[r] {
                    let m = v.mag();
                    if m == 0.0 || colmax[c] == 0.0 {
                        continue;
                    }
                    let rel = m / colmax[c];
                    if rel < 1e-3 {
                        continue;
                    }
                    offered = true;
                    let cost = rc * (colset[c].len() - 1);
                    if cost < best_cost || (cost == best_cost && rel > best_rel) {
                        best_cost = cost;
                        best_rel = rel;
                        best = Some((r, c));
                        if cost == 0 && rel >= 0.999 {
                            break 'search;
                        }
                    }
                }
                if offered {
                    seen += 1;
                }
            }
            let Some((pr, pc)) = best else {
                let c = (0..n).find(|&c| !col_done[c]).unwrap_or(0);
                return Err(Singular { col: c + 1 });
            };
            let prow: Vec<(usize, T)> = rows[pr].iter().map(|(&c, &v)| (c, v)).collect();
            let piv = rows[pr][&pc];
            let others: Vec<usize> = colset[pc].iter().copied().filter(|&r| r != pr).collect();
            by_len.remove(&(rows[pr].len(), pr));
            for r in others {
                by_len.remove(&(rows[r].len(), r));
                let f = rows[r].remove(&pc).unwrap_or(T::zero()) / piv;
                for &(c, v) in &prow {
                    if c == pc {
                        continue;
                    }
                    let e = rows[r].entry(c).or_insert_with(|| {
                        colset[c].insert(r);
                        T::zero()
                    });
                    *e -= f * v;
                }
                by_len.insert((rows[r].len(), r));
            }
            for &(c, _) in &prow {
                colset[c].remove(&pr);
            }
            colset[pc].clear();
            rows[pr].clear();
            col_done[pc] = true;
            rperm.push(pr);
            cperm.push(pc);
            for &(c, _) in &prow {
                if c != pc {
                    colmax[c] = col_max(&rows, &colset, c);
                }
            }
        }
        Ok((rperm, cperm))
    }

    /// The flat pick makes the same decisions as the tree pick: the same `rperm`/`cperm` element for element and
    /// the same singular column, on the five matrices captured from the engine (each capture holds the tree pick's
    /// own order) and on 400 random patterns (zeros, signed zeros, values on both sides of the 1e-3 relative pivot
    /// threshold, ties, singular matrices) plus a complex path. `order()` itself is run on the captured matrices,
    /// so the pick's wiring into the ordering is covered too. The capture folder is named by
    /// `BSPICE_ORDER_DUMP_DIR`; without it the captured matrices are skipped loudly and the random corpus still runs.
    #[test]
    fn ordering_keeps_the_pivots() {
        if let Some(dir) = std::env::var_os("BSPICE_ORDER_DUMP_DIR") {
            let dir = std::path::PathBuf::from(dir);
            let mut dumps = Vec::new();
            for file in ["mat-4097-0.bin", "mat-10001-0.bin", "mat-5002-0.bin", "mat-20002-0.bin", "mat-10002-0.bin"] {
                let path = dir.join(file);
                assert!(path.is_file(), "BSPICE_ORDER_DUMP_DIR={}: {file} is not there", dir.display());
                dumps.push((file, read_ordering_dump(&path)));
            }
            for (file, d) in &dumps {
                let d = d;
                let want = pick_btree_reference(d.n, &d.inp, &d.vals).expect("the captured tree pick still finishes");
                assert_eq!((&want.0, &want.1), (&d.rperm, &d.cperm), "{file}: the capture is the tree pick's own order");
                let got = pick_flat(d.n, &d.inp, &d.vals).expect("the flat pick finishes where the tree pick does");
                assert_eq!((&got.0, &got.1), (&d.rperm, &d.cperm), "{file}: flat pick pivot order");
                // the complex path, on the same pattern and a varied imaginary part
                let cv: Vec<C64> = d.vals.iter().map(|&v| C64::new(v, 0.25 * v - 0.5)).collect();
                let want = pick_btree_reference(d.n, &d.inp, &cv).expect("the complex tree pick finishes");
                let got = pick_flat(d.n, &d.inp, &cv).expect("the complex flat pick finishes");
                assert_eq!((got.0, got.1), (want.0, want.1), "{file}: flat pick pivot order, complex values");
                // the ordering the engine runs: the pattern rebuilt in the capture's handle order, then order()
                let mut p = Pattern::new();
                for &(r, c) in &d.inp {
                    if r != usize::MAX {
                        p.entry(r + 1, c + 1);
                    }
                }
                let mut lu: SparseLu<f64> = SparseLu::new(d.n, &p);
                assert_eq!(lu.inp.len(), d.inp.len(), "{file}: handle count");
                lu.order(&d.vals).expect("the captured matrix orders with the flat pick");
                assert_eq!((&lu.rperm, &lu.cperm), (&d.rperm, &d.cperm), "{file}: order() pivot order");
                eprintln!("{file}: n = {}, pattern = {} - same pivot order (flat, complex and order())", d.n, d.inp.len() - 1);
            }
            // optional pick timings for the report (`BSPICE_PICK_TIME` set, not asserted): 3 interleaved rounds
            if std::env::var_os("BSPICE_PICK_TIME").is_some() {
                for (file, d) in &dumps {
                    if !matches!(*file, "mat-4097-0.bin" | "mat-10001-0.bin" | "mat-20002-0.bin") {
                        continue;
                    }
                    let (mut tree_us, mut flat_us) = (Vec::new(), Vec::new());
                    for round in 0..3 {
                        let order = if round % 2 == 0 { [0u8, 1] } else { [1, 0] };
                        for which in order {
                            let t = std::time::Instant::now();
                            let done = if which == 0 {
                                pick_btree_reference(d.n, &d.inp, &d.vals).is_ok()
                            } else {
                                pick_flat(d.n, &d.inp, &d.vals).is_ok()
                            };
                            assert!(done, "{file}: the pick finishes on the captured matrix");
                            if which == 0 {
                                tree_us.push(t.elapsed().as_secs_f64() * 1e6);
                            } else {
                                flat_us.push(t.elapsed().as_secs_f64() * 1e6);
                            }
                        }
                    }
                    tree_us.sort_by(|a, b| a.total_cmp(b));
                    flat_us.sort_by(|a, b| a.total_cmp(b));
                    eprintln!(
                        "{file}: pick reference {:.1} ms, flat {:.1} ms, {:.2}x",
                        tree_us[1] / 1000.0,
                        flat_us[1] / 1000.0,
                        tree_us[1] / flat_us[1]
                    );
                }
            }
        } else {
            eprintln!(
                "SKIPPED the five captured matrices (set BSPICE_ORDER_DUMP_DIR to the folder holding mat-4097-0.bin, mat-10001-0.bin, mat-5002-0.bin, mat-20002-0.bin and mat-10002-0.bin); the random corpus below ran"
            );
        }
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut checked = 0usize;
        let mut complex_checked = 0usize;
        let mut singular = 0usize;
        for case in 0..400 {
            // every fifth case is above the dense pick's range, so the sparse pick supplies the order there
            let n = if case % 5 == 4 { 97 + (rnd() % 40) as usize } else { 3 + (rnd() % 60) as usize };
            // handles as the engine makes them: the trash slot first, then every (row, column) once
            let mut inp: Vec<(usize, usize)> = vec![(usize::MAX, usize::MAX)];
            let mut seen: BTreeSet<(usize, usize)> = BTreeSet::new();
            for i in 0..n {
                assert!(seen.insert((i, i)));
                inp.push((i, i));
            }
            for _ in 0..(n * (1 + (rnd() % 4) as usize)) {
                let (r, c) = ((rnd() % n as u64) as usize, (rnd() % n as u64) as usize);
                if seen.insert((r, c)) {
                    inp.push((r, c));
                }
            }
            // zeros, signed zeros, values on both sides of the 1e-3 relative pivot threshold, and equal magnitudes
            let val = |r: u64| -> f64 {
                match r % 12 {
                    0 => 0.0,
                    1 => -0.0,
                    2 => 3e-3 * (1.0 + 1.0 / 1048576.0),
                    3 => 3e-3 * (1.0 - 1.0 / 1048576.0),
                    4 => -3e-3,
                    5 => 0.5,
                    6 => -0.5,
                    7 => 1.0,
                    8 => -1.0,
                    9 => 1e-3,
                    _ => ((r >> 8) % 2001) as f64 / 100.0 - 10.0 + ((r >> 20) % 7) as f64 * 1e-9,
                }
            };
            // the diagonals get a 3.0 shift so most matrices finish; the others keep the threshold values
            let mut vals: Vec<f64> = (0..inp.len()).map(|_| val(rnd())).collect();
            for i in 0..n {
                vals[i + 1] += 3.0;
            }
            match (pick_btree_reference(n, &inp, &vals), pick_flat(n, &inp, &vals)) {
                (Ok((wr, wc)), Ok((hr, hc))) => {
                    assert_eq!(wr, hr, "case {case}: row permutation");
                    assert_eq!(wc, hc, "case {case}: column permutation");
                    checked += 1;
                }
                (Err(w), Err(h)) => {
                    assert_eq!(w.col, h.col, "case {case}: singular column");
                    singular += 1;
                }
                (w, h) => panic!("case {case}: tree {:?}, flat {:?}", w.map(|_| ()), h.map(|_| ())),
            }
            if case % 5 == 0 {
                // complex values: the same pattern and order, a different magnitude split
                let cv: Vec<C64> = vals.iter().map(|&v| C64::new(v, 0.5 * v + 0.25)).collect();
                match (pick_btree_reference(n, &inp, &cv), pick_flat(n, &inp, &cv)) {
                    (Ok((wr, wc)), Ok((hr, hc))) => {
                        assert_eq!(wr, hr, "complex case {case}: row permutation");
                        assert_eq!(wc, hc, "complex case {case}: column permutation");
                        complex_checked += 1;
                    }
                    (Err(w), Err(h)) => assert_eq!(w.col, h.col, "complex case {case}: singular column"),
                    (w, h) => panic!("complex case {case}: tree {:?}, flat {:?}", w.map(|_| ()), h.map(|_| ())),
                }
            }
        }
        eprintln!(
            "random patterns: {checked} finished with the same pivot order ({complex_checked} complex ones), {singular} agreed on the singular column"
        );
        assert_eq!(checked + singular, 400);
        // the pick's own singular path: a column no row holds, and a matrix whose values are all zero
        let singular_col = |r: Result<(Vec<usize>, Vec<usize>), Singular>| match r {
            Err(s) => s.col,
            Ok(_) => panic!("the pick must refuse a matrix with no usable pivot"),
        };
        let mut no_entry = vec![(usize::MAX, usize::MAX)];
        for i in 0..120 {
            if i != 5 {
                no_entry.push((i, i));
            }
        }
        let ones = vec![1.0f64; no_entry.len()];
        assert_eq!(
            singular_col(pick_flat(120, &no_entry, &ones)),
            singular_col(pick_btree_reference(120, &no_entry, &ones)),
            "a column no row holds: singular column"
        );
        let mut diag = vec![(usize::MAX, usize::MAX)];
        for i in 0..120 {
            diag.push((i, i));
        }
        let zeros = vec![0.0f64; diag.len()];
        assert_eq!(
            singular_col(pick_flat(120, &diag, &zeros)),
            singular_col(pick_btree_reference(120, &diag, &zeros)),
            "all values zero: singular column"
        );
        eprintln!("singular paths: two explicit cases agree on the column");
    }

    /// The length queue yields rows in the `(length, row)` order of the tree it replaces, while rows are added,
    /// removed and moved to shorter and longer lengths; the min-length cursor has to follow all of them.
    #[test]
    fn length_queue_keeps_the_row_order() {
        let mut seed = 0x5eed_1234_abcd_4321u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let n = 200;
        let mut q = LengthQueue::new(n);
        let mut tree: BTreeSet<(usize, usize)> = BTreeSet::new();
        let mut len = vec![0usize; n];
        let mut present = vec![false; n];
        for step in 0..20000 {
            let r = (rnd() % n as u64) as usize;
            if present[r] {
                q.remove(len[r], r);
                tree.remove(&(len[r], r));
                present[r] = false;
            } else {
                let l = (rnd() % 64) as usize;
                q.insert(l, r);
                tree.insert((l, r));
                len[r] = l;
                present[r] = true;
            }
            if present[r] && step % 13 == 0 {
                // a move while present: the old length goes away and a new one (shorter or longer) appears
                q.remove(len[r], r);
                tree.remove(&(len[r], r));
                let l = (rnd() % 64) as usize;
                q.insert(l, r);
                tree.insert((l, r));
                len[r] = l;
            }
            if step % 97 == 0 || step == 19999 {
                let got: Vec<usize> = q.iter().collect();
                let want: Vec<usize> = tree.iter().map(|&(_, r)| r).collect();
                assert_eq!(got, want, "step {step}: queue order");
            }
        }
    }

    /// The factor as it was before the index lists: the same order on a dense work row. Ok(growth)
    /// (`max(max |l|, max |U| / amax)`) or Err(step).
    fn numeric_work_row<T: Scalar>(s: &SparseLu<T>, vals: &[T]) -> (Vec<T>, Result<f64, usize>) {
        let (n, cols, rowptr, diag) = (s.n, &s.cols, &s.rowptr, &s.diag);
        let mut lu = vec![T::zero(); cols.len()];
        let mut w = vec![T::zero(); n];
        for (&k, &v) in s.scat.iter().zip(vals) {
            if k != usize::MAX {
                lu[k] += v;
            }
        }
        let mut amax = 0.0f64;
        for x in lu.iter() {
            amax = amax.max(x.mag());
        }
        let mut lmax = 0.0f64;
        let mut umax = 0.0f64;
        for i in 0..n {
            let (a, b, d) = (rowptr[i], rowptr[i + 1], diag[i]);
            for (&c, &v) in cols[a..b].iter().zip(&lu[a..b]) {
                w[c] = v;
            }
            let mut pm = w[i].mag();
            for p in a..d {
                let k = cols[p];
                let l = w[k] / lu[diag[k]];
                w[k] = l;
                if l != T::zero() {
                    lmax = lmax.max(l.mag());
                    let (ks, ke) = (diag[k] + 1, rowptr[k + 1]);
                    for (&j, &u) in cols[ks..ke].iter().zip(&lu[ks..ke]) {
                        w[j] -= l * u;
                    }
                    let q = s.ut[p];
                    if q != usize::MAX {
                        pm += l.mag() * lu[q].mag();
                    }
                }
            }
            for (&c, x) in cols[a..b].iter().zip(lu[a..b].iter_mut()) {
                *x = w[c];
                w[c] = T::zero();
            }
            let pv = lu[d].mag();
            if pv == 0.0 || !pv.is_finite() || pv < CANCEL_TOL * pm {
                return (lu, Err(i));
            }
            // only the diagonal and upper entries; the multipliers are in `a..d`
            for p in d..b {
                umax = umax.max(lu[p].mag());
            }
        }
        let elem = if amax > 0.0 { umax / amax } else { 1.0 };
        (lu, Ok(lmax.max(elem)))
    }

    /// The factor on index lists gives the bits of the work-row factor, with fill, cancellation, signed zeros, a
    /// failing pivot and complex values, on many random patterns.
    #[test]
    fn numeric_keeps_the_bits_of_the_work_row() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for case in 0..300 {
            let n = 3 + (rnd() % 60) as usize;
            let mut p = Pattern::new();
            for i in 1..=n {
                p.entry(i, i);
            }
            for _ in 0..(n * (1 + (rnd() % 4) as usize)) {
                p.entry(1 + (rnd() % n as u64) as usize, 1 + (rnd() % n as u64) as usize);
            }
            let val = |r: u64| -> f64 {
                match r % 9 {
                    0 => 0.0,
                    1 => -0.0,
                    2 => 1.0,
                    3 => -1.0,
                    _ => ((r >> 8) % 2001) as f64 / 100.0 - 10.0 + ((r >> 20) % 7) as f64 * 1e-9,
                }
            };
            let first: Vec<f64> = (0..p.len()).map(|_| val(rnd()) + 3.0).collect();
            let mut lu: SparseLu<f64> = SparseLu::new(n, &p);
            if lu.order(&first).is_err() {
                continue;
            }
            for rep in 0..4 {
                // diagonally heavier values factor through every row; raw ones also fail and cancel
                let shift = if rep % 2 == 0 { 3.0 } else { 0.0 };
                let v: Vec<f64> = (0..p.len()).map(|_| val(rnd()) + shift).collect();
                let (want, want_r) = numeric_work_row(&lu, &v);
                let got_r = lu.numeric(&v);
                assert_eq!(got_r.is_ok(), want_r.is_ok(), "case {case}");
                match (got_r, want_r) {
                    (Ok(g), Ok(h)) => assert_eq!(g.to_bits(), h.to_bits(), "case {case}"),
                    (Err(a), Err(b)) => assert_eq!(a, b, "case {case}"),
                    _ => unreachable!(),
                }
                if want_r.is_ok() {
                    assert!(lu.lu.iter().zip(&want).all(|(a, b)| a.to_bits() == b.to_bits()), "case {case}");
                }
                let cv: Vec<C64> = v.iter().zip(&first).map(|(&a, &b)| C64::new(a, 0.25 * b - 0.5)).collect();
                let mut clu: SparseLu<C64> = SparseLu::new(n, &p);
                if clu.order(&cv).is_ok() {
                    let (want, want_r) = numeric_work_row(&clu, &cv);
                    let got_r = clu.numeric(&cv);
                    assert_eq!(got_r.is_ok(), want_r.is_ok(), "complex case {case}");
                    if want_r.is_ok() {
                        assert!(
                            clu.lu.iter().zip(&want).all(|(a, b)| a.re.to_bits() == b.re.to_bits() && a.im.to_bits() == b.im.to_bits()),
                            "complex case {case}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn singular_reported() {
        let a: [&[f64]; 2] = [&[1.0, 1.0], &[1.0, 1.0]];
        let (p, v) = build(&a);
        let mut lu: Lu<f64> = Lu::new_sparse(2, &p);
        assert!(lu.factor(&v).is_err());
        let mut lu: Lu<f64> = Lu::new_dense(2, &p);
        assert!(lu.factor(&v).is_err());
        // round-off leaves 1.1e-16 instead of an exact zero pivot: both solvers call it singular
        let a: [&[f64]; 2] = [&[0.1, 0.3], &[0.3, 0.9]];
        let (p, v) = build(&a);
        let mut lu: Lu<f64> = Lu::new_sparse(2, &p);
        assert!(lu.factor(&v).is_err());
        let mut lu: Lu<f64> = Lu::new_dense(2, &p);
        assert!(lu.factor(&v).is_err(), "dense must apply the same cancellation rule as sparse");
        // a true pivot of 1 in a row with a 1e15 gain entry (op-amp macromodel) is not singular
        // (the row-max rule called the open-loop AC bench of a one-pole op-amp singular at 17.8 kHz)
        let a: [&[f64]; 3] = [&[1.0, 0.0, -1e15], &[0.0, 1.0, 1.0], &[1e-3, 0.0, 1.0]];
        let (p, v) = build(&a);
        let mut lu: Lu<f64> = Lu::new_dense(3, &p);
        assert!(lu.factor(&v).is_ok());
        let mut lu: Lu<f64> = Lu::new_sparse(3, &p);
        assert!(lu.factor(&v).is_ok(), "sparse: a large entry in the row does not make a unit pivot round-off");
        let (g1, g2) = (1e6, 1.0 / 4990.0);
        // 1 uohm + 4990 ohm held by 1 Gohm shunts is a value, 1e-15 of its terms
        let a: [&[f64]; 3] = [&[g1 + g2 + 1e-9, -g1, -g2], &[-g1, g1 + g2, -g2], &[-g2, -g2, 2.0 * g2 + 1e-9]];
        let (p, v) = build(&a);
        let mut lu: Lu<f64> = Lu::new_sparse(3, &p);
        assert!(lu.factor(&v).is_ok(), "held by 1 Gohm shunts");
        // a small but well-scaled matrix is not singular
        let a: [&[f64]; 2] = [&[1e-20, 0.0], &[0.0, 1e-20]];
        let (p, v) = build(&a);
        let mut lu: Lu<f64> = Lu::new_dense(2, &p);
        assert!(lu.factor(&v).is_ok());
    }

    /// The symbolic fill as it was before the worklist: a `BTreeSet` per row and `range` scans. The reference
    /// the worklist fill has to reproduce element for element.
    fn symbolic_fill_reference(n: usize, inp: &[(usize, usize)], rperm: &[usize], cperm: &[usize]) -> (Vec<usize>, Vec<usize>, Vec<usize>) {
        let mut rinv = vec![0; n];
        let mut cinv = vec![0; n];
        for k in 0..n {
            rinv[rperm[k]] = k;
            cinv[cperm[k]] = k;
        }
        let mut pat: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
        for &(r, c) in inp {
            if r != usize::MAX {
                pat[rinv[r]].insert(cinv[c]);
            }
        }
        let mut upper: Vec<Vec<usize>> = vec![Vec::new(); n];
        for i in 0..n {
            let mut s = std::mem::take(&mut pat[i]);
            s.insert(i);
            let mut k = 0;
            while let Some(&kk) = s.range(k..i).next() {
                for &j in &upper[kk] {
                    s.insert(j);
                }
                k = kk + 1;
            }
            upper[i] = s.range(i + 1..).copied().collect();
            pat[i] = s;
        }
        let mut rowptr = Vec::with_capacity(n + 1);
        let mut cols = Vec::new();
        let mut diag = Vec::with_capacity(n);
        rowptr.push(0);
        for (i, s) in pat.iter().enumerate() {
            for &c in s {
                if c == i {
                    diag.push(cols.len());
                }
                cols.push(c);
            }
            rowptr.push(cols.len());
        }
        (rowptr, cols, diag)
    }

    /// One captured ordering dump: the matrix pattern and the first load's values, the pivot order and the fill
    /// triple the engine made. The file is little-endian u64 words (f64 for the values): an 8-byte format tag, the
    /// matrix size, the handle count, the fill-entry count, the (row, column) of every handle (`u64::MAX` for the
    /// trash slot), the handle values, the row and column permutations, `rowptr`, `cols`, `diag` and the LU
    /// values. The LU values are not read here.
    struct OrderingDump {
        n: usize,
        inp: Vec<(usize, usize)>,
        vals: Vec<f64>,
        rperm: Vec<usize>,
        cperm: Vec<usize>,
        rowptr: Vec<usize>,
        cols: Vec<usize>,
        diag: Vec<usize>,
    }

    fn read_ordering_dump(path: &std::path::Path) -> OrderingDump {
        use std::io::Read;
        fn word(r: &mut impl Read) -> u64 {
            let mut b = [0u8; 8];
            r.read_exact(&mut b).unwrap_or_else(|e| panic!("short ordering dump: {e}"));
            u64::from_le_bytes(b)
        }
        let mut r = std::io::BufReader::new(std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())));
        let mut tag = [0u8; 8];
        r.read_exact(&mut tag).expect("ordering dump tag");
        let n = word(&mut r) as usize;
        let handles = word(&mut r) as usize;
        let entries = word(&mut r) as usize;
        let mut inp = Vec::with_capacity(handles);
        for _ in 0..handles {
            let (row, col) = (word(&mut r), word(&mut r));
            let at = |x: u64| if x == u64::MAX { usize::MAX } else { x as usize };
            inp.push((at(row), at(col)));
        }
        let vals = (0..handles).map(|_| f64::from_bits(word(&mut r))).collect();
        let rperm = (0..n).map(|_| word(&mut r) as usize).collect();
        let cperm = (0..n).map(|_| word(&mut r) as usize).collect();
        let rowptr = (0..=n).map(|_| word(&mut r) as usize).collect();
        let cols = (0..entries).map(|_| word(&mut r) as usize).collect();
        let diag = (0..n).map(|_| word(&mut r) as usize).collect();
        OrderingDump { n, inp, vals, rperm, cperm, rowptr, cols, diag }
    }

    /// The worklist fill gives the reference's `rowptr`/`cols`/`diag` element for element: on the five large
    /// matrices captured from the engine (their pattern, their Markowitz order and the fill triple the reference
    /// fill made), and on 360 random patterns whose values are zeros, signed zeros, entries near the 1e-3 pivot
    /// threshold and singular matrices. The capture folder is named by `BSPICE_ORDER_DUMP_DIR`; without it the
    /// five-matrix case is skipped loudly and the random corpus still runs.
    #[test]
    fn symbolic_fill_matches_the_reference() {
        if let Some(dir) = std::env::var_os("BSPICE_ORDER_DUMP_DIR") {
            let dir = std::path::PathBuf::from(dir);
            for (file, n) in [
                ("mat-4097-0.bin", 4097),
                ("mat-10001-0.bin", 10001),
                ("mat-5002-0.bin", 5002),
                ("mat-20002-0.bin", 20002),
                ("mat-10002-0.bin", 10002),
            ] {
                let path = dir.join(file);
                assert!(path.is_file(), "BSPICE_ORDER_DUMP_DIR={}: {file} is not there", dir.display());
                let d = read_ordering_dump(&path);
                assert_eq!(d.n, n, "{file}: matrix size");
                let want = symbolic_fill_reference(d.n, &d.inp, &d.rperm, &d.cperm);
                assert_eq!((&want.0, &want.1, &want.2), (&d.rowptr, &d.cols, &d.diag), "{file}: the capture is the reference fill's own output");
                let mut rinv = vec![0; d.n];
                let mut cinv = vec![0; d.n];
                for k in 0..d.n {
                    rinv[d.rperm[k]] = k;
                    cinv[d.cperm[k]] = k;
                }
                let got = symbolic_fill(d.n, &d.inp, &rinv, &cinv);
                assert_eq!((&got.0, &got.1, &got.2), (&want.0, &want.1, &want.2), "{file}: rowptr/cols/diag");
                eprintln!("{file}: n = {}, pattern = {}, fill = {} - identical", d.n, d.inp.len() - 1, d.cols.len());
            }
        } else {
            eprintln!(
                "SKIPPED the five captured matrices (set BSPICE_ORDER_DUMP_DIR to the folder holding mat-4097-0.bin, mat-10001-0.bin, mat-5002-0.bin, mat-20002-0.bin and mat-10002-0.bin); the random corpus below ran"
            );
        }
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut compared = 0usize;
        let mut singular = 0usize;
        let mut refused = 0usize;
        for case in 0..360 {
            // every fifth case is above the dense pick's range, so both picks supply the order
            let n = if case % 5 == 4 { 97 + (rnd() % 40) as usize } else { 3 + (rnd() % 60) as usize };
            let mut p = Pattern::new();
            for i in 1..=n {
                p.entry(i, i);
            }
            for _ in 0..(n * (1 + (rnd() % 4) as usize)) {
                p.entry(1 + (rnd() % n as u64) as usize, 1 + (rnd() % n as u64) as usize);
            }
            // zeros, signed zeros, and magnitudes on both sides of the 1e-3 relative pivot threshold
            let val = |r: u64| -> f64 {
                match r % 12 {
                    0 => 0.0,
                    1 => -0.0,
                    2 => 3e-3 * (1.0 + (1.0 / 1048576.0)),
                    3 => 3e-3 * (1.0 - (1.0 / 1048576.0)),
                    4 => -3e-3,
                    5 => 0.5,
                    6 => -0.5,
                    7 => 1.0,
                    8 => -1.0,
                    9 => 1e-3,
                    _ => ((r >> 8) % 2001) as f64 / 100.0 - 10.0 + ((r >> 20) % 7) as f64 * 1e-9,
                }
            };
            let raw: Vec<f64> = (0..p.len()).map(|_| val(rnd())).collect();
            // order on the same values with a heavier diagonal (a matrix the pick always finishes); the
            // factorization below runs on the raw ones, which cancel and leave a singular pivot
            let mut ord_vals = raw.clone();
            for (h, &(r, c)) in p.pos.iter().enumerate() {
                if h > 0 && r == c {
                    ord_vals[h] += 3.0;
                }
            }
            let mut lu: SparseLu<f64> = SparseLu::new(n, &p);
            if lu.order(&ord_vals).is_err() {
                refused += 1;
                continue;
            }
            let mut rinv = vec![0; n];
            let mut cinv = vec![0; n];
            for k in 0..n {
                rinv[lu.rperm[k]] = k;
                cinv[lu.cperm[k]] = k;
            }
            let want = symbolic_fill_reference(n, &lu.inp, &lu.rperm, &lu.cperm);
            assert_eq!((&lu.rowptr, &lu.cols, &lu.diag), (&want.0, &want.1, &want.2), "case {case}: order() uses the worklist fill");
            let got = symbolic_fill(n, &lu.inp, &rinv, &cinv);
            assert_eq!((&got.0, &got.1, &got.2), (&want.0, &want.1, &want.2), "case {case}: rowptr/cols/diag");
            if lu.numeric(&raw).is_err() {
                singular += 1;
            }
            compared += 1;
        }
        assert!(compared >= 300, "only {compared} of the 360 random matrices ordered");
        assert!(singular >= 1, "the corpus must hold singular factorizations of an ordered pattern, found {singular}");
        eprintln!("random patterns: {compared} compared, {singular} singular factorizations, {refused} with no usable pivot");
    }
}
