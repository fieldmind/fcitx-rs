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
    build.compile("fcitx_gtk3_module");
}
