load(":fetch.bzl", "STORE")
load(":test.bzl", "staged_test")
load("@toolchains//:defs.bzl", "ZigInfo")

ZigModuleInfo = provider(fields = {"files": list[Artifact], "import_name": str, "main": Artifact})

_SHELL = read_root_config("dome", "sh", "/bin/sh")
_ZIG_BUILD_TARGET = read_root_config("dome", "zig_build_target", "")

_CACHED = [
    _SHELL,
    "-c",
    'export ZIG_GLOBAL_CACHE_DIR="$1" ZIG_LOCAL_CACHE_DIR="$1"; shift; exec "$@"',
    "zig",
]

def _object_impl(ctx):
    zig = ctx.attrs._zig[ZigInfo]
    out = ctx.actions.declare_output(ctx.label.name + ".o")
    modules = [dep[ZigModuleInfo] for dep in ctx.attrs.modules]
    command = cmd_args(
        _CACHED,
        zig.cache,
        zig.zig,
        ctx.attrs.verb,
        zig.flags,
        ctx.attrs.flags,
        [["--dep", module.import_name] for module in modules],
        cmd_args(ctx.attrs.main, format = "-Mroot={}"),
        [cmd_args("-M", module.import_name, "=", module.main, delimiter = "") for module in modules],
        cmd_args(out.as_output(), format = "-femit-bin={}"),
        hidden = ctx.attrs.srcs + [module.files for module in modules],
    )
    ctx.actions.run(command, category = "zig", identifier = ctx.attrs.verb)
    return [DefaultInfo(default_output = out)]

zig_object = rule(
    impl = _object_impl,
    attrs = {
        "flags": attrs.list(attrs.string(), default = []),
        "main": attrs.source(),
        "modules": attrs.list(attrs.dep(providers = [ZigModuleInfo]), default = []),
        "srcs": attrs.list(attrs.source(), default = []),
        "verb": attrs.string(default = "build-obj"),
        "_zig": attrs.default_only(attrs.toolchain_dep(default = "toolchains//:zig", providers = [ZigInfo])),
    },
)

def _module_impl(ctx):
    return [DefaultInfo(), ZigModuleInfo(files = ctx.attrs.srcs, import_name = ctx.attrs.import_name, main = ctx.attrs.main)]

zig_module = rule(
    impl = _module_impl,
    attrs = {
        "import_name": attrs.string(),
        "main": attrs.source(),
        "srcs": attrs.list(attrs.source(), default = []),
    },
)

def _version_impl(ctx):
    out = ctx.actions.write("version.zig", 'pub const value = "{}";\n'.format(ctx.attrs.version))
    return [DefaultInfo(default_output = out), ZigModuleInfo(files = [], import_name = ctx.attrs.import_name, main = out)]

zig_version = rule(
    impl = _version_impl,
    attrs = {
        "import_name": attrs.string(default = "version"),
        "version": attrs.string(),
    },
)

def _translate_impl(ctx):
    zig = ctx.attrs._zig[ZigInfo]
    out = ctx.actions.declare_output("c.zig")
    ctx.actions.run(
        cmd_args(
            _SHELL,
            "-c",
            'out="$1"; export DOME_SYSTEM="$2" ZIG_GLOBAL_CACHE_DIR="$3" ZIG_LOCAL_CACHE_DIR="$3"; shift 3; exec "$@" >"$out"',
            "zig",
            out.as_output(),
            ctx.attrs.system,
            zig.cache,
            zig.zig,
            "translate-c",
            zig.flags,
            ctx.attrs.flags,
            ctx.attrs.header,
        ),
        category = "zig_translate_c",
    )
    return [DefaultInfo(default_output = out), ZigModuleInfo(files = [], import_name = ctx.attrs.import_name, main = out)]

zig_translate_c = rule(
    impl = _translate_impl,
    attrs = {
        "flags": attrs.list(attrs.string(), default = []),
        "header": attrs.source(),
        "import_name": attrs.string(default = "c"),
        "system": attrs.string(default = read_config("dome", "system", "unknown")),
        "_zig": attrs.default_only(attrs.toolchain_dep(default = "toolchains//:zig", providers = [ZigInfo])),
    },
)

def zig_binary(name, main, srcs, modules = [], deps = [], linker_flags = [], flags = [], verb = "build-obj", visibility = ["PUBLIC"], **kwargs):
    zig_object(
        name = name + "-object",
        flags = ["-fno-compiler-rt", "-fPIC"] + flags,
        main = main,
        modules = modules,
        srcs = srcs,
        verb = verb,
        exec_compatible_with = ["//build/platforms:large"],
        **kwargs
    )
    native.prebuilt_cxx_library(
        name = name + "-code",
        preferred_linkage = "static",
        static_lib = ":{}-object".format(name),
        static_pic_lib = ":{}-object".format(name),
        **kwargs
    )
    native.cxx_binary(
        name = name,
        linker_flags = linker_flags,
        visibility = visibility,
        deps = [":{}-code".format(name), "//build/zig:compiler-rt"] + deps,
        **kwargs
    )

def zig_test(name, env = {}, files = {}, flags = [], **kwargs):
    zig_binary(name = name + "-bin", verb = "test-obj", flags = ["--test-no-exec"] + flags, **kwargs)
    staged_test(
        name = name,
        env = env,
        files = files,
        test = ":{}-bin".format(name),
        visibility = ["PUBLIC"],
    )

_SETUP = """set -eu
here=$PWD
zig=$1; shared=$2; files=$3; out=$here/$4; packages=$5; shift 5
tmp=$(mktemp -d "${TMPDIR:-/tmp}/zig-build.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/home" "$tmp/src"
cp -RL "$files/." "$tmp/src/"
chmod -R u+w "$tmp/src"
export HOME=$tmp/home
"""

_FETCH = _SETUP + """cd "$tmp/src"
kept=$packages/zig-$(cat build.zig.zon | cksum | tr ' ' -)
if [ ! -d "$kept" ]; then
    mkdir -p "$packages"
    ZIG_GLOBAL_CACHE_DIR=$tmp/cache ZIG_LOCAL_CACHE_DIR=$tmp/local "$zig" build --fetch
    cp -R "$tmp/cache/p" "$kept.$$"
    [ ! -d "$kept" ] && mv "$kept.$$" "$kept" 2>/dev/null || rm -rf "$kept.$$"
fi
cp -R "$kept" "$out"
"""

_BUILD = _SETUP + """mkdir -p "$shared/p"
for package in "$packages"/*; do
    name=${package##*/}
    [ -e "$shared/p/$name" ] && continue
    cp -RL "$package" "$tmp/$name"
    mv -n "$tmp/$name" "$shared/p/$name" || [ -e "$shared/p/$name" ]
done
cd "$tmp/src"
ZIG_GLOBAL_CACHE_DIR=$shared ZIG_LOCAL_CACHE_DIR=$shared "$zig" build "$@" --prefix "$tmp/out"
if [ -d "$tmp/out/bin" ]; then cp "$tmp/out/bin/${out##*/}" "$out"; else : >"$out"; fi
"""

def _build_impl(ctx):
    zig = ctx.attrs._zig[ZigInfo]
    manifest = {file.short_path: file for file in ctx.attrs.srcs if file.short_path.startswith("build.zig")}
    packages = ctx.actions.declare_output("packages", dir = True)
    ctx.actions.run(
        cmd_args(_SHELL, "-c", _FETCH, "zig", zig.zig, zig.cache, ctx.actions.copied_dir("manifest", manifest), packages.as_output(), STORE),
        category = "zig_packages",
        allow_cache_upload = True,
    )
    out = ctx.actions.declare_output(ctx.attrs.out)
    target = ["-Dtarget=" + _ZIG_BUILD_TARGET] if _ZIG_BUILD_TARGET else []
    ctx.actions.run(
        cmd_args(_SHELL, "-c", _BUILD, "zig", zig.zig, zig.cache, ctx.actions.symlinked_dir("source", {file.short_path: file for file in ctx.attrs.srcs}), out.as_output(), packages, target + ctx.attrs.args),
        category = "zig_build",
    )
    if not ctx.attrs.test:
        return [DefaultInfo(default_output = out), RunInfo(args = [out])]
    return [
        DefaultInfo(default_output = out),
        ExternalRunnerTestInfo(type = "custom", command = ["test", "-e", out], run_from_project_root = True, use_project_relative_paths = True),
    ]

zig_build = rule(
    impl = _build_impl,
    attrs = {
        "args": attrs.list(attrs.string(), default = []),
        "out": attrs.string(),
        "srcs": attrs.list(attrs.source()),
        "test": attrs.bool(default = False),
        "_zig": attrs.default_only(attrs.toolchain_dep(default = "toolchains//:zig", providers = [ZigInfo])),
    },
)
