def _bundle_impl(ctx):
    app = ctx.actions.declare_directory("Dome.app")
    ctx.actions.run_shell(
        inputs = [ctx.executable.binary, ctx.file.plist, ctx.file.icon],
        outputs = [app],
        mnemonic = "MacBundle",
        command = """set -eu
contents=$1/Contents
icons=$(/usr/bin/mktemp -d)
trap '/bin/rm -rf "$icons"' EXIT
/bin/mkdir -p "$contents/MacOS" "$contents/Resources" "$icons/dome.iconset"
for size in 16 32 128 256 512; do
    /usr/bin/sips -z $size $size "$4" --out "$icons/dome.iconset/icon_${size}x$size.png" >/dev/null
    /usr/bin/sips -z $((size * 2)) $((size * 2)) "$4" --out "$icons/dome.iconset/icon_${size}x$size@2x.png" >/dev/null
done
/usr/bin/iconutil -c icns -o "$contents/Resources/dome.icns" "$icons/dome.iconset"
/bin/cp "$2" "$contents/MacOS/dome-app"
/bin/cp "$3" "$contents/Info.plist"
/bin/chmod -R u+w "$1"
/usr/bin/codesign --force --sign - "$1"
""",
        arguments = [app.path, ctx.executable.binary.path, ctx.file.plist.path, ctx.file.icon.path],
    )
    return [DefaultInfo(files = depset([app]))]

mac_bundle = rule(
    implementation = _bundle_impl,
    attrs = {
        "binary": attr.label(executable = True, cfg = "target", mandatory = True),
        "plist": attr.label(allow_single_file = True, mandatory = True),
        "icon": attr.label(allow_single_file = True, mandatory = True),
    },
)
