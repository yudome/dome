def _deps_repo_impl(rctx):
    files = [
        ("wuffs-v0.4.c", "https://raw.githubusercontent.com/google/wuffs/v0.4.0-alpha.12/release/c/wuffs-v0.4.c", "458066457347bd6d9bc3c906aa8292bea4488577727569ddd9436fdd89d5f04d"),
        ("wlr-layer-shell-unstable-v1.xml", "https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/raw/a741f0ac5d655338a5100fc34bc8cec87d237346/unstable/wlr-layer-shell-unstable-v1.xml", "87e0b9c837aecd6977f76f3c47d73088b7159871f5d979dc1840f6cadb5e2ed8"),
        ("wlr-virtual-pointer-unstable-v1.xml", "https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/raw/a741f0ac5d655338a5100fc34bc8cec87d237346/unstable/wlr-virtual-pointer-unstable-v1.xml", "3ff6d540be0bc5228195bf072bde42117ea17945a5c2061add5d3cf97d6bb524"),
        ("virtual-keyboard-unstable-v1.xml", "https://gitlab.freedesktop.org/wlroots/wlroots/-/raw/0.18.2/protocol/virtual-keyboard-unstable-v1.xml", "7ad7870003ecd592cae47dc19d277a609b7f18fd7b7be012623cf3225a7294f5"),
    ]
    for name, url, sha256 in files:
        rctx.download(url = url, output = name, sha256 = sha256)
    rctx.file("BUILD.bazel", "exports_files(%s)\n" % repr([name for name, _, _ in files]))

deps_repo = repository_rule(_deps_repo_impl)

_INDEX_LANGS = ["en", "de", "es", "pt", "ja", "zh", "fr", "it", "ko", "ru", "nl", "pl", "tr", "id", "vi", "uk", "hi", "th", "ar"]

_INDEX_HASHES = {
    "ar": "818b10e50a5e81a05603f088aba6746584f88a03bb290b1fcf78b792b916de43",
    "de": "af724a245fc334274db3f6c0b15189d54d1fb339bc60599407baab6079925b88",
    "en": "14d0e9bb5003c085250df4ac7bd7ba1e26d92e74174d7a3a2f42dc16e07fb155",
    "es": "af090fb0b18517b5692a710e74ff52dcbffe1c18ff5de54e35d8e5f3ba97edd7",
    "fr": "0260cb3610c3c3a0aea24093f679f18e8e8f4bb42c8093aac7608ebbde70a6d5",
    "hi": "c86d28c1ad8aadc2e087d230ac3dab36bd974798782d24d8583dfb6ad9ff99a0",
    "id": "05aca0ed4d49fbdf231e658d9d3956a7896527cad6444fcd912f0dc2346d6f64",
    "it": "80488694c4a6428d725de005a875fb8dd199f1c5d290522648a988a724aaf1ff",
    "ja": "74b6889ca7ad882b547e388a1e36a576ab4bdf00d12f59381eea286be44b15d3",
    "ko": "a218aeb90eb919826ed8bddc174941ba45713e03be87ae11f8d0529363c3a2e6",
    "nl": "3a5cb016c557a2175855c392d753eb7d28a2b11f817d6c0e151a0bba50cfa162",
    "pl": "eeec2511a6552995f294ed113fe977f8fdc66df34410ed0463380d14ad0376a6",
    "pt": "aa680b9ef75ac15843cb39cada6b7fd7f0bb1a8084bd237252bbc79fe1a8a336",
    "ru": "4567afe74b0b65a1f07ce259867cd9b4b30901d56b8464be5d748873f97e792c",
    "th": "217490b4db8acdc0f27589874d6c3379d3c877c6dda00a25b782f6dd995f7015",
    "tr": "903d227cefd905301157fe2f3fac20db905b173ce254586d727d5efee4570909",
    "uk": "1247fc11f058a65a7c63c1766d611b58e5f22d3ec6e47d8656e195b1c1ac70cc",
    "vi": "3fffc2f2e662330cb965e5be13b8224e417822ad0b20ae0b8f205f098a212cb0",
    "zh": "820de5034133077d2baa31464de0c91e748ae3c659880c2918bf6a55e560a282",
}

def _index_repo_impl(rctx):
    base = "launcher-index-src"
    for lang in _INDEX_LANGS:
        rctx.download(
            url = "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/%s.xml" % lang,
            output = "%s/cldr/release-49/%s.xml" % (base, lang),
            sha256 = _INDEX_HASHES[lang],
        )
    rctx.download(
        url = "https://unicode.org/Public/emoji/16.0/emoji-test.txt",
        output = base + "/emoji-test-16.0.txt",
        sha256 = "24f0c534e86cf142e2496953e8f0e46a3e702392911eddcd29c6cced85139697",
    )
    rctx.download(
        url = "https://registry.npmjs.org/kaomoji-dataset/-/kaomoji-dataset-1.0.6.tgz",
        output = base + "/kaomoji-dataset-1.0.6.tgz",
        sha256 = "5a59f784d02c8907d986c49bbcf47638692a6b5315e7a343ca733063cd4bbe59",
    )
    rctx.file("BUILD.bazel", """filegroup(
    name = "all",
    srcs = glob(["launcher-index-src/**"]),
    visibility = ["//visibility:public"],
)
""")

index_repo = repository_rule(_index_repo_impl)
