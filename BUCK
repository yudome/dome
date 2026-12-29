[
    alias(
        name = name,
        actual = actual,
        visibility = ["PUBLIC"],
    )
    for name, actual in {
        "build-index": "//daemon:build-index",
        "daemon": "//daemon:yudaemond",
        "daemon-c": "//daemon:daemon_c",
        "daemon-headless": "//daemon:yudaemond-headless",
        "daemon-sim": "//daemon:yudaemond-sim",
        "daemon-tests": "//daemon:daemon-tests",
        "dome-app": "//app:bundle" if host_info().os.is_macos else "//app:dome-app",
        "dome": "//desktop/shell:shell",
        "malta": "//apps/malta:mt",
        "malta-tests": "//apps/malta:tests",
        "oculus": "//apps/oculus:oculus",
        "oculus-tests": "//apps/oculus:tests",
        "theme-cover": "//daemon:theme-cover",
    }.items()
]

filegroup(
    name = "lupa",
    srcs = {
        "agentd": "//agent/crates/agentd:agentd",
        "dome-remote": "//agent/crates/remote:dome-remote",
        "dome-speech": "//agent/crates/voice:dome-speech",
        "lupa": "//agent/crates/lupa:lupa-bin",
    },
    visibility = ["PUBLIC"],
)

[
    filegroup(
        name = name,
        srcs = {file.removeprefix(name + "/"): file for file in glob([name + "/**"])},
        visibility = ["PUBLIC"],
    )
    for name in ["hypr", "plugins", "settings", "templates"]
]

filegroup(
    name = "bench",
    srcs = {file.removeprefix("agent/bench/"): file for file in glob(["agent/bench/**"])},
    visibility = ["PUBLIC"],
)

filegroup(
    name = "desktop_src",
    srcs = {file.removeprefix("desktop/"): file for file in glob(["desktop/**"])},
    visibility = ["PUBLIC"],
)

export_file(
    name = "versions.lua",
    src = "tests/hypr/versions.lua",
    visibility = ["PUBLIC"],
)
