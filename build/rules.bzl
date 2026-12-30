def _wayland_protocol_impl(ctx):
    out = ctx.actions.declare_output(ctx.attrs.out)
    xml = ctx.attrs.xml if ctx.attrs.xml != None else ctx.attrs.path
    ctx.actions.run(
        cmd_args(ctx.attrs.scanner, ctx.attrs.mode, xml, out.as_output()),
        category = "wayland_protocol",
        allow_cache_upload = True,
    )
    return [DefaultInfo(default_output = out)]

wayland_protocol = rule(
    impl = _wayland_protocol_impl,
    attrs = {
        "mode": attrs.string(),
        "out": attrs.string(),
        "path": attrs.string(default = ""),
        "scanner": attrs.string(),
        "xml": attrs.option(attrs.source(), default = None),
    },
)

def _launcher_index_impl(ctx):
    out = ctx.actions.declare_output(ctx.attrs.out)
    source = ctx.actions.symlinked_dir(
        "source",
        {path: dep[DefaultInfo].default_outputs[0] for path, dep in ctx.attrs.srcs.items()},
    )
    tool = ctx.attrs.tool[DefaultInfo].default_outputs[0]
    script = ctx.actions.write(
        "run.sh",
        '''set -eu
src=$1 tool=$2 out=$3
cache=$(mktemp -d)
trap 'rm -rf "$cache"' EXIT
cp -RL "$src/." "$cache/"
XDG_CACHE_HOME="$cache" "$tool" "$out"
''',
    )
    ctx.actions.run(
        cmd_args(ctx.attrs.shell, script, source, tool, out.as_output()),
        category = "launcher_index",
        allow_cache_upload = True,
    )
    return [DefaultInfo(default_output = out)]

launcher_index = rule(
    impl = _launcher_index_impl,
    attrs = {
        "out": attrs.string(),
        "shell": attrs.string(default = "/bin/sh"),
        "srcs": attrs.dict(attrs.string(), attrs.dep()),
        "tool": attrs.dep(),
    },
)

_RUSTC = read_root_config("dome", "rust", "/usr") + "/bin/rustc"
_CC = read_root_config("dome", "cc", "/usr/bin/cc")

def _bootstrap_rust_impl(ctx):
    out = ctx.actions.declare_output(ctx.label.name)
    ctx.actions.run(
        cmd_args(
            _RUSTC,
            "--edition=2024",
            "-Copt-level=2",
            "-Cpanic=abort",
            "-Cstrip=symbols",
            "-Clinker=" + _CC,
            ctx.attrs.src,
            "-o",
            out.as_output(),
        ),
        category = "bootstrap_rust",
        allow_cache_upload = True,
    )
    return [DefaultInfo(default_output = out), RunInfo(args = cmd_args(out))]

bootstrap_rust = rule(
    impl = _bootstrap_rust_impl,
    attrs = {"src": attrs.source()},
)
