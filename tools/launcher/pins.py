BUCK2 = "2026-12-15"
BUCK2_VERSION = "5dfdf1e344924cf034eeb3ef0352ad3ae6659022"
BUCK2_SHA256 = "1b30ef9c93a93c8df3db43c24f80a4f92e1f2caa2bbb5a7476d940e4c9465370"
BUCK2_DARWIN_SHA256 = {
    "arm64": "84378678f0745db798e765652390fe7b6bcf32867d03bd05cafdb520c448c564",
    "x86_64": "7089413196aa1740221f11baee7ca3631ae7cd00aef340eb72ff94fb0a6c518b",
}
NATIVELINK = "1.10.3"
RUST = "1.101.0"
ZIG = "0.17.1"
REPO = "yudome/dome"
IMAGE = "ghcr.io/yudome/dome-build@sha256:b2a2a5c352158a3cdb88d5d6d2fedef5476dc719e2691053963c7f9b46c8ccb6"

_RUST_DIST = "https://static.rust-lang.org/dist/2026-12-24/"

TOOLCHAINS = {
    ("Linux", "x86_64"): {
        "rust": [
            (_RUST_DIST + "rustc-1.101.0-x86_64-unknown-linux-gnu.tar.xz", "e4b015cbd2cc8abd44ab79e97f813e9f6053069ef1cb3093829d2f25e1a6baed"),
            (_RUST_DIST + "rust-std-1.101.0-x86_64-unknown-linux-gnu.tar.xz", "6114df92459b012144a6cdefd7779549344a115cb145d55541a51cba7719b3b4"),
            (_RUST_DIST + "clippy-1.101.0-x86_64-unknown-linux-gnu.tar.xz", "f5c4516c2e69d95a10ee2103d723470654b9b8ab17c499827736df52299ea40f"),
        ],
        "zig": [("https://ziglang.org/download/0.17.1/zig-x86_64-linux-0.17.1.tar.xz", "3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a")],
    },
    ("Darwin", "arm64"): {
        "rust": [
            (_RUST_DIST + "rustc-1.101.0-aarch64-apple-darwin.tar.xz", "363255fc6383e76914f449499d3262fffa7cedbd1f3141f43a042656372ed1f4"),
            (_RUST_DIST + "rust-std-1.101.0-aarch64-apple-darwin.tar.xz", "7122678529507c84881fe191fa2be6d28014b9cbf73723853d161680bffe2b0d"),
            (_RUST_DIST + "clippy-1.101.0-aarch64-apple-darwin.tar.xz", "470a4a7607e5880a74437dd78e4465f3e55d59cdad76338abe6839dbe965e81e"),
        ],
        "zig": [("https://ziglang.org/download/0.17.1/zig-aarch64-macos-0.17.1.tar.xz", "75f1bc7a1e9852f17ec9a0c1895f767c4ec56d46bc8a834920eece1d0359dd8d")],
    },
}
