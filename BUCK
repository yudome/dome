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
        "dome-app": "//apps/dome:bundle" if host_info().os.is_macos else "//apps/dome:dome-app",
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
        "agentd": "//daemon/agent/crates/agentd:agentd",
        "dome-remote": "//daemon/agent/crates/remote:dome-remote",
        "dome-speech": "//daemon/agent/crates/voice:dome-speech",
        "lupa": "//daemon/agent/crates/lupa:lupa-bin",
    },
    visibility = ["PUBLIC"],
)

filegroup(
    name = "hypr",
    srcs = {file.removeprefix("config/hypr/"): file for file in glob(["config/hypr/**"])},
    visibility = ["PUBLIC"],
)

[
    filegroup(
        name = name,
        srcs = {file.removeprefix(name + "/"): file for file in glob([name + "/**"])},
        visibility = ["PUBLIC"],
    )
    for name in ["plugins", "settings", "templates"]
]

export_file(
    name = "icon.png",
    src = "icon.png",
    visibility = ["PUBLIC"],
)

export_file(
    name = "favicon.png",
    src = "favicon.png",
    visibility = ["PUBLIC"],
)

export_file(
    name = "versions.lua",
    src = "tests/hypr/versions.lua",
    visibility = ["PUBLIC"],
)
