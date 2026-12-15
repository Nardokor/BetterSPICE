//! Hostile-file regressions for the Altium schematic reader: a wire or polyline record that states a vertex count
//! but supplies no coordinates must not make the reader invent vertices at (0, 0). Memory and time stay in
//! proportion to the file, and a record's vertices are exactly the coordinates it carries.
//! Run: cargo test -p bs-import --test hostile_n1_altium --release -- --nocapture
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Mutex;

struct Count;
static CUR: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let c = CUR.fetch_add(l.size(), SeqCst) + l.size();
        PEAK.fetch_max(c, SeqCst);
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CUR.fetch_sub(l.size(), SeqCst);
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if n > l.size() {
            let c = CUR.fetch_add(n - l.size(), SeqCst) + n - l.size();
            PEAK.fetch_max(c, SeqCst);
        } else {
            CUR.fetch_sub(l.size() - n, SeqCst);
        }
        System.realloc(p, l, n)
    }
}
#[global_allocator]
static A: Count = Count;
fn reset() {
    PEAK.store(CUR.load(SeqCst), SeqCst);
}
fn peak_mb() -> f64 {
    PEAK.load(SeqCst) as f64 / 1048576.0
}
/// Peak-heap measurements share one counter: the tests of this file run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

// ---- a small, well-formed OLE2 compound file (v3) whose FileHeader stream lives in the mini stream (as MS-CFB
// says for streams under the 4096-byte cutoff); built here so the test needs no fixture on disk.
const SS: usize = 512;
const MINI: usize = 64;
const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
const FREESECT: u32 = 0xFFFF_FFFF;
const FATSECT: u32 = 0xFFFF_FFFD;
const NOSTREAM: u32 = 0xFFFF_FFFF;

fn entry(name: &str, kind: u8, start: u32, size: u32) -> [u8; 128] {
    let mut e = [0u8; 128];
    let u: Vec<u16> = name.encode_utf16().collect();
    for (k, c) in u.iter().enumerate() {
        e[2 * k..2 * k + 2].copy_from_slice(&c.to_le_bytes());
    }
    e[0x40..0x42].copy_from_slice(&(((u.len() + 1) * 2) as u16).to_le_bytes());
    e[0x42] = kind;
    e[0x44..0x48].copy_from_slice(&NOSTREAM.to_le_bytes());
    e[0x48..0x4C].copy_from_slice(&NOSTREAM.to_le_bytes());
    e[0x4C..0x50].copy_from_slice(&NOSTREAM.to_le_bytes());
    e[0x74..0x78].copy_from_slice(&start.to_le_bytes());
    e[0x78..0x7C].copy_from_slice(&size.to_le_bytes());
    e
}

fn cfb_mini(stream: &[u8]) -> Vec<u8> {
    assert!(!stream.is_empty() && stream.len() < 4096, "the mini-stream builder is for streams under the cutoff");
    let nmini = stream.len().div_ceil(MINI);
    let mut mini = vec![0u8; nmini * MINI];
    mini[..stream.len()].copy_from_slice(stream);
    let minifat: Vec<u8> = (0..nmini as u32).flat_map(|k| (if k + 1 == nmini as u32 { ENDOFCHAIN } else { k + 1 }).to_le_bytes()).collect();
    let mut sectors: Vec<Vec<u8>> = Vec::new();
    let mut fat: Vec<u32> = Vec::new();
    let put = |data: &[u8], sectors: &mut Vec<Vec<u8>>, fat: &mut Vec<u32>| -> u32 {
        let first = sectors.len() as u32;
        let n = data.len().div_ceil(SS);
        for k in 0..n {
            let mut s = vec![0u8; SS];
            let (a, b) = (k * SS, ((k + 1) * SS).min(data.len()));
            s[..b - a].copy_from_slice(&data[a..b]);
            sectors.push(s);
            fat.push(if k + 1 == n { ENDOFCHAIN } else { first + k as u32 + 1 });
        }
        first
    };
    let mini_start = put(&mini, &mut sectors, &mut fat);
    let mf_start = put(&minifat, &mut sectors, &mut fat);
    let mut dir = Vec::new();
    // root entry: child 1, start/size of the mini stream
    let mut root = entry("Root Entry", 5, mini_start, mini.len() as u32);
    root[0x4C..0x50].copy_from_slice(&1u32.to_le_bytes());
    dir.extend_from_slice(&root);
    dir.extend_from_slice(&entry("FileHeader", 2, 0, stream.len() as u32));
    let dir_start = put(&dir, &mut sectors, &mut fat);
    let mut fat_sectors = 1usize;
    while fat_sectors * 128 < sectors.len() + fat_sectors {
        fat_sectors += 1;
    }
    assert!(fat_sectors <= 109);
    let fat_first = sectors.len() as u32;
    for _ in 0..fat_sectors {
        fat.push(FATSECT);
    }
    fat.resize(fat_sectors * 128, FREESECT);
    let mut fs: Vec<u8> = fat.iter().flat_map(|v| v.to_le_bytes()).collect();
    fs.truncate(fat_sectors * SS);
    let mut h = vec![0u8; SS];
    h[..8].copy_from_slice(&bs_import::cfb::SIGNATURE);
    h[0x18..0x1A].copy_from_slice(&0x3Eu16.to_le_bytes());
    h[0x1A..0x1C].copy_from_slice(&3u16.to_le_bytes());
    h[0x1C..0x1E].copy_from_slice(&0xFFFEu16.to_le_bytes());
    h[0x1E..0x20].copy_from_slice(&9u16.to_le_bytes());
    h[0x20..0x22].copy_from_slice(&6u16.to_le_bytes());
    h[0x2C..0x30].copy_from_slice(&(fat_sectors as u32).to_le_bytes());
    h[0x30..0x34].copy_from_slice(&dir_start.to_le_bytes());
    h[0x38..0x3C].copy_from_slice(&4096u32.to_le_bytes());
    h[0x3C..0x40].copy_from_slice(&mf_start.to_le_bytes());
    h[0x40..0x44].copy_from_slice(&(minifat.len().div_ceil(SS) as u32).to_le_bytes());
    h[0x44..0x48].copy_from_slice(&ENDOFCHAIN.to_le_bytes());
    for k in 0..109 {
        let v = if k < fat_sectors { fat_first + k as u32 } else { FREESECT };
        h[0x4C + 4 * k..0x50 + 4 * k].copy_from_slice(&v.to_le_bytes());
    }
    let mut out = h;
    for s in sectors {
        out.extend_from_slice(&s);
    }
    out.extend_from_slice(&fs);
    out
}

/// A binary `.SchDoc` whose FileHeader holds the header record, a sheet, and the given property records.
fn schdoc(recs: &[&str]) -> Vec<u8> {
    let mut stream = Vec::new();
    let mut put = |t: &str| {
        let mut b = t.as_bytes().to_vec();
        b.push(0);
        stream.extend_from_slice(&(b.len() as u32).to_le_bytes());
        stream.extend_from_slice(&b);
    };
    put("|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0|WEIGHT=1");
    put("|RECORD=31|SHEETSTYLE=0|FONTIDCOUNT=1|SIZE1=10");
    for r in recs {
        put(r);
    }
    cfb_mini(&stream)
}

#[test]
fn altium_wire_record_claiming_locations_without_coordinates_invents_nothing() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // 20 records, 33 bytes each, stating 100000 vertices apiece and carrying no Xk/Yk coordinates at all
    let recs: Vec<&str> = vec!["|RECORD=27|LOCATIONCOUNT=100000"; 20];
    let f = schdoc(&recs);
    reset();
    let t = std::time::Instant::now();
    let r = bs_import::altium::read("evil.SchDoc", &f, &bs_import::MemFiles::default());
    let (mb, s) = (peak_mb(), t.elapsed().as_secs_f64());
    let ir = r.expect("a wire record without coordinates leaves an empty schematic, not an error");
    println!("Altium wire record: file {} bytes, peak heap {mb:.1} MB, {s:.2} s, wires {}", f.len(), ir.wires.len());
    assert!(ir.wires.is_empty(), "a record stating 100000 locations and supplying no coordinates invented {} wires", ir.wires.len());
    assert!(mb < 4.0 * f.len() as f64 / 1048576.0 + 16.0, "peak heap {mb} MB for a {} KB file", f.len() / 1024);
    assert!(s < 5.0, "{s} s");
}

#[test]
fn altium_polyline_record_claiming_locations_without_coordinates_is_bounded() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // 20 records stating 10000 vertices apiece and carrying no coordinates: on the old reader 20 x 10000 points
    // were drawn as polylines (about 40 MB of heap for a 3 KB file, tens of MB more in the document)
    let recs: Vec<&str> = vec!["|RECORD=6|LOCATIONCOUNT=10000"; 20];
    let f = schdoc(&recs);
    reset();
    let t = std::time::Instant::now();
    let r = bs_import::import("evil.SchDoc", &f, &bs_import::MemFiles::default(), &bs_import::Options { add_supplies: true, flat: false, schematic: None });
    let (mb, s) = (peak_mb(), t.elapsed().as_secs_f64());
    assert!(r.is_ok(), "a polyline record without coordinates leaves an empty schematic, not an error: {:?}", r.err().map(|d| d.iter().map(|x| x.message.clone()).collect::<Vec<_>>()));
    println!("Altium polyline record: file {} bytes, peak heap {mb:.1} MB, {s:.2} s", f.len());
    assert!(mb < 4.0 * f.len() as f64 / 1048576.0 + 16.0, "peak heap {mb} MB for a {} KB file", f.len() / 1024);
    assert!(s < 10.0, "{s} s");
}

#[test]
fn wire_vertices_are_the_coordinates_the_record_supplies() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // a real record: three vertices, two segments
    let whole = schdoc(&["|RECORD=27|LOCATIONCOUNT=3|X1=0|Y1=0|X2=10|Y2=0|X3=20|Y3=0"]);
    let ir = bs_import::altium::read("wire.SchDoc", &whole, &bs_import::MemFiles::default()).unwrap();
    assert_eq!(ir.wires.len(), 2);
    // a damaged count: the record supplies two vertices, so it is one segment, not 99999 at (0, 0)
    let cut = schdoc(&["|RECORD=27|LOCATIONCOUNT=100000|X1=0|Y1=0|X2=10|Y2=0"]);
    let ir = bs_import::altium::read("cut.SchDoc", &cut, &bs_import::MemFiles::default()).unwrap();
    assert_eq!(ir.wires.len(), 1, "only the vertices the record supplies");
}

#[test]
fn a_vertex_at_the_sheet_origin_may_leave_its_zero_coordinates_out() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // a missing Xk or Yk reads as 0, so a wire that starts at, passes through or ends at (0, 0) keeps that vertex
    for (rec, wires) in [
        ("|RECORD=27|LOCATIONCOUNT=2|X2=10", 1),
        ("|RECORD=27|LOCATIONCOUNT=3|X1=10|Y3=10", 2),
        ("|RECORD=27|LOCATIONCOUNT=3|X1=20|Y1=10|X2=10", 2),
    ] {
        let ir = bs_import::altium::read("origin.SchDoc", &schdoc(&[rec]), &bs_import::MemFiles::default()).unwrap();
        assert_eq!(ir.wires.len(), wires, "{rec}");
    }
}
