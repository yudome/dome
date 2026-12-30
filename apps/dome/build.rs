fn main() {
    println!("cargo::rerun-if-changed=src/see.c");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") { return }
    cc::Build::new().file("src/see.c").compile("see");
    for lib in ["avcodec", "avutil", "swscale"] { println!("cargo::rustc-link-lib={lib}") }
}
