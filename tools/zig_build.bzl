def _toolchain(ctx):
    return ctx.toolchains["@rules_zig//zig:toolchain_type"].zigtoolchaininfo

def _copy_packages_script():
    return """
copy_packages() {
  cache="$1"
  manifest="$2"
  src="$cache/src"
  mkdir -p "$src" "$cache/p"
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    pkg=${f#*zig_packages+}
    pkg=${pkg%%/*}
    rest=${f#*zig_packages+$pkg/}
    if [ "$rest" = "$f" ]; then continue; fi
    case "$rest" in
      BUILD.bazel|REPO.bazel|module_manifest.json) continue ;;
    esac
    mkdir -p "$src/$pkg/$(dirname "$rest")"
    cp "$f" "$src/$pkg/$rest"
  done < "$manifest"
  for d in "$src"/*; do
    [ -d "$d" ] || continue
    pkg=$(basename "$d")
    tar czf "$cache/p/$pkg.tar.gz" -C "$src" "$pkg"
  done
}
"""

def _package_manifest(ctx):
    files = ctx.files.vaxis + ctx.files.uucode
    manifest = ctx.actions.declare_file(ctx.label.name + "_packages.txt")
    ctx.actions.write(manifest, "\n".join([f.path for f in files]) + "\n")
    return files, manifest

def _malta_binary_impl(ctx):
    tc = _toolchain(ctx)
    zig = tc.zig_exe.file
    lib = tc.zig_lib.file
    out = ctx.actions.declare_file(ctx.attr.out_name)
    pkg_files, manifest = _package_manifest(ctx)
    inputs = depset(ctx.files.srcs + pkg_files + [zig, lib, tc.validation, manifest])
    args = []
    if ctx.var.get("COMPILATION_MODE", "") == "opt":
        args.append("-Drelease=true")
    zigcache = ctx.var.get("RULES_ZIG_CACHE_PREFIX", "/tmp/zig-cache")
    cmd = """
set -e
root=$PWD
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
zigcache="%s"
mkdir -p "$tmp/src" "$tmp/home" "$tmp/cache/p" "$zigcache"
cp -RL "%s/." "$tmp/src/"
%s
copy_packages "$tmp/cache" "$root/%s"
cd "$tmp/src"
ZIG_GLOBAL_CACHE_DIR="$zigcache" ZIG_LOCAL_CACHE_DIR="$zigcache" HOME="$tmp/home" \
  "$root/%s" build %s --prefix "$tmp/out"
cp "$tmp/out/bin/mt" "$root/%s"
chmod +x "$root/%s"
""" % (zigcache, ctx.label.package, _copy_packages_script(), manifest.path, zig.path, " ".join(args), out.path, out.path)
    ctx.actions.run_shell(
        command=cmd,
        inputs=inputs,
        outputs=[out],
        mnemonic="ZigBuild",
        progress_message="zig build %s" % ctx.label,
    )
    return [DefaultInfo(executable=out, files=depset([out]))]

malta_binary = rule(
    implementation=_malta_binary_impl,
    attrs={
        "srcs": attr.label_list(allow_files=True),
        "vaxis": attr.label_list(allow_files=True),
        "uucode": attr.label_list(allow_files=True),
        "out_name": attr.string(default="mt"),
    },
    executable=True,
    toolchains=["@rules_zig//zig:toolchain_type"],
)

def _malta_test_impl(ctx):
    tc = _toolchain(ctx)
    zig = tc.zig_exe.file
    lib = tc.zig_lib.file
    pkg_files, manifest = _package_manifest(ctx)
    inputs = depset(ctx.files.srcs + pkg_files + [zig, lib, tc.validation, manifest])
    out = ctx.actions.declare_file(ctx.label.name + ".sh")
    marker = ctx.actions.declare_file(ctx.label.name + ".marker")
    zigcache = ctx.var.get("RULES_ZIG_CACHE_PREFIX", "/tmp/zig-cache")
    cmd = """
set -e
root=$PWD
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
zigcache="%s"
mkdir -p "$tmp/src" "$tmp/home" "$tmp/cache/p" "$zigcache"
cp -RL "%s/." "$tmp/src/"
%s
copy_packages "$tmp/cache" "$root/%s"
cd "$tmp/src"
ZIG_GLOBAL_CACHE_DIR="$zigcache" ZIG_LOCAL_CACHE_DIR="$zigcache" HOME="$tmp/home" \
  "$root/%s" build test --summary all
touch "%s"
""" % (zigcache, ctx.label.package, _copy_packages_script(), manifest.path, zig.path, marker.path)
    ctx.actions.run_shell(
        command=cmd,
        inputs=inputs,
        outputs=[marker],
        mnemonic="ZigTest",
        progress_message="zig build test %s" % ctx.label,
    )
    ctx.actions.write(out, "#!/bin/sh\nexit 0\n", is_executable=True)
    return [DefaultInfo(executable=out)]

malta_test = rule(
    implementation=_malta_test_impl,
    attrs={
        "srcs": attr.label_list(allow_files=True),
        "vaxis": attr.label_list(allow_files=True),
        "uucode": attr.label_list(allow_files=True),
    },
    test=True,
    toolchains=["@rules_zig//zig:toolchain_type"],
)
