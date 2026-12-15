//! Hostile-file regression for the EasyEDA Pro V3 importer, from the N1 fuzz run (`easyeda_v3` target).
//!
//! A 518-byte `.epro2` whose unmatched symbol ("FOO", reference U1) has two numbered pins on one side, the second
//! at a huge y coordinate (the test writes the zip stored, 1,185 bytes; the deflated fuzzer artifact is 518 bytes).
//! The generic box that keeps an unmatched part draws a filler slot for every grid row between the outermost pins
//! on a side. At 3,000,000 grid rows this project made the importer build 3,000,001 slots (about 100 MB); the
//! fuzzer's 1e30 input (the same project with `"y":1e30`) saturates the coordinate to `i64::MIN`, asks for 9.2e15
//! slots and hit the 1 GiB out-of-memory limit at 768 MB in one Vec allocation
//! (`oom-abbcd897d2e0f58601d2ebda8a5ca678287eb6a7`, recorded with the item).
//!
//! Run: cargo test -p bs-import --test hostile_n1_easyeda_v3 --release -- --nocapture
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

struct Count;
static CUR: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let c = CUR.fetch_add(l.size(), SeqCst) + l.size();
        PEAK.fetch_max(c, SeqCst);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CUR.fetch_sub(l.size(), SeqCst);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if n > l.size() {
            let c = CUR.fetch_add(n - l.size(), SeqCst) + n - l.size();
            PEAK.fetch_max(c, SeqCst);
        } else {
            CUR.fetch_sub(l.size() - n, SeqCst);
        }
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static A: Count = Count;

fn opts() -> bs_import::Options {
    bs_import::Options { add_supplies: true, flat: false, schematic: None }
}

/// Minimal stored (no compression) zip writer, the same bytes the fuzzer saw.
fn zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    fn crc32(b: &[u8]) -> u32 {
        let mut c: u32 = 0xffff_ffff;
        for &x in b {
            c ^= x as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    let mut out = Vec::new();
    let mut cd = Vec::new();
    for (n, d) in entries {
        let off = out.len() as u32;
        let crc = crc32(d);
        let mut h = vec![0x50, 0x4b, 0x03, 0x04, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        h.extend(crc.to_le_bytes());
        h.extend((d.len() as u32).to_le_bytes());
        h.extend((d.len() as u32).to_le_bytes());
        h.extend((n.len() as u16).to_le_bytes());
        h.extend(0u16.to_le_bytes());
        out.extend(&h);
        out.extend(n.as_bytes());
        out.extend(d);
        let mut c = vec![0x50, 0x4b, 0x01, 0x02, 20, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        c.extend(crc.to_le_bytes());
        c.extend((d.len() as u32).to_le_bytes());
        c.extend((d.len() as u32).to_le_bytes());
        c.extend((n.len() as u16).to_le_bytes());
        c.extend([0u8; 12]);
        c.extend(off.to_le_bytes());
        c.extend(n.as_bytes());
        cd.extend(c);
    }
    let cd_off = out.len() as u32;
    out.extend(&cd);
    let mut e = vec![0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0];
    e.extend((entries.len() as u16).to_le_bytes());
    e.extend((entries.len() as u16).to_le_bytes());
    e.extend((cd.len() as u32).to_le_bytes());
    e.extend(cd_off.to_le_bytes());
    e.extend(0u16.to_le_bytes());
    out.extend(e);
    out
}

/// The hostile project: one unmatched symbol "FOO" placed as U1; pin 1 at y = 0 and pin 2 at `pin_y` (EasyEDA
/// units, y down), both on the left side after the default rotation.
fn hostile_epro2(pin_y: &str) -> Vec<u8> {
    let mut log = String::new();
    for l in [
        r#"{"type":"DOCHEAD"}||{"docType":"SYMBOL","uuid":"s"}|"#,
        r#"{"type":"META","id":"m","ticket":1}||{"title":"FOO","docType":2}|"#,
        r#"{"type":"PIN","id":"a","ticket":1}||{"x":0,"y":0,"partId":""}|"#,
        r#"{"type":"ATTR","id":"an","ticket":1}||{"parentId":"a","key":"NUMBER","value":"1"}|"#,
    ] {
        log.push_str(l);
        log.push('\n');
    }
    log.push_str(&format!(r#"{{"type":"PIN","id":"b","ticket":1}}||{{"x":0,"y":{pin_y},"partId":""}}|"#));
    log.push('\n');
    for l in [
        r#"{"type":"ATTR","id":"bn","ticket":1}||{"parentId":"b","key":"NUMBER","value":"2"}|"#,
        r#"{"type":"DOCHEAD"}||{"docType":"DEVICE","uuid":"d"}|"#,
        r#"{"type":"META","id":"m","ticket":1}||{"title":"FOO","attributes":{"Symbol":"s"}}|"#,
        r#"{"type":"DOCHEAD"}||{"docType":"SCH","uuid":"sch"}|"#,
        r#"{"type":"DOCHEAD"}||{"docType":"SCH_PAGE","uuid":"u"}|"#,
        r#"{"type":"META","id":"m","ticket":1}||{"title":"P1","schematic":"sch"}|"#,
        r#"{"type":"COMPONENT","id":"c","ticket":1}||{"x":0,"y":0}|"#,
        r#"{"type":"ATTR","id":"a1","ticket":1}||{"parentId":"c","key":"Device","value":"d"}|"#,
        r#"{"type":"ATTR","id":"a2","ticket":1}||{"parentId":"c","key":"Designator","value":"U1"}|"#,
    ] {
        log.push_str(l);
        log.push('\n');
    }
    zip(&[("project2.json".into(), b"{}".to_vec()), ("doc/all.epru".into(), log.into_bytes())])
}

#[test]
fn box_pins_far_apart_do_not_build_a_slot_per_grid_row() {
    // 3e7 units = 3,000,000 grid rows between the pins: the old code builds 3,000,001 slots and peaks near
    // 100 MB, small enough that the failing side of this test stays bounded. The fuzzer's 1e30 coordinate is the
    // same code path with 9.2e15 rows (the recorded OOM artifact).
    let f = hostile_epro2("30000000");
    let before = CUR.load(SeqCst);
    PEAK.store(before, SeqCst);
    let t = std::time::Instant::now();
    let r = bs_import::import("hostile.epro2", &f, &bs_import::MemFiles::default(), &opts());
    let (mb, s) = ((PEAK.load(SeqCst) - before) as f64 / 1048576.0, t.elapsed().as_secs_f64());
    println!("EasyEDA v3 hostile box: file {} bytes, peak heap {mb:.1} MB, {s:.2} s, ok={}", f.len(), r.is_ok());
    assert!(
        r.is_ok(),
        "an unmatched two-pin part is imported as a box, not refused: {:?}",
        r.err().map(|d| d.iter().map(|x| x.message.clone()).collect::<Vec<_>>())
    );
    assert!(mb < 4.0 * f.len() as f64 / 1048576.0 + 16.0, "peak heap {mb} MB for a {} byte file", f.len());
    assert!(s < 5.0, "{s} s");
}
