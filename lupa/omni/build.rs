use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=LUPA_LLAMA_MTMD_DIR");
    println!("cargo:rustc-check-cfg=cfg(lupa_has_llama)");
    if std::env::var_os("CARGO_FEATURE_LLAMA").is_none() {
        return;
    }
    let root = std::env::var_os("LUPA_LLAMA_MTMD_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default();
            home.join(".local/share/lupa/runtime/llama-mtmd")
        });
    println!("cargo:rerun-if-changed={}", root.display());
    let bin = root.join("build/bin");
    let present = ["libllama.so", "libmtmd.so", "libggml.so"]
        .iter()
        .all(|name| bin.join(name).exists());
    if !present {
        return;
    }
    println!("cargo:rustc-cfg=lupa_has_llama");
    println!("cargo:rustc-link-search=native={}", bin.display());
    println!("cargo:rustc-link-lib=dylib=llama");
    println!("cargo:rustc-link-lib=dylib=mtmd");
    println!("cargo:rustc-link-lib=dylib=ggml");
    println!("cargo:rustc-link-arg=-Wl,--disable-new-dtags");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}", bin.display());
}
