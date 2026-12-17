fn main() {
    println!("cargo:rerun-if-changed=link_ort.map");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let map = std::path::Path::new(&manifest).join("link_ort.map");
    println!("cargo:rustc-link-arg=-Wl,--version-script={}", map.display());
}
