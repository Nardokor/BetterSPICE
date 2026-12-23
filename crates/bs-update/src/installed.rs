//! Windows' list of installed apps after an update: the version and the size in the uninstall entry of this copy.
//!
//! Only the setup makes that entry. An update changes `DisplayVersion` and `EstimatedSize` in it, and only when its
//! uninstaller is the one of the copy that was updated: a portable copy gets no entry, another copy's entry stays as it is.
//! A refused or failed update never gets here. The setup reads the version too, to say whether it is older or newer.
//!
//! - A copy of one account is listed in HKCU, one for everyone in HKLM.
//! - The administrator step ([`crate::elevate`]) writes to HKLM only: the account can change everything in its own HKCU.
//! - The updaters up to 1.2.0 did not do this: the first start after the update does it for them ([`recover`]).
use crate::patch::{self, Applied, PatchError, Recovered};
use std::path::Path;

/// The uninstall entries an update may change.
pub struct Entries(#[cfg_attr(not(windows), allow(dead_code))] Vec<(isize, String)>);

#[cfg(windows)]
const USER: isize = 0x8000_0001_u32 as i32 as isize;
#[cfg(windows)]
const MACHINE: isize = 0x8000_0002_u32 as i32 as isize;
#[cfg(windows)]
const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\BetterSPICE";

impl Entries {
    /// The one of this account and the one for everyone. Windows lets only an administrator write the second.
    pub fn both() -> Entries {
        #[cfg(windows)]
        return Entries(vec![(USER, ENTRY.into()), (MACHINE, ENTRY.into())]);
        #[cfg(not(windows))]
        Entries(vec![])
    }

    /// The one for everyone.
    pub fn everyone() -> Entries {
        #[cfg(windows)]
        return Entries(vec![(MACHINE, ENTRY.into())]);
        #[cfg(not(windows))]
        Entries(vec![])
    }
}

/// [`patch::apply_on`], then the entry of this copy.
pub fn apply(file: &Path, root: &Path, platform: &str, installed: &str, public_key: &str, entries: &Entries, progress: impl FnMut(u64, u64)) -> Result<Applied, PatchError> {
    let mut a = patch::apply_on(file, root, platform, installed, public_key, progress)?;
    a.not_listed = tell(root, &a, entries);
    Ok(a)
}

/// [`patch::recover`], then the entry of this copy when an update has finished since the last start. `current` is the
/// version that runs: a note an earlier update left is not taken after a setup put another version here.
pub fn recover(root: &Path, current: &str, entries: &Entries) -> Recovered {
    let mut r = patch::recover(root);
    if let Some(a) = r.finished.as_mut().filter(|a| a.version == current) {
        a.not_listed = tell(root, a, entries);
    }
    r
}

/// Write what `a` did into the entry of the copy at `root`. The reason when Windows does not let it.
pub fn tell(root: &Path, a: &Applied, entries: &Entries) -> Option<String> {
    #[cfg(windows)]
    {
        let problems: Vec<String> = entries.0.iter().filter_map(|(hive, key)| registry::update(*hive, key, root, a).err().map(String::from)).collect();
        (!problems.is_empty()).then(|| problems.join(", "))
    }
    #[cfg(not(windows))]
    {
        let _ = (root, a, entries);
        None
    }
}

/// Are these the same folder, however they are written?
pub fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

#[cfg(windows)]
mod registry {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(key: isize, sub: *const u16, options: u32, access: u32, out: *mut isize) -> u32;
        fn RegQueryValueExW(key: isize, name: *const u16, reserved: *const u32, kind: *mut u32, data: *mut u8, bytes: *mut u32) -> u32;
        fn RegSetValueExW(key: isize, name: *const u16, reserved: u32, kind: u32, data: *const u8, bytes: u32) -> u32;
        fn RegCloseKey(key: isize) -> u32;
    }
    const READ: u32 = 1; // KEY_QUERY_VALUE
    const WRITE: u32 = 2; // KEY_SET_VALUE
    const VIEW_64: u32 = 0x100; // the setup writes there
    const TEXT: u32 = 1; // REG_SZ
    const NUMBER: u32 = 4; // REG_DWORD

    pub(super) fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    pub(super) struct Key(pub isize);
    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: an open key of this value alone
            unsafe { RegCloseKey(self.0) };
        }
    }
    impl Key {
        fn open(hive: isize, key: &str, access: u32) -> Result<Key, u32> {
            let mut k = 0;
            // SAFETY: a zero-terminated name and a valid out pointer; the key is closed by Drop
            match unsafe { RegOpenKeyExW(hive, wide(key).as_ptr(), 0, access | VIEW_64, &mut k) } {
                0 => Ok(Key(k)),
                e => Err(e),
            }
        }
        fn read(&self, name: &str, kind: u32) -> Option<Vec<u8>> {
            let (name, mut found, mut n) = (wide(name), 0, 0);
            // SAFETY: the first call asks for the size only, the second writes at most that many bytes into the buffer
            unsafe {
                if RegQueryValueExW(self.0, name.as_ptr(), std::ptr::null(), &mut found, std::ptr::null_mut(), &mut n) != 0 || found != kind {
                    return None;
                }
                let mut b = vec![0u8; n as usize];
                if RegQueryValueExW(self.0, name.as_ptr(), std::ptr::null(), &mut found, b.as_mut_ptr(), &mut n) != 0 || found != kind {
                    return None;
                }
                b.truncate(n as usize);
                Some(b)
            }
        }
        pub(super) fn text(&self, name: &str) -> Option<String> {
            let b = self.read(name, TEXT)?;
            let w: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|&c| c != 0).collect();
            Some(String::from_utf16_lossy(&w))
        }
        pub(super) fn number(&self, name: &str) -> Option<u32> {
            Some(u32::from_le_bytes(self.read(name, NUMBER)?.try_into().ok()?))
        }
        fn write(&self, name: &str, kind: u32, data: &[u8]) -> Result<(), u32> {
            // SAFETY: a zero-terminated name and a buffer with its own length
            match unsafe { RegSetValueExW(self.0, wide(name).as_ptr(), 0, kind, data.as_ptr(), data.len() as u32) } {
                0 => Ok(()),
                e => Err(e),
            }
        }
        pub(super) fn set_text(&self, name: &str, text: &str) -> Result<(), u32> {
            self.write(name, TEXT, &wide(text).iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>())
        }
        pub(super) fn set_number(&self, name: &str, n: u32) -> Result<(), u32> {
            self.write(name, NUMBER, &n.to_le_bytes())
        }
    }

    /// Nothing to do is Ok: no entry, another copy's entry, or the version is there already.
    pub(super) fn update(hive: isize, key: &str, root: &Path, a: &Applied) -> Result<(), PatchError> {
        let Ok(k) = Key::open(hive, key, READ) else { return Ok(()) };
        let mine = k.text("UninstallString").is_some_and(|u| Path::new(u.trim().trim_matches('"')).parent().is_some_and(|d| same_dir(d, root)));
        if !mine || k.text("DisplayVersion").as_deref() == Some(&a.version) {
            return Ok(());
        }
        let size = k.number("EstimatedSize");
        let say = |e: u32| PatchError::from(format!("Windows' list of installed apps keeps the old version: {}", std::io::Error::from_raw_os_error(e as i32)));
        let k = Key::open(hive, key, WRITE).map_err(say)?;
        k.set_text("DisplayVersion", &a.version).map_err(say)?;
        if let Some(kb) = size {
            // the setup measures the folder: the files it does not know (a model library) stay counted
            let kb = i64::from(kb) + (a.grown as f64 / 1024.0).round() as i64;
            k.set_number("EstimatedSize", u32::try_from(kb.max(0)).unwrap_or(u32::MAX)).map_err(say)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[cfg(windows)]
pub(crate) mod tests {
    use super::registry::{wide, Key};
    use super::*;
    use crate::{elevate, sign};
    use std::fs;
    use std::path::PathBuf;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegCreateKeyExW(key: isize, sub: *const u16, reserved: u32, class: *const u16, options: u32, access: u32, security: *const u8, out: *mut isize, made: *mut u32) -> u32;
        fn RegDeleteTreeW(key: isize, sub: *const u16) -> u32;
    }

    /// A folder and a key below HKCU\Software of this test alone: no test sees the entries of this PC.
    struct Copy {
        dir: PathBuf,
        key: String,
        public: String,
        private: String,
    }
    impl Drop for Copy {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
            // SAFETY: a zero-terminated name of the key this test made
            unsafe { RegDeleteTreeW(USER, wide(&self.key).as_ptr()) };
        }
    }
    impl Copy {
        /// A copy at 1.2.0 in a folder with a space, listed by Windows as 1.2.0 with 5000 KB.
        fn new() -> Copy {
            let id = elevate::new_id().unwrap();
            let dir = std::env::temp_dir().join(format!("bs-installed-{id}"));
            let (private, public) = sign::generate().unwrap();
            let c = Copy { dir, key: format!(r"Software\BetterSPICE-test-{id}"), public, private };
            for (d, exe, more) in [("base", 1000, true), ("new", 1000 + 300 * 1024, false), ("the copy", 1000, true)] {
                let d = c.dir.join(d);
                fs::create_dir_all(&d).unwrap();
                fs::write(d.join("betterspice.exe"), vec![d.as_os_str().len() as u8; exe]).unwrap();
                if more {
                    fs::write(d.join("gone.bsc"), vec![1; 100 * 1024]).unwrap();
                }
            }
            c.list("me", &c.root());
            c
        }
        fn root(&self) -> PathBuf {
            self.dir.join("the copy")
        }
        fn open(&self, who: &str) -> Key {
            let mut k = 0;
            // SAFETY: a zero-terminated name and a valid out pointer; Key closes it
            let e = unsafe { RegCreateKeyExW(USER, wide(&format!(r"{}\{who}", self.key)).as_ptr(), 0, std::ptr::null(), 0, 0x103, std::ptr::null(), &mut k, std::ptr::null_mut()) };
            assert_eq!(e, 0);
            Key(k)
        }
        /// What the setup writes.
        fn list(&self, who: &str, root: &Path) {
            let k = self.open(who);
            k.set_text("UninstallString", &format!("\"{}\\uninstall.exe\"", root.display())).unwrap();
            k.set_text("DisplayVersion", "1.2.0").unwrap();
            k.set_number("EstimatedSize", 5000).unwrap();
        }
        fn listed(&self, who: &str) -> (Option<String>, Option<u32>) {
            let k = self.open(who);
            (k.text("DisplayVersion"), k.number("EstimatedSize"))
        }
        fn entries(&self) -> Entries {
            Entries(["me", "pc"].iter().map(|w| (USER, format!(r"{}\{w}", self.key))).collect())
        }
        fn patch(&self, version: &str) -> PathBuf {
            let meta = patch::Meta { version: version.into(), platform: "windows-x64".into(), min_from: "1.0.0".into(), ..Default::default() };
            let file = self.dir.join(format!("{version}.bspatch"));
            patch::make(&self.dir.join("base"), &self.dir.join("new"), &meta, &self.private, None, &file).unwrap();
            file
        }
        fn update(&self, version: &str) -> Result<Applied, PatchError> {
            apply(&self.patch(version), &self.root(), "windows-x64", "1.2.0", &self.public, &self.entries(), |_, _| {})
        }
    }
    fn is(version: &str, kb: u32) -> (Option<String>, Option<u32>) {
        (Some(version.into()), Some(kb))
    }

    #[test]
    fn an_update_changes_version_and_size_in_the_list() {
        let c = Copy::new();
        let a = c.update("1.3.0").unwrap();
        assert_eq!((a.grown, a.not_listed), (200 * 1024, None));
        assert_eq!(c.listed("me"), is("1.3.0", 5200), "300 KB more in one file, one of 100 KB gone");
        assert_eq!(c.listed("pc"), (None, None), "nothing new is listed for everyone");
        // the start after it finds the note of the same update and does not count the size again
        assert_eq!(recover(&c.root(), "1.3.0", &c.entries()).finished.unwrap().version, "1.3.0");
        assert_eq!(c.listed("me"), is("1.3.0", 5200));
    }

    #[test]
    fn a_refused_and_a_failed_update_leave_the_list_as_it_is() {
        let c = Copy::new();
        assert!(c.update("1.1.0").unwrap_err().contains("newer than the patch"), "a downgrade");
        assert_eq!(c.listed("me"), is("1.2.0", 5000));
        // the program is open elsewhere without sharing: everything is put back
        let open = std::os::windows::fs::OpenOptionsExt::share_mode(fs::OpenOptions::new().read(true), 1).open(c.root().join("betterspice.exe")).unwrap();
        assert!(c.update("1.3.0").unwrap_err().contains("Everything was put back"));
        drop(open);
        assert_eq!(c.listed("me"), is("1.2.0", 5000));
    }

    #[test]
    fn a_portable_copy_gets_no_entry_and_leaves_the_one_of_the_installed_copy() {
        let c = Copy::new();
        let other = c.dir.join("base");
        c.list("me", &other);
        c.update("1.3.0").unwrap();
        assert_eq!(c.listed("me"), is("1.2.0", 5000), "the entry names another folder");
        // SAFETY: the key of this test
        unsafe { RegDeleteTreeW(USER, wide(&c.key).as_ptr()) };
        assert_eq!(tell(&c.root(), &Applied { version: "1.4.0".into(), ..Default::default() }, &c.entries()), None);
        assert!(patch::last_applied(&c.root()).is_some());
        assert_eq!((c.listed("me"), c.listed("pc")), ((None, None), (None, None)), "none was made");
    }

    /// `bs-patch --force` puts an older version in, and a patch of the same version repairs files.
    #[test]
    fn a_forced_downgrade_is_listed_and_a_repair_changes_nothing() {
        let c = Copy::new();
        let a = patch::apply_forced(&c.patch("1.1.0"), &c.root(), "1.2.0", &c.public, |_, _| {}).unwrap();
        assert_eq!(tell(&c.root(), &a, &c.entries()), None);
        assert_eq!(c.listed("me"), is("1.1.0", 5200));
        let c = Copy::new();
        c.update("1.2.0").unwrap();
        assert_eq!(c.listed("me"), is("1.2.0", 5000), "the same version");
    }

    /// The updaters up to 1.2.0 leave their note without telling Windows.
    #[test]
    fn the_first_start_tells_windows_for_an_older_updater() {
        let c = Copy::new();
        let work = patch::work_dir(&c.root());
        let note = |v: &str| {
            fs::create_dir_all(&work).unwrap();
            fs::write(work.join("last.json"), format!(r#"{{"version":"{v}","from":"1.2.0","changed":1,"removed":0,"unchanged":0}}"#)).unwrap();
        };
        note("1.3.0");
        recover(&c.root(), "1.4.0", &c.entries());
        assert_eq!(c.listed("me"), is("1.2.0", 5000), "a setup put 1.4.0 over it: the note is old");
        note("1.3.0");
        recover(&c.root(), "1.3.0", &c.entries());
        assert_eq!(c.listed("me"), is("1.3.0", 5000));
    }

    /// The administrator step writes the entry for everyone, and never the one of the account.
    #[test]
    fn the_administrator_step_changes_the_entry_for_everyone_only() {
        let c = Copy::new();
        c.list("pc", &c.root());
        let step = elevate::Step::Apply { file: c.patch("1.3.0"), id: "0f".repeat(8) };
        let everyone = Entries(c.entries().0.split_off(1));
        assert_eq!(elevate::run_step_in(&step, &c.root(), "windows-x64", "1.2.0", &c.public, &everyone), 0);
        assert_eq!((c.listed("pc"), c.listed("me")), (is("1.3.0", 5200), is("1.2.0", 5000)));
        assert!(Entries::everyone().0.iter().all(|(hive, _)| *hive == MACHINE));
    }
}
