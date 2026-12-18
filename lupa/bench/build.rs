fn main() {
    println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN:$ORIGIN/..");
    println!("cargo:rerun-if-env-changed=LUPA_LLAMA_MTMD_DIR");
    println!("cargo:rerun-if-env-changed=LUPA_DATA");
    println!("cargo:rerun-if-env-changed=HOME");
    let root = lupa_core::paths::llama_mtmd();
    let bin = root.join("build/bin");
    if bin.join("libllama.so").exists() {
        println!("cargo:rustc-link-arg=-Wl,--disable-new-dtags");
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", bin.display());
    }
}
