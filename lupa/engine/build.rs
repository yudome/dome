fn main() {
    println!("cargo:rerun-if-changed=../ears/link_ort.map");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let map = std::path::Path::new(&manifest).join("../ears/link_ort.map");
    println!(
        "cargo:rustc-link-arg-bin=lupa-engine-worker=-Wl,--version-script={}",
        map.display()
    );
    println!("cargo:rerun-if-env-changed=LUPA_LLAMA_MTMD_DIR");
    println!("cargo:rerun-if-env-changed=LUPA_DATA");
    println!("cargo:rerun-if-env-changed=HOME");
    let root = lupa_core::paths::llama_mtmd();
    let bin = root.join("build/bin");
    if bin.join("libllama.so").exists() {
        println!("cargo:rustc-link-arg=-Wl,--disable-new-dtags");
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", bin.display());
    }
    let sherpa = std::path::Path::new(&manifest)
        .join("../target/sherpa-onnx-prebuilt/sherpa-onnx-v2.0.4-linux-x64-shared-lib/lib");
    if sherpa.join("libsherpa-onnx-c-api.so").exists() {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", sherpa.display());
    }
}
