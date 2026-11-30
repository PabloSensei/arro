//! Asks cargo to build this crate again when a file of `assets` is added, changed or removed.
//! The icons and the fonts are compiled into the crate, and cargo does not see a new file in
//! a folder it does not watch: a build that kept the old crate would miss the new icon.

fn main() {
    println!("cargo:rerun-if-changed=assets");
}
