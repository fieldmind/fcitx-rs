fn main() {
    println!("cargo:rerun-if-changed=src/module.c");
    let gtk = pkg_config::Config::new()
        .atleast_version("3.24")
        .probe("gtk+-3.0")
        .expect("GTK3 development headers are required");
    let mut build = cc::Build::new();
    build.file("src/module.c");
    for path in gtk.include_paths {
        build.include(path);
    }
    // Arch's linker can leave the C shim unresolved in the cdylib unless the
    // whole archive is included. GTK loads this module with RTLD_NOW.
    build.cargo_metadata(false);
    build.compile("fcitx_gtk3_module");
    println!(
        "cargo:rustc-link-search=native={}",
        std::env::var("OUT_DIR").unwrap()
    );
    println!("cargo:rustc-link-lib=static:+whole-archive=fcitx_gtk3_module");
}
