fn main() {
    println!("cargo::rerun-if-changed=src/still.c");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") { cc::Build::new().file("src/still.c").warnings(false).compile("still") }
}
