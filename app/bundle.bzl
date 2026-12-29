_BUILD = """set -eu
contents=$1/Contents
/bin/mkdir -p "$contents/MacOS" "$contents/Resources"
/bin/cp "$4" "$contents/Resources/dome.icns"
/bin/cp "$2" "$contents/MacOS/dome-app"
/bin/cp "$3" "$contents/Info.plist"
/usr/bin/plutil -replace CFBundleShortVersionString -string "$5" "$contents/Info.plist"
/bin/chmod -R u+w "$1"
/usr/bin/codesign --force --sign - "$1"
"""

def _impl(ctx):
    app = ctx.actions.declare_output("Dome.app", dir = True)
    ctx.actions.run(
        cmd_args("/bin/sh", "-c", _BUILD, "bundle", app.as_output(), ctx.attrs.binary[DefaultInfo].default_outputs[0], ctx.attrs.plist, ctx.attrs.icon, ctx.attrs.version),
        allow_cache_upload = False,
        category = "mac_bundle",
    )
    return [DefaultInfo(default_output = app)]

mac_bundle = rule(
    impl = _impl,
    attrs = {
        "binary": attrs.dep(),
        "icon": attrs.source(),
        "plist": attrs.source(),
        "version": attrs.string(default = read_config("dome", "version", "dev")),
    },
)
