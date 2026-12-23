//! Links programs with their own linker script when building for bare metal.

/// Adds a certificate authority for the boot tests, if `CLOS_TEST_ROOT` names
/// its file. Programs in a normal build trust public authorities only.
fn write_test_root() {
    println!("cargo:rerun-if-env-changed=CLOS_TEST_ROOT");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    let source = match std::env::var("CLOS_TEST_ROOT") {
        Ok(path) if !path.is_empty() => {
            println!("cargo:rerun-if-changed={path}");
            std::fs::copy(&path, out.join("test-root.der")).expect("the test certificate");
            "Some(include_bytes!(concat!(env!(\"OUT_DIR\"), \"/test-root.der\")))"
        }
        _ => "None",
    };
    std::fs::write(out.join("test-root.rs"), source).expect("OUT_DIR is writable");
}

fn main() {
    write_test_root();
    let dir = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    println!("cargo:rerun-if-changed=linker.ld");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("none") {
        println!("cargo:rustc-link-arg-bins=-T{dir}/linker.ld");
        println!("cargo:rustc-link-arg-bins=--no-pie");
        println!("cargo:rustc-link-arg-bins=-zmax-page-size=0x1000");
    }
}
