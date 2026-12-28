"""Runs a project's own build.zig and takes one program out of it."""

def _zig_build_impl(ctx):
    toolchain = ctx.toolchains["@rules_zig//zig:toolchain_type"].zigtoolchaininfo
    zig = toolchain.zig_exe.file
    out = ctx.actions.declare_file(ctx.attr.out or ctx.label.name)
    packages = ctx.actions.declare_file(ctx.label.name + "_packages.txt")
    ctx.actions.write(packages, "\n".join([f.path for f in ctx.files.packages]) + "\n")
    ctx.actions.run_shell(
        command = """
set -e
root=$PWD zig=$PWD/$1 packages=$PWD/$2 out=$PWD/$3 project=$4 zigcache=$5 bin=$6
shift 6
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/src" "$tmp/home" "$tmp/packages" "$zigcache/p"
cp -RL "$project/." "$tmp/src/"
while IFS= read -r f; do
  rest=${f#*zig_packages+}
  case "${rest#*/}" in BUILD.bazel|REPO.bazel|module_manifest.json) continue ;; esac
  mkdir -p "$tmp/packages/$(dirname "$rest")"
  cp "$f" "$tmp/packages/$rest"
done < "$packages"
for d in "$tmp/packages"/*; do
  name=$(basename "$d")
  [ -e "$zigcache/p/$name.tar.gz" ] && continue
  tar czf "$tmp/$name.tar.gz" -C "$tmp/packages" "$name"
  mv "$tmp/$name.tar.gz" "$zigcache/p/$name.tar.gz"
done
cd "$tmp/src"
ZIG_GLOBAL_CACHE_DIR=$zigcache ZIG_LOCAL_CACHE_DIR=$zigcache HOME=$tmp/home "$zig" build "$@" --prefix "$tmp/out"
cp "$tmp/out/bin/$bin" "$out"
chmod +x "$out"
""",
        arguments = [
            zig.path,
            packages.path,
            out.path,
            ctx.label.package,
            ctx.var.get("RULES_ZIG_CACHE_PREFIX", "/tmp/zig-cache"),
            ctx.attr.bin,
        ] + ctx.attr.steps + (["-Drelease=true"] if ctx.var["COMPILATION_MODE"] == "opt" else []),
        inputs = depset(ctx.files.srcs + ctx.files.packages + [zig, toolchain.zig_lib.file, toolchain.validation, packages]),
        outputs = [out],
        mnemonic = "ZigBuild",
        progress_message = "zig build %{label}",
    )
    return [DefaultInfo(executable = out, files = depset([out]))]

zig_build = rule(
    implementation = _zig_build_impl,
    attrs = {
        "srcs": attr.label_list(allow_files = True),
        "packages": attr.label_list(allow_files = True),
        "steps": attr.string_list(),
        "bin": attr.string(mandatory = True),
        "out": attr.string(),
    },
    executable = True,
    toolchains = ["@rules_zig//zig:toolchain_type"],
)
