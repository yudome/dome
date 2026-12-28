def _bundle_impl(ctx):
    app = ctx.actions.declare_directory("Dome.app")
    ctx.actions.run_shell(
        inputs = [ctx.executable.binary, ctx.file.plist, ctx.file.icon],
        outputs = [app],
        mnemonic = "MacBundle",
        command = """set -eu
contents=$1/Contents
/bin/mkdir -p "$contents/MacOS" "$contents/Resources"
/bin/cp "$4" "$contents/Resources/dome.icns"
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
