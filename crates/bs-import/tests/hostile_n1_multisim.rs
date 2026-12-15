//! Hostile-file regression for the Multisim reader, from the N1 pass (`multisim` fuzz target and crafted inputs).
//!
//! Electronics Workbench strings write Unicode as `_uc<n>` + n 4-hex-digit escapes (`&UNI1k_uc103a9` -> `1kΩ`).
//! A string that holds a literal `_uc` followed by a digit and non-ASCII text used to be cut at a byte index inside a
//! UTF-8 character: importing a design whose parameter value was `&UNI_uc2ab€abc` panicked with "byte index 4 is not
//! a char boundary" instead of importing or naming what is wrong. A `_uc` escape only ever holds hex digits, so
//! anything else is literal text.
//!
//! Run: cargo test -p bs-import --test hostile_n1_multisim --release -- --nocapture
use std::panic::{catch_unwind, AssertUnwindSafe};

fn opts() -> bs_import::Options {
    bs_import::Options { add_supplies: true, flat: false, schematic: None }
}

/// A small well-formed Multisim 11+ design in Electronics Workbench XML: V1 (5 V) from `in` to `0`, R1 (1k) from
/// `in` to `mid`, R2 (1k) from `mid` to `0`. `r1_params` is the XML for the two `<Item Value=...>` entries of R1's
/// parameter list; R1's template reads `#1`, so the first entry is stored and never netlisted.
fn design(r1_params: &str) -> String {
    let comp = |ci: &str, name: &str, template: &str, params: &str, pa: &str, pb: &str| {
        format!(
            r#"<Item CiID="{ci}" Class="CiComponent"><CiComponent Class="CiComponent" LocalName="{name}"><Attributes><Item><CiaSpiceTmpltExprt Class="CiaSpiceTmpltExprt" String="{template}"/></Item><Item><CiaParamList Class="CiaParamList"><parameters>{params}</parameters></CiaParamList></Item></Attributes><Ports><Item CiID="{pa}"/><Item CiID="{pb}"/></Ports></CiComponent></Item>
"#
        )
    };
    let port = |ci: &str, name: &str, node: &str| {
        format!(r#"<Item CiID="{ci}" Class="CiPort"><CiPort Class="CiPort" LocalName="&amp;ASC{name}"><Nodes><Item CiID="{node}"/></Nodes></CiPort></Item>
"#)
    };
    let node = |ci: &str, name: &str| format!(r#"<Item CiID="{ci}" Class="CiNode"><CiNode Class="CiNode" LocalName="&amp;ASC{name}"/></Item>
"#);
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<MSMElectronicsWorkbench Schema=\"66\">\n");
    // V1: 5 V from `in` to `0`; template `v%p %t1 %t2 dc #1` with params[1] = 5
    s += &comp("c1", "&amp;ASCV1", "&amp;ASCv%p %t1 %t2 dc #1", "<Item Value=\"&amp;ASC0\"/><Item Value=\"&amp;ASC5\"/>", "p1", "p2");
    // R1: 1k from `in` to `mid`; template `r%p %t1 %t2 #1` with params[1] = 1k
    s += &comp("c2", "&amp;ASCR1", "&amp;ASCr%p %t1 %t2 #1", r1_params, "p3", "p4");
    // R2: 1k from `mid` to `0`
    s += &comp("c3", "&amp;ASCR2", "&amp;ASCr%p %t1 %t2 #1", "<Item Value=\"&amp;ASC0\"/><Item Value=\"&amp;ASC1k\"/>", "p5", "p6");
    s += &port("p1", "1", "n1");
    s += &port("p2", "2", "n2");
    s += &port("p3", "1", "n1");
    s += &port("p4", "2", "n3");
    s += &port("p5", "1", "n3");
    s += &port("p6", "2", "n2");
    s += &node("n1", "in");
    s += &node("n2", "0");
    s += &node("n3", "mid");
    s += "</MSMElectronicsWorkbench>\n";
    s
}

/// The three source parts of [`design`] are in the imported document (the check may add `#GNDFIX` power symbols).
fn assert_divider(r: &bs_import::ImportResult, what: &str) {
    let parts = r.doc["parts"].as_array().unwrap_or_else(|| panic!("no parts in the document ({what})"));
    for id in ["V1", "R1", "R2"] {
        assert!(parts.iter().any(|p| p["id"] == id), "{id} is missing from the imported parts ({what})");
    }
}

#[test]
fn multisim_unicode_escape_with_a_non_ascii_hex_run_does_not_panic() {
    // Control: the same design with an ASCII parameter imports and carries the divider.
    let ok = design("<Item Value=\"&amp;ASC0\"/><Item Value=\"&amp;ASC1k\"/>");
    let r = bs_import::import("divider.ms13", ok.as_bytes(), &bs_import::MemFiles::default(), &opts()).unwrap_or_else(|d| panic!("control design refused: {:?}", d.iter().map(|x| &x.message).collect::<Vec<_>>()));
    assert_divider(&r, "control");

    // Hostile: a literal `_uc` followed by a digit and non-ASCII text in R1's first parameter. Before the fix the
    // `_uc` decoder sliced the 8 bytes at byte 4, inside the 3-byte `€`, and the import panicked.
    for value in ["&amp;UNI_uc2ab€abc", "&amp;UNI_uc2abcéabc", "&amp;UNI_uc3ab€abcde"] {
        let evil = design(&format!("<Item Value=\"{value}\"/><Item Value=\"&amp;ASC1k\"/>"));
        let caught = catch_unwind(AssertUnwindSafe(|| bs_import::import("divider.ms13", evil.as_bytes(), &bs_import::MemFiles::default(), &opts())));
        let r = match caught {
            Ok(r) => r,
            Err(_) => panic!("the Multisim import panicked on a `&UNI` string with a literal `_uc` followed by non-ASCII text ({value})"),
        };
        let r = r.unwrap_or_else(|d| panic!("a design with a literal `_uc` text in one parameter was refused ({value}): {:?}", d.iter().map(|x| &x.message).collect::<Vec<_>>()));
        assert_divider(&r, value);
    }

    // The literal text stays as written and an escape after it still decodes.
    assert_eq!(bs_import::multisim::ew("&UNI_uc2ab€abc"), "_uc2ab€abc");
    assert_eq!(bs_import::multisim::ew("&UNI_uc2abcéabc"), "_uc2abcéabc");
    assert_eq!(bs_import::multisim::ew("&UNI_uc2ab€abc_uc103a9"), "_uc2ab€abcΩ");
}

#[test]
fn multisim_unicode_escapes_still_decode() {
    assert_eq!(bs_import::multisim::ew("&ASC5V"), "5V");
    assert_eq!(bs_import::multisim::ew("&UNI1k_uc103a9"), "1kΩ");
    assert_eq!(bs_import::multisim::ew("&UNI_uc100b110V"), "±10V");
    assert_eq!(bs_import::multisim::ew("&UNI_uc281ea5b9a"), "自定");
    // a truncated escape or a digit-0 count is literal text, not a panic
    assert_eq!(bs_import::multisim::ew("&UNI_uc2ab"), "_uc2ab");
    assert_eq!(bs_import::multisim::ew("&UNI_uc0"), "_uc0");
}
