MEMBERS = {
    "apps/dome": {
        "crate": "dome_app",
        "dev": [
            "//daemon/agent/crates/client:client",
            "//third-party/rust:tempfile",
        ],
        "normal": [
            "//daemon/agent/crates/core:core",
            "//daemon/agent/crates/remote:remote",
            "//desktop/kit:kit",
            "//third-party/rust:anyhow",
            "//third-party/rust:base64",
            "//third-party/rust:iroh",
            "//third-party/rust:rune",
            "//third-party/rust:rune-audio",
            "//third-party/rust:rune-notify",
            "//third-party/rust:serde",
            "//third-party/rust:serde_json",
            "//third-party/rust:tokio",
        ],
    },
    "daemon/agent/crates/agentd": {
        "crate": "agentd",
        "dev": [
            "//daemon/agent/crates/lupa:lupa",
            "//third-party/rust:tempfile",
        ],
        "normal": [
            "//daemon/agent/crates/core:core",
            "//daemon/agent/crates/eyes:eyes",
            "//daemon/agent/crates/hand:hand",
            "//daemon/agent/crates/llm:llm",
            "//daemon/agent/crates/memory:memory",
            "//daemon/agent/crates/tools:tools",
            "//third-party/rust:anyhow",
            "//third-party/rust:futures",
            "//third-party/rust:serde",
            "//third-party/rust:serde_json",
            "//third-party/rust:tokio",
            "//third-party/rust:toml",
        ],
    },
    "daemon/agent/crates/bench": {
        "crate": "dome_bench",
        "dev": [
        ],
        "normal": [
            "//daemon/agent/crates/core:core",
            "//daemon/agent/crates/lupa:lupa",
            "//third-party/rust:anyhow",
            "//third-party/rust:serde",
            "//third-party/rust:serde_json",
            "//third-party/rust:tokio",
            "//third-party/rust:toml",
        ],
    },
    "daemon/agent/crates/client": {
        "crate": "dome_client",
        "dev": [
            "//third-party/rust:tempfile",
        ],
        "normal": [
            "//third-party/rust:serde",
            "//third-party/rust:serde_json",
            "//third-party/rust:tokio",
        ],
    },
    "daemon/agent/crates/core": {
        "crate": "dome_core",
        "dev": [
            "//third-party/rust:tokio",
        ],
        "normal": [
            "//daemon/agent/crates/memory:memory",
            "//third-party/rust:anyhow",
            "//third-party/rust:futures",
            "//third-party/rust:inventory",
            "//third-party/rust:psychoscript",
            "//third-party/rust:schemars",
            "//third-party/rust:serde",
            "//third-party/rust:serde_json",
            "//third-party/rust:tokio",
        ],
    },
    "daemon/agent/crates/eyes": {
        "crate": "dome_eyes",
        "dev": [
        ],
        "normal": [
            "//daemon/agent/crates/core:core",
            "//third-party/rust:anyhow",
            "//third-party/rust:image",
        ],
    },
    "daemon/agent/crates/hand": {
        "crate": "dome_hand",
        "dev": [
            "//third-party/rust:tempfile",
        ],
        "normal": [
            "//daemon/agent/crates/client:client",
            "//daemon/agent/crates/core:core",
            "//daemon/agent/crates/eyes:eyes",
            "//third-party/rust:anyhow",
            "//third-party/rust:futures",
            "//third-party/rust:image",
            "//third-party/rust:serde",
            "//third-party/rust:serde_json",
            "//third-party/rust:tokio",
            "//third-party/rust:zbus",
        ],
    },
    "daemon/agent/crates/llm": {
        "crate": "dome_llm",
        "dev": [
        ],
        "normal": [
            "//daemon/agent/crates/core:core",
            "//third-party/rust:anyhow",
            "//third-party/rust:aws-lc-rs",
            "//third-party/rust:base64",
            "//third-party/rust:futures",
            "//third-party/rust:genai",
            "//third-party/rust:reqwest",
            "//third-party/rust:serde",
            "//third-party/rust:serde_json",
            "//third-party/rust:tempfile",
            "//third-party/rust:tokio",
        ],
    },
    "daemon/agent/crates/lupa": {
        "crate": "lupa",
        "dev": [
        ],
        "normal": [
            "//daemon/agent/crates/client:client",
            "//daemon/agent/crates/core:core",
            "//third-party/rust:anyhow",
            "//third-party/rust:ratatui",
            "//third-party/rust:serde",
            "//third-party/rust:serde_json",
            "//third-party/rust:tokio",
        ],
    },
    "daemon/agent/crates/memory": {
        "crate": "dome_memory",
        "dev": [
            "//third-party/rust:tokio",
        ],
        "normal": [
            "//daemon/agent/crates/client:client",
            "//third-party/rust:anyhow",
            "//third-party/rust:futures",
            "//third-party/rust:serde",
            "//third-party/rust:serde_json",
        ],
    },
    "daemon/agent/crates/remote": {
        "crate": "dome_remote",
        "dev": [
            "//third-party/rust:tempfile",
        ],
        "normal": [
            "//daemon/agent/crates/client:client",
            "//daemon/agent/crates/core:core",
            "//third-party/rust:anyhow",
            "//third-party/rust:base64",
            "//third-party/rust:iroh",
            "//third-party/rust:ring",
            "//third-party/rust:serde",
            "//third-party/rust:serde_json",
            "//third-party/rust:tokio",
        ],
    },
    "daemon/agent/crates/tools": {
        "crate": "dome_tools",
        "dev": [
            "//third-party/rust:tempfile",
        ],
        "normal": [
            "//daemon/agent/crates/client:client",
            "//daemon/agent/crates/core:core",
            "//daemon/agent/crates/memory:memory",
            "//third-party/rust:anyhow",
            "//third-party/rust:futures",
            "//third-party/rust:libc",
            "//third-party/rust:schemars",
            "//third-party/rust:serde",
            "//third-party/rust:serde_json",
            "//third-party/rust:tokio",
        ],
    },
    "daemon/agent/crates/voice": {
        "crate": "dome_voice",
        "dev": [
            "//third-party/rust:tempfile",
        ],
        "normal": [
            "//third-party/rust:anyhow",
            "//third-party/rust:serde",
            "//third-party/rust:serde_json",
        ],
    },
    "daemon/flate": {
        "crate": "dome_flate",
        "dev": [
        ],
        "normal": [
            "//third-party/rust:flate2",
        ],
    },
    "daemon/image": {
        "crate": "dome_image",
        "dev": [
        ],
        "normal": [
            "//third-party/rust:fast_image_resize",
            "//third-party/rust:libc",
            "//third-party/rust:png",
            "//third-party/rust:zune-core",
            "//third-party/rust:zune-jpeg",
            "//third-party/rust:zune-png",
        ],
    },
    "desktop/check": {
        "crate": "check",
        "dev": [
            "//desktop/kit:kit",
            "//desktop/run:run",
        ],
        "normal": [
            "//third-party/rust:proc-macro2",
            "//third-party/rust:quote",
            "//third-party/rust:serde",
            "//third-party/rust:serde_json",
            "//third-party/rust:syn",
            "//third-party/rust:toml",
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
            "//third-party/rust:rune",
            "//third-party/rust:rune-fs-watch",
            "//third-party/rust:rune-wgsl",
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
            "//third-party/rust:toml",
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
            "//third-party/rust:libc",
            "//third-party/rust:zeroize",
        ],
    },
    "desktop/source": {
        "crate": "source",
        "dev": [
        ],
        "normal": [
            "//third-party/rust:serde",
            "//third-party/rust:serde_json",
        ],
    },
}
