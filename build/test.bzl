_STAGED = """set -eu
bin=$1; stage=$PWD/$2; shift 2
case "$bin" in /*) ;; *) bin=$PWD/$bin ;; esac
here=$(mktemp -d "${TMPDIR:-/tmp}/dome-test.XXXXXX")
trap 'rm -rf "$here"' EXIT
for entry in "$stage"/*; do ln -s "$entry" "$here/"; done
cd "$here"
"$bin" "$@"
"""

def _impl(ctx):
    files = {}
    for path, dep in ctx.attrs.files.items():
        files[path] = dep if isinstance(dep, Artifact) else dep[DefaultInfo].default_outputs[0]
    stage = ctx.actions.symlinked_dir("stage", files)
    command = [
        "/bin/sh",
        "-c",
        _STAGED,
        "test",
        ctx.attrs.test[RunInfo],
        stage,
    ] + ctx.attrs.args
    return [
        DefaultInfo(default_output = stage, other_outputs = [ctx.attrs.test[RunInfo]]),
        RunInfo(args = cmd_args(command)),
        ExternalRunnerTestInfo(
            type = "custom",
            command = command,
            env = ctx.attrs.env,
            labels = ctx.attrs.labels,
            run_from_project_root = True,
            use_project_relative_paths = True,
        ),
    ]

staged_test = rule(
    impl = _impl,
    attrs = {
        "args": attrs.list(attrs.arg(), default = []),
        "env": attrs.dict(attrs.string(), attrs.arg(), default = {}),
        "files": attrs.dict(attrs.string(), attrs.one_of(attrs.source(allow_directory = True), attrs.dep()), default = {}),
        "labels": attrs.list(attrs.string(), default = []),
        "test": attrs.dep(providers = [RunInfo]),
    },
)

def _script_impl(ctx):
    files = {path: dep[DefaultInfo].default_outputs[0] for path, dep in ctx.attrs.files.items()}
    stage = ctx.actions.symlinked_dir("stage", files)
    command = cmd_args(
        "/bin/sh",
        "-c",
        'export TEST_SRCDIR="$PWD/$1" TEST_WORKSPACE=.; exec python3 "$2"',
        "test",
        stage,
        ctx.attrs.script,
        hidden = ctx.attrs.srcs,
    )
    return [
        DefaultInfo(default_output = stage),
        RunInfo(args = command),
        ExternalRunnerTestInfo(
            type = "custom",
            command = [command],
            run_from_project_root = True,
            use_project_relative_paths = True,
        ),
    ]

script_test = rule(
    impl = _script_impl,
    attrs = {
        "files": attrs.dict(attrs.string(), attrs.dep(), default = {}),
        "script": attrs.source(),
        "srcs": attrs.list(attrs.source(), default = []),
    },
)
