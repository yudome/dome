STORE = read_root_config("dome", "downloads", "/tmp/dome-downloads")
_SHELL = read_root_config("dome", "sh", "/bin/sh")
_PYTHON = read_root_config("dome", "python", "python3")

_FETCH = """set -eu
tool=$1 kind=$2 store=$3 out=$4 sha=$5 prefix=$6 python=$7
shift 7
if [ ! -f "$store/$sha" ] || [ "$(sha256sum < "$store/$sha")" != "$sha  -" ]; then
    "$python" "$tool" download "$store" "$out" "$sha" "$prefix" "$@"
fi
if [ "$kind" = file ]; then
    mkdir -p "${out%/*}"
    exec cp "$store/$sha" "$out"
fi
mkdir -p "$out"
exec tar -xzf "$store/$sha" -C "$out" --strip-components=1 -- "$prefix"
"""

def _run(ctx, out, kind, args, category):
    crate = kind == "archive" and ctx.label.name.endswith(".crate") and args[1] and "/" not in args[1]
    if host_info().os.is_linux and (kind == "file" or crate):
        command = [_SHELL, "-c", _FETCH, "fetch", ctx.attrs._tool, kind, STORE, out.as_output(), args[0], args[1], _PYTHON] + args[2:]
    else:
        command = [_PYTHON, ctx.attrs._tool, kind, STORE, out.as_output()] + args
    ctx.actions.run(
        cmd_args(command),
        category = category,
        allow_cache_upload = True,
    )

def _provide(ctx, out):
    return [DefaultInfo(
        default_output = out,
        sub_targets = {path: [DefaultInfo(default_output = out.project(path))] for path in ctx.attrs.sub_targets},
    )]

def _http_impl(ctx):
    archive = ctx.attrs.archive
    out = ctx.actions.declare_output(ctx.label.name, dir = archive)
    _run(ctx, out, "archive" if archive else "file", [ctx.attrs.sha256, ctx.attrs.strip_prefix] + ctx.attrs.urls, "fetch")
    return _provide(ctx, out)

def _git_impl(ctx):
    out = ctx.actions.declare_output(ctx.label.name.removesuffix(".git"), dir = True)
    _run(ctx, out, "git", [ctx.attrs.repo, ctx.attrs.rev] + ctx.attrs.sub_targets, "git_fetch")
    return _provide(ctx, out)

_SHARED = {
    "sub_targets": attrs.list(attrs.string(), default = []),
    "_tool": attrs.default_only(attrs.source(default = "//build:fetch.py")),
}

_http = rule(
    impl = _http_impl,
    attrs = _SHARED | {
        "archive": attrs.bool(),
        "sha256": attrs.string(),
        "size_bytes": attrs.option(attrs.int(), default = None),
        "strip_prefix": attrs.string(default = ""),
        "urls": attrs.list(attrs.string()),
    },
)

dome_git = rule(
    impl = _git_impl,
    attrs = _SHARED | {
        "repo": attrs.string(),
        "rev": attrs.string(),
    },
)

def dome_archive(**kwargs):
    _http(archive = True, **kwargs)

def dome_file(**kwargs):
    _http(archive = False, **kwargs)
