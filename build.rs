fn main() {
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rerun-if-changed=src/vision.m");
        cc::Build::new()
            .file("src/vision.m")
            .flag("-fobjc-arc")
            .compile("vision_bridge");
        for framework in ["Foundation", "Vision", "CoreGraphics"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
