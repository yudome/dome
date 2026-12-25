fn main() {
    let video = "../../daemon/src/c/video.c";
    println!("cargo::rerun-if-changed={video}");
    println!("cargo::rerun-if-changed=src/film.c");
    cc::Build::new().file(video).file("src/film.c").include("../../daemon/src/c").compile("film");
    for lib in ["avformat", "avcodec", "avutil", "swscale", "EGL", "GLESv2"] { println!("cargo::rustc-link-lib={lib}") }
}
