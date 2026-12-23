//! Dev helper: what MOSFET parameters cost in the live engine, by CPU time (not wall time, so a busy PC does not count).
//! usage: mos_cap_cost <file.bsc> --sim SECONDS [--runs 5] --var NAME=JSON [--var NAME=JSON]...
//! Each variant sets its JSON object on every level 1 MOSFET of the circuit (`null` removes a parameter, `{}` is the file
//! as it is). The variants run in turn, `runs` times each, over the same simulated time. One line per run: accepted steps,
//! rejected steps, Newton iterations, CPU milliseconds, microseconds per iteration. At the end the median of each variant
//! against the first.
use serde_json::Value;

/// CPU seconds this thread has used.
#[cfg(windows)]
fn cpu() -> f64 {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> isize;
        fn GetThreadTimes(h: isize, created: *mut u64, exited: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    }
    let (mut c, mut e, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
    // SAFETY: the pseudo handle of this thread is always valid, and the four FILETIMEs are 8 bytes each
    let ok = unsafe { GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) };
    assert!(ok != 0, "GetThreadTimes failed");
    (k + u) as f64 * 1e-7
}
/// CPU seconds this process has used (user and system, from /proc in 1/100 s).
#[cfg(not(windows))]
fn cpu() -> f64 {
    let s = std::fs::read_to_string("/proc/self/stat").expect("CPU time needs Windows or /proc");
    let f: Vec<&str> = s[s.rfind(')').unwrap() + 2..].split(' ').collect();
    (f[11].parse::<f64>().unwrap() + f[12].parse::<f64>().unwrap()) / 100.0
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    (v[(v.len() - 1) / 2] + v[v.len() / 2]) / 2.0
}

fn main() {
    let (mut file, mut sim, mut runs, mut vars) = (String::new(), 0.0, 5usize, Vec::<(String, Value)>::new());
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--sim" => sim = it.next().unwrap().parse().unwrap(),
            "--runs" => runs = it.next().unwrap().parse().unwrap(),
            "--var" => {
                let v = it.next().unwrap();
                let (n, j) = v.split_once('=').expect("--var NAME=JSON");
                vars.push((n.into(), serde_json::from_str(j).expect("JSON object")));
            }
            _ => file = a,
        }
    }
    assert!(sim > 0.0 && !vars.is_empty(), "give --sim SECONDS and one --var NAME=JSON");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let mut count = 0;
    let circuits: Vec<_> = vars
        .iter()
        .map(|(_, set)| {
            let mut d = doc.clone();
            count = 0;
            for p in d["parts"].as_array_mut().unwrap() {
                if !matches!(p["type"].as_str(), Some("nmos" | "pmos")) || p["p"]["level"].as_f64().unwrap_or(1.0) != 1.0 {
                    continue;
                }
                count += 1;
                for (k, v) in set.as_object().expect("JSON object") {
                    if v.is_null() {
                        p["p"].as_object_mut().unwrap().remove(k);
                    } else {
                        p["p"][k] = v.clone();
                    }
                }
            }
            bs_engine::load(&d.to_string()).expect("circuit loads")
        })
        .collect();
    println!("{file}: {count} MOSFETs, {sim} s simulated, {runs} runs each");
    let mut rows: Vec<Vec<[f64; 4]>> = vec![Vec::new(); vars.len()];
    for r in 0..runs {
        for (i, c) in circuits.iter().enumerate() {
            let mut l = bs_engine::Live::new(c).expect("live run starts");
            let (t0, mut steps, mut rej, mut iters) = (cpu(), 0u64, 0u64, 0u64);
            while l.frame().t < sim * (1.0 - 1e-12) {
                let rep = l.advance((sim / 200.0).min(sim - l.frame().t), 1e9);
                steps += rep.steps as u64;
                rej += rep.rejected as u64;
                assert!(!rep.stopped, "{} stopped: {:?}", vars[i].0, rep.diags);
            }
            iters += l.newton_iterations();
            let ms = (cpu() - t0) * 1e3;
            println!("{:3} {:14} steps {steps:8} rejected {rej:7} iterations {iters:9} cpu {ms:8.1} ms  {:6.3} us/iteration", r + 1, vars[i].0, ms * 1e3 / iters as f64);
            rows[i].push([steps as f64, rej as f64, iters as f64, ms]);
        }
    }
    let med = |i: usize, k: usize| median(rows[i].iter().map(|r| r[k]).collect());
    let low = |i: usize| rows[i].iter().map(|r| r[3]).fold(f64::INFINITY, f64::min);
    let pc = |x: f64, y: f64| 100.0 * (x / y - 1.0);
    for (i, (n, _)) in vars.iter().enumerate() {
        println!(
            "median {n:14} steps {:8} ({:+6.1} %) rejected {:7} iterations {:9} ({:+6.1} %) cpu {:8.1} ms ({:+6.1} %), lowest {:8.1} ms ({:+6.1} %)",
            med(i, 0), pc(med(i, 0), med(0, 0)), med(i, 1), med(i, 2), pc(med(i, 2), med(0, 2)), med(i, 3), pc(med(i, 3), med(0, 3)), low(i), pc(low(i), low(0)),
        );
    }
}
