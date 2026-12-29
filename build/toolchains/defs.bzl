load(
    "@prelude//cxx:cxx_toolchain_types.bzl",
    "BinaryUtilitiesInfo",
    "CCompilerInfo",
    "CxxCompilerInfo",
    "CxxInternalTools",
    "CxxPlatformInfo",
    "CxxToolchainInfo",
    "AsCompilerInfo",
    "AsmCompilerInfo",
    "DepTrackingMode",
    "HeaderMode",
    "LinkerInfo",
    "LinkerType",
    "PicBehavior",
    "RuntimeDependencyHandling",
    "ShlibInterfacesMode",
)
load("@prelude//linking:types.bzl", "LinkStyle", "LtoMode")
load("@prelude//python_bootstrap:toolchain.bzl", "PythonBootstrapToolchainInfo")
load("@prelude//rust:rust_toolchain.bzl", "PanicRuntime", "RustToolchainInfo")

ZigInfo = provider(fields = {"cache": str, "flags": list[str], "zig": RunInfo})

def _rust_impl(ctx):
    home = ctx.attrs.home
    return [
        DefaultInfo(),
        RustToolchainInfo(
            clippy_driver = RunInfo(args = [home + "/bin/clippy-driver"]),
            compiler = RunInfo(args = [home + "/bin/rustc"] if not ctx.attrs.state else [ctx.attrs.shell, ctx.attrs._wrapper, home + "/bin/rustc", ctx.attrs.state, ctx.attrs._tool]),
            default_edition = "2024",
            nightly_features = False,
            panic_runtime = PanicRuntime("unwind"),
            rustc_flags = ctx.attrs.rustc_flags,
            rustc_target_triple = ctx.attrs.triple,
            rustdoc = RunInfo(args = [home + "/bin/rustdoc"]),
        ),
    ]

dome_rust_toolchain = rule(
    impl = _rust_impl,
    attrs = {
        "home": attrs.string(),
        "rustc_flags": attrs.list(attrs.string(), default = []),
        "shell": attrs.string(default = "/bin/sh"),
        "state": attrs.string(default = ""),
        "triple": attrs.string(),
        "_tool": attrs.default_only(attrs.source(default = "root//build:rustc.py")),
        "_wrapper": attrs.default_only(attrs.source(default = "root//build:rustc.sh")),
    },
    is_toolchain_rule = True,
)

def _zig_impl(ctx):
    return [DefaultInfo(), ZigInfo(cache = ctx.attrs.cache, flags = ctx.attrs.flags, zig = RunInfo(args = [ctx.attrs.home + "/zig"]))]

dome_zig_toolchain = rule(
    impl = _zig_impl,
    attrs = {
        "cache": attrs.string(),
        "flags": attrs.list(attrs.string(), default = []),
        "home": attrs.string(),
    },
    is_toolchain_rule = True,
)

def _cxx_impl(ctx):
    mac = ctx.attrs.mac
    cc = RunInfo(args = [ctx.attrs.env, "DOME_SYSTEM=" + ctx.attrs.system, ctx.attrs.cc])
    cxx = RunInfo(args = [ctx.attrs.env, "DOME_SYSTEM=" + ctx.attrs.system, ctx.attrs.cxx])
    kind = "clang" if mac else "gcc"
    return [
        DefaultInfo(),
        CxxToolchainInfo(
            as_compiler_info = AsCompilerInfo(compiler = cc, compiler_type = kind),
            asm_compiler_info = AsmCompilerInfo(compiler = cc, compiler_type = kind),
            binary_utilities_info = BinaryUtilitiesInfo(
                dwp = None,
                nm = RunInfo(args = [ctx.attrs.nm]),
                objcopy = RunInfo(args = [ctx.attrs.objcopy]),
                objdump = RunInfo(args = [ctx.attrs.objdump]),
                ranlib = RunInfo(args = [ctx.attrs.ranlib]),
                strip = RunInfo(args = [ctx.attrs.strip]),
            ),
            bolt_enabled = False,
            c_compiler_info = CCompilerInfo(compiler = cc, compiler_flags = ctx.attrs.flags, compiler_type = kind, preprocessor_flags = []),
            cpp_dep_tracking_mode = DepTrackingMode("makefile"),
            cxx_compiler_info = CxxCompilerInfo(compiler = cxx, compiler_flags = ctx.attrs.flags, compiler_type = kind, preprocessor_flags = []),
            header_mode = HeaderMode("symlink_tree_only"),
            internal_tools = ctx.attrs.internal_tools[CxxInternalTools],
            linker_info = LinkerInfo(
                archive_objects_locally = False,
                archiver = RunInfo(args = [ctx.attrs.ar]),
                archiver_supports_argfiles = not mac,
                archiver_type = "bsd" if mac else "gnu",
                binary_extension = "",
                generate_linker_maps = False,
                independent_shlib_interface_linker_flags = [],
                is_pdb_generated = False,
                link_binaries_locally = False,
                link_libraries_locally = False,
                link_style = LinkStyle("static_pic"),
                link_weight = 1,
                linker = cc,
                linker_flags = ctx.attrs.link_flags,
                lto_mode = LtoMode("none"),
                object_file_extension = "o",
                post_linker_flags = [],
                shared_dep_runtime_ld_flags = [],
                shared_library_name_default_prefix = "lib",
                shared_library_name_format = "{}.dylib" if mac else "{}.so",
                shared_library_versioned_name_format = "{}.{}.dylib" if mac else "{}.so.{}",
                shlib_interfaces = ShlibInterfacesMode("disabled"),
                static_dep_runtime_ld_flags = [],
                static_library_extension = "a",
                static_pic_dep_runtime_ld_flags = [],
                type = LinkerType("darwin" if mac else "gnu"),
                use_archiver_flags = True,
            ),
            pic_behavior = PicBehavior("always_enabled" if mac else "supported"),
            runtime_dependency_handling = RuntimeDependencyHandling("no_symlink"),
            use_dep_files = True,
        ),
        CxxPlatformInfo(name = "macos" if mac else "linux"),
    ]

dome_cxx_toolchain = rule(
    impl = _cxx_impl,
    attrs = {
        "ar": attrs.string(default = "/usr/bin/ar"),
        "cc": attrs.string(),
        "cxx": attrs.string(),
        "env": attrs.string(default = "/usr/bin/env"),
        "flags": attrs.list(attrs.string(), default = []),
        "internal_tools": attrs.default_only(attrs.exec_dep(providers = [CxxInternalTools], default = "prelude//cxx/tools:internal_tools")),
        "link_flags": attrs.list(attrs.string(), default = []),
        "mac": attrs.bool(),
        "nm": attrs.string(default = "/usr/bin/nm"),
        "objcopy": attrs.string(default = "/usr/bin/objcopy"),
        "objdump": attrs.string(default = "/usr/bin/objdump"),
        "ranlib": attrs.string(default = "/usr/bin/ranlib"),
        "strip": attrs.string(default = "/usr/bin/strip"),
        "system": attrs.string(),
    },
    is_toolchain_rule = True,
)


def _python_bootstrap_impl(ctx):
    return [
        DefaultInfo(),
        PythonBootstrapToolchainInfo(
            interpreter = cmd_args(
                ctx.attrs.shell,
                ctx.attrs.wrapper,
                ctx.attrs.python,
                ctx.attrs.shim,
                ctx.attrs.deps,
                ctx.attrs.filter,
                ctx.attrs.action,
            ),
        ),
    ]

dome_python_bootstrap_toolchain = rule(
    impl = _python_bootstrap_impl,
    attrs = {
        "deps": attrs.default_only(attrs.source(default = "root//build:fast_deps.py")),
        "filter": attrs.default_only(attrs.source(default = "root//build:fast_filter.py")),
        "python": attrs.string(default = "python3"),
        "shell": attrs.string(default = "/bin/sh"),
        "shim": attrs.default_only(attrs.source(default = "root//build/shims:asyncio.py")),
        "action": attrs.default_only(attrs.source(default = "root//build:rustc_action.py")),
        "wrapper": attrs.default_only(attrs.source(default = "root//build:python.sh")),
    },
    is_toolchain_rule = True,
)
