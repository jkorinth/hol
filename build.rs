// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Embeds the `OpenMoji` graphics in `assets/openmoji/svg` into the binary.

use std::fmt::Write as _;
use std::path::Path;

fn main() {
    let dir = Path::new("assets/openmoji/svg");
    println!("cargo::rerun-if-changed=assets/openmoji");
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .expect("assets/openmoji/svg")
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".svg").map(str::to_owned))
        .collect();
    // By hexcode, for binary search.
    files.sort();
    let root = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let mut out = String::from(
        "/// `(hexcode, SVG)`, sorted by hexcode.\npub static SVGS: &[(&str, &[u8])] = &[\n",
    );
    for hex in files {
        writeln!(
            out,
            "    ({hex:?}, include_bytes!({:?})),",
            format!("{root}/assets/openmoji/svg/{hex}.svg")
        )
        .expect("write");
    }
    out.push_str("];\n");
    let dest = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("openmoji.rs");
    std::fs::write(dest, out).expect("write openmoji.rs");
}
