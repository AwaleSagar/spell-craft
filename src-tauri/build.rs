fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/mac.m");
        cc::Build::new()
            .file("src/mac.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("spell_mac");
        for framework in ["AppKit", "ApplicationServices", "Security"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
    tauri_build::build()
}
