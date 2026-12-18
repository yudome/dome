use std::path::PathBuf;
use std::process::Command;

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
    let present = [
        "libllama.so",
        "libmtmd.so",
        "libggml.so",
        "libllama-common.so",
    ]
    .iter()
    .all(|name| bin.join(name).exists());
    if !present {
        return;
    }
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let shim = manifest.join("vram_shim.cpp");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let obj = out_dir.join("vram_shim.o");
    let archive = out_dir.join("libvram_shim.a");
    println!("cargo:rerun-if-changed={}", shim.display());
    let compile = Command::new("c++")
        .args(["-std=c++17", "-O2", "-fPIC", "-c"])
        .arg(&shim)
        .arg("-o")
        .arg(&obj)
        .arg(format!("-I{}", root.join("include").display()))
        .arg(format!("-I{}", root.join("ggml/include").display()))
        .arg(format!("-I{}", root.join("tools/mtmd").display()))
        .arg(format!("-I{}", root.join("common").display()))
        .output()
        .expect("failed to run c++ for vram_shim.cpp");
    if !compile.status.success() {
        panic!(
            "vram_shim.cpp compile failed: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
    }
    let ar = Command::new("ar")
        .args(["crs"])
        .arg(&archive)
        .arg(&obj)
        .output()
        .expect("failed to run ar for vram_shim");
    if !ar.status.success() {
        panic!(
            "vram_shim archive failed: {}",
            String::from_utf8_lossy(&ar.stderr)
        );
    }
    println!("cargo:rustc-cfg=lupa_has_llama");
    println!("cargo:rustc-link-search=native={}", bin.display());
    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=vram_shim");
    println!("cargo:rustc-link-lib=dylib=llama-common");
    println!("cargo:rustc-link-lib=dylib=llama");
    println!("cargo:rustc-link-lib=dylib=mtmd");
    println!("cargo:rustc-link-lib=dylib=ggml");
    println!("cargo:rustc-link-lib=dylib=ggml-base");
    println!("cargo:rustc-link-lib=dylib=stdc++");
    println!("cargo:rustc-link-arg=-Wl,--disable-new-dtags");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}", bin.display());
}
