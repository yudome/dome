MEMBERS = {
    "daemon/agent/crates/agentd": {
        "crate": "agentd",
        "dev": [
            "//daemon/agent/crates/lupa:lupa",
            "//third-party/agent:tempfile",
        ],
        "normal": [
            "//daemon/agent/crates/core:core",
            "//daemon/agent/crates/eyes:eyes",
            "//daemon/agent/crates/hand:hand",
            "//daemon/agent/crates/llm:llm",
            "//daemon/agent/crates/memory:memory",
            "//daemon/agent/crates/tools:tools",
            "//third-party/agent:anyhow",
            "//third-party/agent:futures",
            "//third-party/agent:serde",
            "//third-party/agent:serde_json",
            "//third-party/agent:tokio",
            "//third-party/agent:toml",
        ],
    },
    "daemon/agent/crates/bench": {
        "crate": "dome_bench",
        "dev": [
        ],
        "normal": [
            "//daemon/agent/crates/core:core",
            "//daemon/agent/crates/lupa:lupa",
            "//third-party/agent:anyhow",
            "//third-party/agent:serde",
            "//third-party/agent:serde_json",
            "//third-party/agent:tokio",
            "//third-party/agent:toml",
        ],
    },
    "daemon/agent/crates/client": {
        "crate": "yudae_client",
        "dev": [
            "//third-party/agent:tempfile",
        ],
        "normal": [
            "//third-party/agent:serde",
            "//third-party/agent:serde_json",
            "//third-party/agent:tokio",
        ],
    },
    "daemon/agent/crates/core": {
        "crate": "dome_core",
        "dev": [
            "//third-party/agent:tokio",
        ],
        "normal": [
            "//daemon/agent/crates/memory:memory",
            "//third-party/agent:anyhow",
            "//third-party/agent:futures",
            "//third-party/agent:inventory",
            "//third-party/agent:psychoscript",
            "//third-party/agent:schemars",
            "//third-party/agent:serde",
            "//third-party/agent:serde_json",
            "//third-party/agent:tokio",
        ],
    },
    "daemon/agent/crates/eyes": {
        "crate": "dome_eyes",
        "dev": [
        ],
        "normal": [
            "//daemon/agent/crates/core:core",
            "//third-party/agent:anyhow",
            "//third-party/agent:image",
        ],
    },
    "daemon/agent/crates/hand": {
        "crate": "dome_hand",
        "dev": [
            "//third-party/agent:tempfile",
        ],
        "normal": [
            "//daemon/agent/crates/client:client",
            "//daemon/agent/crates/core:core",
            "//daemon/agent/crates/eyes:eyes",
            "//third-party/agent:anyhow",
            "//third-party/agent:futures",
            "//third-party/agent:image",
            "//third-party/agent:serde",
            "//third-party/agent:serde_json",
            "//third-party/agent:tokio",
            "//third-party/agent:zbus",
        ],
    },
    "daemon/agent/crates/llm": {
        "crate": "dome_llm",
        "dev": [
        ],
        "normal": [
            "//daemon/agent/crates/core:core",
            "//third-party/agent:anyhow",
            "//third-party/agent:aws-lc-rs",
            "//third-party/agent:base64",
            "//third-party/agent:futures",
            "//third-party/agent:genai",
            "//third-party/agent:reqwest",
            "//third-party/agent:serde",
            "//third-party/agent:serde_json",
            "//third-party/agent:tempfile",
            "//third-party/agent:tokio",
        ],
    },
    "daemon/agent/crates/lupa": {
        "crate": "lupa",
        "dev": [
        ],
        "normal": [
            "//daemon/agent/crates/client:client",
            "//daemon/agent/crates/core:core",
            "//third-party/agent:anyhow",
            "//third-party/agent:ratatui",
            "//third-party/agent:serde",
            "//third-party/agent:serde_json",
            "//third-party/agent:tokio",
        ],
    },
    "daemon/agent/crates/memory": {
        "crate": "dome_memory",
        "dev": [
            "//third-party/agent:tokio",
        ],
        "normal": [
            "//daemon/agent/crates/client:client",
            "//third-party/agent:anyhow",
            "//third-party/agent:futures",
            "//third-party/agent:serde",
            "//third-party/agent:serde_json",
        ],
    },
    "daemon/agent/crates/remote": {
        "crate": "dome_remote",
        "dev": [
            "//third-party/agent:tempfile",
        ],
        "normal": [
            "//daemon/agent/crates/client:client",
            "//daemon/agent/crates/core:core",
            "//third-party/agent:anyhow",
            "//third-party/agent:base64",
            "//third-party/agent:iroh",
            "//third-party/agent:ring",
            "//third-party/agent:serde",
            "//third-party/agent:serde_json",
            "//third-party/agent:tokio",
        ],
    },
    "daemon/agent/crates/tools": {
        "crate": "dome_tools",
        "dev": [
            "//third-party/agent:tempfile",
        ],
        "normal": [
            "//daemon/agent/crates/client:client",
            "//daemon/agent/crates/core:core",
            "//daemon/agent/crates/memory:memory",
            "//third-party/agent:anyhow",
            "//third-party/agent:futures",
            "//third-party/agent:libc",
            "//third-party/agent:schemars",
            "//third-party/agent:serde",
            "//third-party/agent:serde_json",
            "//third-party/agent:tokio",
        ],
    },
    "daemon/agent/crates/voice": {
        "crate": "dome_voice",
        "dev": [
            "//third-party/agent:tempfile",
        ],
        "normal": [
            "//third-party/agent:anyhow",
            "//third-party/agent:serde",
            "//third-party/agent:serde_json",
            "//third-party/tinyasr:tinyasr",
        ],
    },
    "third-party/tinyasr": {
        "crate": "tinyasr",
        "dev": [
        ],
        "normal": [
        ],
    },
}
