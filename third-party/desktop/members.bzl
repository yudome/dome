MEMBERS = {
    "daemon/agent/crates/client": {
        "crate": "yudae_client",
        "dev": [
            "//third-party/desktop:tempfile",
        ],
        "normal": [
            "//third-party/desktop:serde",
            "//third-party/desktop:serde_json",
            "//third-party/desktop:tokio",
        ],
    },
    "daemon/agent/crates/core": {
        "crate": "dome_core",
        "dev": [
            "//third-party/desktop:tokio",
        ],
        "normal": [
            "//daemon/agent/crates/memory:memory-app",
            "//third-party/desktop:anyhow",
            "//third-party/desktop:futures",
            "//third-party/desktop:inventory",
            "//third-party/desktop:psychoscript",
            "//third-party/desktop:schemars",
            "//third-party/desktop:serde",
            "//third-party/desktop:serde_json",
            "//third-party/desktop:tokio",
        ],
    },
    "daemon/agent/crates/memory": {
        "crate": "dome_memory",
        "dev": [
            "//third-party/desktop:tokio",
        ],
        "normal": [
            "//daemon/agent/crates/client:client-app",
            "//third-party/desktop:anyhow",
            "//third-party/desktop:futures",
            "//third-party/desktop:serde",
            "//third-party/desktop:serde_json",
        ],
    },
    "daemon/agent/crates/remote": {
        "crate": "dome_remote",
        "dev": [
            "//third-party/desktop:tempfile",
        ],
        "normal": [
            "//daemon/agent/crates/client:client-app",
            "//daemon/agent/crates/core:core-app",
            "//third-party/desktop:anyhow",
            "//third-party/desktop:base64",
            "//third-party/desktop:iroh",
            "//third-party/desktop:ring",
            "//third-party/desktop:serde",
            "//third-party/desktop:serde_json",
            "//third-party/desktop:tokio",
        ],
    },
    "apps/dome": {
        "crate": "dome_app",
        "dev": [
            "//daemon/agent/crates/client:client-app",
            "//third-party/desktop:tempfile",
        ],
        "normal": [
            "//daemon/agent/crates/core:core-app",
            "//daemon/agent/crates/remote:remote-app",
            "//desktop/kit:kit",
            "//third-party/desktop:anyhow",
            "//third-party/desktop:base64",
            "//third-party/desktop:iroh",
            "//third-party/desktop:rune",
            "//third-party/desktop:rune-audio",
            "//third-party/desktop:rune-notify",
            "//third-party/desktop:serde",
            "//third-party/desktop:serde_json",
            "//third-party/desktop:tokio",
        ],
    },
    "desktop/check": {
        "crate": "check",
        "dev": [
            "//desktop/kit:kit",
            "//desktop/run:run",
        ],
        "normal": [
            "//third-party/desktop:proc-macro2",
            "//third-party/desktop:quote",
            "//third-party/desktop:serde",
            "//third-party/desktop:serde_json",
            "//third-party/desktop:syn",
            "//third-party/desktop:toml",
        ],
    },
    "desktop/examples": {
        "crate": "examples",
        "dev": [
        ],
        "normal": [
            "//desktop/kit:kit",
            "//desktop/run:run",
            "//desktop/source:source",
        ],
    },
    "desktop/kit": {
        "crate": "kit",
        "dev": [
        ],
        "normal": [
            "//desktop/kit/macro:macro",
            "//desktop/kit/theme:theme",
            "//third-party/desktop:rune",
            "//third-party/desktop:rune-fs-watch",
            "//third-party/desktop:rune-wgsl",
        ],
    },
    "desktop/kit/macro": {
        "crate": "kit_macro",
        "dev": [
        ],
        "normal": [
            "//desktop/kit/theme:theme",
        ],
    },
    "desktop/kit/theme": {
        "crate": "kit_theme",
        "dev": [
        ],
        "normal": [
            "//third-party/desktop:toml",
        ],
    },
    "desktop/run": {
        "crate": "run",
        "dev": [
        ],
        "normal": [
            "//desktop/kit:kit",
            "//desktop/source:source",
        ],
    },
    "desktop/shell": {
        "crate": "dome_shell",
        "dev": [
        ],
        "normal": [
            "//desktop/kit:kit",
            "//desktop/run:run",
            "//desktop/source:source",
            "//third-party/desktop:libc",
            "//third-party/desktop:zeroize",
        ],
    },
    "desktop/source": {
        "crate": "source",
        "dev": [
        ],
        "normal": [
            "//third-party/desktop:serde",
            "//third-party/desktop:serde_json",
        ],
    },
}
