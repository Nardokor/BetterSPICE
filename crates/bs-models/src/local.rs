//! Finding a file that a circuit or a model text names. Both can come from anyone, so the name is looked at before the file
//! system sees it: a file is read only from this PC, or from the computer that the circuit's folder or a model folder of the
//! user lies on. `p.lib`, `.include`, `.lib` and state tables go through [`resolve`], and the export's own lookup in `bs-verify`. The same rule as `bs-import/src/local.rs`.

use std::path::{Path, PathBuf};

/// Where a name leads, by its text alone.
#[derive(Debug, PartialEq)]
enum Place {
    /// A relative name, or a drive or folder of this PC.
    Here,
    /// Another computer: `\\host\share`, `\\?\UNC\host\share`.
    Host(String),
    /// A device, a web address or a volume without a drive letter.
    Other,
}

fn place(name: &str) -> Place {
    let n = name.replace('\\', "/");
    // a scheme has two letters or more: `C://parts` is a drive
    if n.split_once("://").is_some_and(|(s, _)| s.len() > 1 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))) {
        return Place::Other;
    }
    let verbatim = n.strip_prefix("//?/").or_else(|| n.strip_prefix("/??/"));
    if let Some(v) = verbatim {
        return match v.get(..4) {
            Some(u) if u.eq_ignore_ascii_case("UNC/") => host(&v[4..]),
            _ if v.as_bytes().get(1) == Some(&b':') => Place::Here,
            _ => Place::Other,
        };
    }
    match n.strip_prefix("//") {
        Some(r) if r.starts_with("./") || r == "." || r == "?" => Place::Other,
        Some(r) => host(r),
        None => Place::Here,
    }
}

fn host(rest: &str) -> Place {
    match rest.split('/').find(|s| !s.is_empty()) {
        Some(h) => Place::Host(h.to_string()),
        None => Place::Other,
    }
}

/// A name Windows keeps for a device, with any extension: `NUL`, `con.lib`, `COM1`.
fn device(part: &str) -> bool {
    let s = part.split(['.', ':']).next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = |p: &str| s.strip_prefix(p).is_some_and(|d| d.chars().count() == 1 && d.chars().all(|c| c.is_ascii_digit() || "¹²³".contains(c)));
    matches!(s.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT")
}

/// The path of the file `name`, as a circuit or model file in the folder `root` writes it, or None when it leads to another computer than
/// this PC and the one of `root`, or to a device. The links on the way are read and not followed, and nothing is opened.
pub fn resolve(root: &Path, name: &str) -> Option<PathBuf> {
    let own = match place(&root.to_string_lossy()) {
        Place::Host(h) => Some(h),
        _ => None,
    };
    let rel = name.replace('\\', "/");
    if !allowed(&rel, own.as_deref()) || (cfg!(windows) && rel.split('/').any(device)) {
        return None;
    }
    if cfg!(not(windows)) {
        return Some(root.join(rel)); // a path is never another computer here
    }
    let base = std::path::absolute(if root.as_os_str().is_empty() { Path::new(".") } else { root }).ok()?;
    // `..`, and the dots and spaces Windows drops, are gone after this: the path is the one that is opened
    let full = std::path::absolute(base.join(rel)).ok()?;
    if !allowed(&full.to_string_lossy(), own.as_deref()) {
        return None;
    }
    // the folder of the project is the user's own choice, whatever it is a link to
    let from = if full.starts_with(&base) { base } else { PathBuf::new() };
    follow(from, &full, own.as_deref(), 32, &link).map(|_| full)
}

fn allowed(name: &str, own: Option<&str>) -> bool {
    match place(name) {
        Place::Here => true,
        Place::Host(h) => own.is_some_and(|o| o.eq_ignore_ascii_case(&h)),
        Place::Other => false,
    }
}

/// Where the link `p` points to, without going there: Ok(None) when it is no link, Err when that cannot be read.
fn link(p: &Path) -> std::io::Result<Option<PathBuf>> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.file_type().is_symlink() => std::fs::read_link(p).map(Some),
        _ => Ok(None), // no link, or not there: then there is nothing to open either
    }
}

/// `full` with every link on the way from `cur` replaced by its target, or None when one leads to a place that is not allowed.
fn follow(mut cur: PathBuf, full: &Path, own: Option<&str>, depth: usize, link: &dyn Fn(&Path) -> std::io::Result<Option<PathBuf>>) -> Option<PathBuf> {
    let rest = full.strip_prefix(&cur).unwrap_or(full).to_path_buf();
    for c in rest.components() {
        cur.push(c);
        if !matches!(c, std::path::Component::Normal(_)) {
            continue; // the drive or the share itself
        }
        let Some(to) = link(&cur).ok()? else { continue };
        let text = to.to_string_lossy().replace('\\', "/");
        if text.get(..11).is_some_and(|v| v.eq_ignore_ascii_case("//?/volume{")) {
            continue; // a disk of this PC mounted in a folder
        }
        if depth == 0 || !allowed(&text, own) {
            return None;
        }
        // go on from the target: a link inside it counts from there
        let next = std::path::absolute(cur.parent()?.join(to)).ok()?;
        cur = follow(PathBuf::new(), &next, own, depth - 1, link)?;
    }
    Some(cur)
}

/// Whether a design in the folders `dirs` can name the file at all: false when it leads to another computer or a device from every one of them.
pub(crate) fn named_here(dirs: &[&Path], name: &str) -> bool {
    dirs.iter().any(|d| resolve(d, name).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFF: &[&str] = &[
        r"\\no-such-pc\share\my.lib", "//no-such-pc/share/my.lib", r"\/no-such-pc\share\my.lib", r"\\\no-such-pc\share\my.lib", r"\\?\UNC\no-such-pc\share\my.lib",
        r"\\?\unc\no-such-pc\share\my.lib", r"\??\UNC\no-such-pc\share\my.lib", r"\\?\GLOBALROOT\Device\Mup\no-such-pc\share\my.lib", r"\\.\pipe\x", r"\\.\UNC\no-such-pc\share\my.lib",
        r"\\no-such-pc@80\share\my.lib", "http://no-such-pc/my.lib", "file://no-such-pc/share/my.lib", "smb://no-such-pc/my.lib", r"\\", "//",
    ];

    #[test]
    fn a_name_that_leads_off_this_pc_has_no_path() {
        for root in ["", ".", "parts", r"C:\work", "/home/me/work"] {
            for n in OFF {
                assert_eq!(resolve(Path::new(root), n), None, "{n} in {root:?}");
            }
        }
    }

    #[test]
    fn names_on_this_pc_keep_their_path() {
        for n in ["my.lib", r"sub\my.lib", "../lib/my.lib", "C:/LTspice/lib/sub/my.lib", "C://parts/my.lib", r"\\?\C:\parts\my.lib", "/opt/lib/my.lib", "a://b"] {
            assert!(resolve(Path::new("work"), n).is_some(), "{n}");
        }
    }

    #[test]
    fn a_project_on_another_pc_reads_its_own_pc_only() {
        for root in [r"\\nas\work\amp", r"\\?\UNC\nas\work\amp"] {
            for n in ["my.lib", r"sub\my.lib", "../lib/my.lib", r"\\nas\libs\my.lib", "//NAS/libs/my.lib"] {
                assert!(allowed(n, match place(root) { Place::Host(h) => Some(h), _ => None }.as_deref()), "{n} in {root}");
            }
            for n in OFF {
                assert_eq!(resolve(Path::new(root), n), None, "{n} in {root}");
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_link_to_another_pc_is_not_followed() {
        let links = [
            (r"C:\p\far", r"\\?\UNC\no-such-pc\share"), (r"C:\p\plain", r"\\no-such-pc\share"), (r"C:\p\near", r"\\?\C:\libs"), (r"C:\p\up", r"..\libs"),
            (r"C:\p\two", r"C:\libs\on"), (r"C:\libs\on", r"\\no-such-pc\share"), (r"C:\p\disk", r"\\?\Volume{0a1b}\"), (r"C:\p\round", r"C:\p\round"), (r"\\nas\work\out", r"\\no-such-pc\share"),
            (r"\\nas\work\own", r"\\nas\libs"), (r"C:\libs\deep", r"far\in"), (r"C:\libs\far", r"\\no-such-pc\share"),
        ];
        let read = |p: &Path| Ok(links.iter().find(|(l, _)| Path::new(l) == p).map(|(_, t)| PathBuf::from(t)));
        let stays = |base: &str, full: &str, own: Option<&str>| follow(PathBuf::from(base), Path::new(full), own, 32, &read).is_some();
        for f in [r"C:\p\far\x.lib", r"C:\p\plain\x.lib", r"C:\p\two\x.lib", r"C:\p\round\x.lib", r"C:\p\up\on\x.lib", r"C:\p\up\deep\x.lib"] {
            assert!(!stays(r"C:\p", f, None), "{f}");
        }
        for f in [r"C:\p\near\x.lib", r"C:\p\up\x.lib", r"C:\p\disk\x.lib", r"C:\p\sub\x.lib"] {
            assert!(stays(r"C:\p", f, None), "{f}");
        }
        assert!(stays(r"\\nas\work", r"\\nas\work\own\x.lib", Some("nas")));
        assert!(!stays(r"\\nas\work", r"\\nas\work\out\x.lib", Some("nas")));
        // the user's own folder is a link to another computer: its files are read
        assert!(stays(r"C:\p\far", r"C:\p\far\x.lib", None));
    }

    #[test]
    fn device_names_are_known_with_any_extension() {
        for n in ["NUL", "nul.lib", "con", "AUX .lib", "COM1", "lpt9.txt", "COM¹", "CONIN$", "nul:x"] {
            assert!(device(n), "{n}");
        }
        for n in ["null.lib", "console", "COM", "COM10", "auxiliary.lib", "my.nul", ""] {
            assert!(!device(n), "{n}");
        }
    }
}
