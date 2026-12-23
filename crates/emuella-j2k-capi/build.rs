use std::env;
use std::path::PathBuf;

fn main() {
    let crate_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("manifest directory"));
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"))
        .join("emuella_j2k.h");
    let config = cbindgen::Config::from_file(crate_dir.join("cbindgen.toml"))
        .expect("valid cbindgen configuration");
    cbindgen::Builder::new()
        // The ABI is defined in these source files; avoid nested Cargo discovery
        // when this library is verified from an unpacked package archive.
        .with_src(crate_dir.join("src/lib.rs"))
        .with_src(crate_dir.join("src/encode.rs"))
        .with_config(config)
        .generate()
        .expect("generate C API header")
        .write_to_file(output);
    println!("cargo:rerun-if-changed=src/lib.rs");
    println!("cargo:rerun-if-changed=src/encode.rs");
    println!("cargo:rerun-if-changed=cbindgen.toml");
}
