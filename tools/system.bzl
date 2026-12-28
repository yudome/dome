_WAYLAND_PROTOCOLS = {
    "xdg-shell": "/usr/share/wayland-protocols/stable/xdg-shell/xdg-shell.xml",
    "viewporter": "/usr/share/wayland-protocols/stable/viewporter/viewporter.xml",
    "fractional-scale-v1": "/usr/share/wayland-protocols/staging/fractional-scale/fractional-scale-v1.xml",
    "alpha-modifier-v1": "/usr/share/wayland-protocols/staging/alpha-modifier/alpha-modifier-v1.xml",
    "ext-image-capture-source-v1": "/usr/share/wayland-protocols/staging/ext-image-capture-source/ext-image-capture-source-v1.xml",
    "ext-image-copy-capture-v1": "/usr/share/wayland-protocols/staging/ext-image-copy-capture/ext-image-copy-capture-v1.xml",
    "ext-foreign-toplevel-list-v1": "/usr/share/wayland-protocols/staging/ext-foreign-toplevel-list/ext-foreign-toplevel-list-v1.xml",
    "ext-idle-notify-v1": "/usr/share/wayland-protocols/staging/ext-idle-notify/ext-idle-notify-v1.xml",
    "cursor-shape-v1": "/usr/share/wayland-protocols/staging/cursor-shape/cursor-shape-v1.xml",
    "tablet-unstable-v2": "/usr/share/wayland-protocols/unstable/tablet/tablet-unstable-v2.xml",
}

def _system_repo_impl(rctx):
    # headers are copied from /usr/include into the repo
    for name, path in _WAYLAND_PROTOCOLS.items():
        rctx.file("wayland/" + name + ".xml", rctx.read(path))
    rctx.symlink("/usr/bin/wayland-scanner", "wayland-scanner")
    paths = [
        "EGL", "GLES2", "GLES3", "KHR", "libavcodec", "libavformat", "libavutil",
        "libswscale", "libswresample", "SDL3", "mpv", "freetype2/freetype", "systemd",
        "fontconfig", "libpng16", "xkbcommon", "polkit-1", "glib-2.0", "gio-unix-2.0",
        "pipewire-0.3", "spa-0.2", "webp", "freetype2/ft2build.h", "turbojpeg.h",
    ]
    result = rctx.execute(["sh", "-c", "cp -RL " + " ".join(["/usr/include/" + p for p in paths]) + " . && cp -RL /usr/lib/glib-2.0/include/glibconfig.h ."])
    if result.return_code != 0:
        fail("copying system headers failed: " + result.stderr)
    rctx.file("BUILD.bazel", """load("@rules_cc//cc:defs.bzl", "cc_library")

exports_files(
    ["defs.bzl", "wayland-scanner", "ft2build.h", "turbojpeg.h"] + glob(["wayland/*.xml"]),
)

cc_library(
    name = "headers",
    hdrs = glob([
        "EGL/**", "GLES2/**", "GLES3/**", "KHR/**", "libavcodec/**",
        "libavformat/**", "libavutil/**", "libswscale/**", "libswresample/**",
        "SDL3/**", "mpv/**", "freetype/**", "systemd/**", "fontconfig/**",
        "libpng16/**", "xkbcommon/**", "polkit-1/**", "glib-2.0/**",
        "gio-unix-2.0/**", "pipewire-0.3/**", "spa-0.2/**", "webp/**",
    ]) + ["ft2build.h", "turbojpeg.h", "glibconfig.h"],
    includes = [".", "polkit-1", "glib-2.0", "gio-unix-2.0", "pipewire-0.3", "spa-0.2"],
    visibility = ["//visibility:public"],
)
""")
    rctx.file("defs.bzl", """\
DAEMON_INCLUDES = [
    "/usr/include",
    "/usr/include/polkit-1",
    "/usr/include/glib-2.0",
    "/usr/include/gio-unix-2.0",
    "/usr/lib/glib-2.0/include",
    "/usr/include/pipewire-0.3",
    "/usr/include/spa-0.2",
    "/usr/include/freetype2",
]
DAEMON_LIBS = [
    "c", "m", "systemd", "polkit-gobject-1", "gio-2.0", "gobject-2.0", "glib-2.0",
    "wayland-client", "wayland-egl", "EGL", "GLESv2", "turbojpeg", "webp",
    "avformat", "avcodec", "avutil", "swscale", "swresample", "pipewire-0.3",
    "ghostty-vt", "freetype", "xkbcommon",
]
DAEMON_LIBDIR = "/usr/lib"
OCULUS_INCLUDES = [
    "/usr/include",
    "/usr/include/freetype2",
    "/usr/include/libpng16",
]
OCULUS_LIBS = [
    "mpv", "SDL3", "freetype", "avformat", "avcodec", "avutil", "swscale",
    "systemd", "fontconfig", "OpenGL", "pthread",
]
OCULUS_LIBDIR = "/usr/lib"
WAYLAND_PROTOCOLS = %s
""" % repr(sorted(_WAYLAND_PROTOCOLS.keys())))

system_repo = repository_rule(_system_repo_impl)
