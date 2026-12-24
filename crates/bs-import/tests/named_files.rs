//! Files a project names are read from this PC or from the project's own folder's PC only (`src/local.rs`): a name that leads to another
//! computer is not looked up at all. Looking up a computer that does not exist takes Windows more than a second, and that is what is
//! measured. The host names here are made up.

#[path = "subckt_files/mod.rs"]
mod subckt_files;

use bs_import::{import, DirFiles, Files, MemFiles, Options};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use subckt_files::*;

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bs-named-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("sub")).unwrap();
    d
}

/// The shortest of three imports, each with a host name of its own: Windows remembers a name it could not find.
fn fastest(dir: &Path, file: &str, text: impl Fn(&str) -> String, tag: &str) -> Duration {
    let one = |k: usize| {
        let t = Instant::now();
        let _ = import(file, text(&format!("no-such-pc-{tag}{k}-{}", std::process::id())).as_bytes(), &DirFiles { root: dir.to_path_buf() }, &Options::default());
        t.elapsed()
    };
    (0..3).map(one).min().unwrap()
}

#[test]
fn a_file_on_a_computer_the_project_names_is_not_looked_up() {
    let dir = folder("host");
    let (asc, asy) = ltspice(SWITCH, &[1, 2, 3], &[0, 1, 2]);
    std::fs::write(dir.join("my.asy"), &asy).unwrap();
    let sheet = |f: &str| {
        let e = "(effects (font (size 1.27 1.27)))";
        format!("(kicad_sch (version 20231120) (generator \"eeschema\") (uuid \"0\") (paper \"A4\") (lib_symbols) (sheet (at 50.8 50.8) (size 20.32 20.32) (uuid \"1\") (property \"Sheetname\" \"s\" (at 0 0 0) {e}) (property \"Sheetfile\" \"{f}\" (at 0 0 0) {e})) (sheet_instances (path \"/\" (page \"1\"))))")
    };
    let limit = Duration::from_secs(1);
    let cases: [(&str, &str, Box<dyn Fn(&str) -> String>); 6] = [
        ("a KiCad model library", "t.kicad_sch", Box::new(|h| kicad(SWITCH, &format!("\\\\\\\\{h}\\\\share\\\\my.lib"), "1=1 2=2 3=3"))),
        ("the same with slashes", "t.kicad_sch", Box::new(|h| kicad(SWITCH, &format!("//{h}/share/my.lib"), "1=1 2=2 3=3"))),
        ("a KiCad sheet", "t.kicad_sch", Box::new(move |h| sheet(&format!("//{h}/share/s.kicad_sch")))),
        ("an LTspice .lib line", "t.asc", Box::new({ let a = asc.clone(); move |h| a.replace("my.lib", &format!("\\\\{h}\\share\\my.lib")) })),
        ("an LTspice .include line", "t.asc", Box::new({ let a = asc.clone(); move |h| a.replace(".lib my.lib", &format!(".include \"\\\\{h}\\share\\my.lib\"")) })),
        ("an LTspice symbol", "t.asc", Box::new(move |h| asc.replace("SYMBOL my ", &format!("SYMBOL \\\\{h}\\share\\my ")))),
    ];
    let mut slow = vec![];
    for (k, (what, file, text)) in cases.iter().enumerate() {
        let t = fastest(&dir, file, text, &k.to_string());
        println!("{what}: {t:?}");
        if t > limit {
            slow.push(format!("{what}: {t:?}"));
        }
    }
    assert!(slow.is_empty(), "the name was looked up: {slow:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn names_on_this_pc_are_read_as_before() {
    let dir = folder("here");
    std::fs::write(dir.join("my.lib"), "beside").unwrap();
    std::fs::write(dir.join("sub").join("my.lib"), "below").unwrap();
    let f = DirFiles { root: dir.join("sub") };
    let abs = dir.join("my.lib").display().to_string();
    for (name, want) in [("my.lib", "below"), ("../my.lib", "beside"), (r"..\my.lib", "beside"), (abs.as_str(), "beside"), ("./x/../my.lib", "below"), ("other/my.lib", "below")] {
        assert_eq!(f.read(name).as_deref(), Some(want.as_bytes()), "{name}");
    }
    // the file of that name in the folder is still taken
    assert_eq!(f.read(r"\\no-such-pc\share\my.lib").as_deref(), Some(&b"below"[..]));
    for name in ["NUL", "sub/con.lib", "CON", "sub/CON", "missing.lib", ""] {
        assert_eq!(f.read(name), None, "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(windows)]
#[test]
fn a_link_is_read_and_its_place_is_checked() {
    use std::os::windows::process::CommandExt;
    let dir = folder("link");
    std::fs::write(dir.join("sub").join("my.lib"), "below").unwrap();
    let link = |kind: &str, name: &str, to: &str| std::process::Command::new("cmd").args(["/c", "mklink", kind]).arg(dir.join(name)).arg(to).creation_flags(0x0800_0000).output().is_ok_and(|o| o.status.success());
    let f = DirFiles { root: dir.clone() };
    assert!(link("/J", "here", &dir.join("sub").display().to_string()));
    assert_eq!(f.read("here/my.lib").as_deref(), Some(&b"below"[..]), "a link to a folder of this PC");
    // a symbolic link needs a right not every account has
    if link("/D", "there", &format!(r"\\no-such-pc-link-{}\share", std::process::id())) {
        let t = Instant::now();
        assert_eq!((f.read("there/x.lib"), f.read_inside("there/x.lib")), (None, None));
        println!("a link to another computer: {:?}", t.elapsed());
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}, the link was followed", t.elapsed());
    } else {
        println!("no right to make a symbolic link: only the junction is checked");
    }
    for l in ["here", "there"] {
        let _ = std::fs::remove_dir(dir.join(l));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

struct Rng(u64);
impl Rng {
    fn n(&mut self, m: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % m.max(1)
    }
    fn of<'a>(&mut self, v: &[&'a str]) -> &'a str {
        v[self.n(v.len())]
    }
    /// A few words of `v`, or `s` with some of them put in, taken out or doubled.
    fn text(&mut self, s: &str, v: &[&str]) -> String {
        if self.n(4) == 0 {
            return (0..self.n(30)).map(|_| self.of(v)).collect();
        }
        let mut b: Vec<char> = s.chars().collect();
        for _ in 0..1 + self.n(6) {
            let (at, w) = (self.n(b.len() + 1), self.of(v));
            match self.n(3) {
                0 if at < b.len() => drop(b.remove(at)),
                1 if at < b.len() => {
                    let c = b[at..(at + self.n(12)).min(b.len())].to_vec();
                    b.splice(at..at, c);
                }
                _ => drop(b.splice(at..at, w.chars())),
            }
        }
        b.into_iter().collect()
    }
}

/// Random library texts, pin maps and library names through both importers: no panic, and nothing outside the folder is read by the KiCad
/// pin map. An import that stands still for a minute fails the test and is named. `BS_RANDOM_RUNS` (default 1,500) and `BS_RANDOM_SEED` for a
/// longer run.
#[test]
fn random_libraries_and_names_never_panic_or_leave_the_folder() {
    let (now, at) = std::sync::mpsc::channel();
    let work = std::thread::spawn(move || random_imports(&now));
    let mut last = String::from("the first");
    loop {
        match at.recv_timeout(Duration::from_secs(60)) {
            Ok(case) => last = case,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("no end after 60 s: {last}"),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    if let Err(e) = work.join() {
        std::panic::resume_unwind(e);
    }
}

fn random_imports(now: &std::sync::mpsc::Sender<String>) {
    const T: &[&str] = &[".subckt ", ".SUBCKT", "MYPART", " 1 2 3", " d g s", "\n", "\n+ ", "\r\n", ".ends", "* ", "; ", "$", "PARAMS:", "{", "}", "=", "\"", ".include my.lib\n", " ", "\t", "\u{0}", "\u{feff}", "Ω", "99999999999999999999", "R1 1 0 1k\n", "X1 1 2 3 MYPART\n"];
    const P: &[&str] = &["1", "2", "3", "4", "0", "-1", "99999999999999999999", "=", " ", "d", "1=1", "2=2", "1=~", "~", ",", "\t", "Ω"];
    const N: &[&str] = &["my.lib", "sub", "secret.lib", "out", "in", "..", "...", ".. ", ".", "/", "\\", "//", "C:", ":", "::$DATA", "~", "${KIPRJMOD}/", "${X}", "NUL", "CON", "\\\\?\\", "\\\\.\\", " ", "\u{0}", "Ω", "*", "MY.LIB"];
    let env = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let (runs, seed) = (env("BS_RANDOM_RUNS", 1500), env("BS_RANDOM_SEED", 1));
    let base = folder("random");
    let inside = base.join("in");
    for d in ["in/sub", "out"] {
        std::fs::create_dir_all(base.join(d)).unwrap();
    }
    let good = lib("MYPART", &["1", "2", "3"]);
    for p in ["in/my.lib", "in/sub/my.lib"] {
        std::fs::write(base.join(p), &good).unwrap();
    }
    for p in ["out/secret.lib", "secret.lib", "out/my.lib"] {
        std::fs::write(base.join(p), "SECRET").unwrap();
    }
    let disk = DirFiles { root: inside.clone() };
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let names = [base.join("out").join("secret.lib").display().to_string(), inside.join("my.lib").display().to_string(), "sub/../my.lib".into()];
    let mut read = 0;
    for run in 0..runs {
        let (l, m) = (r.text(&good, T), r.text("1=1 2=2 3=3", P));
        let pick = r.n(6);
        let n = names.get(pick).map(|s| r.text(s, N)).unwrap_or("my.lib".into());
        let _ = now.send(format!("seed {seed}, run {run}: name {n:?}"));
        if let Some(b) = disk.read_inside(&n) {
            read += 1;
            assert_ne!(b, b"SECRET", "{n:?} was read outside the folder (seed {seed}, run {run})");
        }
        let _ = now.send(format!("seed {seed}, run {run}: library {l:?}, pins {m:?}, name {n:?}"));
        let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let sch = kicad(SWITCH, &q(&n), &q(&m));
            let (asc, asy) = ltspice(SWITCH, &[1, 2, 3], &[0, 1, 2]);
            let mut f = MemFiles::default();
            for (k, v) in [("my.lib", &l), (n.as_str(), &l), ("my.asy", &asy)] {
                f.insert(k, v.clone().into_bytes());
            }
            for (name, text, files) in [("t.kicad_sch", &sch, &f as &dyn Files), ("t.kicad_sch", &sch, &disk), ("t.asc", &asc.replace("my.lib", &n.replace(['\n', '\r'], " ")), &f)] {
                let _ = import(name, text.as_bytes(), files, &Options::default());
            }
        }));
        assert!(done.is_ok(), "seed {seed}, run {run}: library {l:?}, pins {m:?}, name {n:?}");
    }
    assert!(read > runs / 10, "only {read} of {runs} names were read inside the folder, the test says little");
    let _ = std::fs::remove_dir_all(&base);
}
