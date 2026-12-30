# yudaemond

The shell backend. One Zig process, no dependencies.

- `nix run .#build -- daemon` builds `target/bin/daemon/yudaemond`
- the build prints its time and binary size, records `.bench/build.jsonl`, and prunes the cache over 300MB
- `yudaemond restart`, `state`, `doctor`, `bench`, `parity`
- Every command prints plain text; `--json` prints the raw JSON
- The systemd unit lives at `~/.config/systemd/user/yudaemond.service`
- The shell talks to it through `desktop/source`

Everything not on screen belongs here. The folders under `src/providers/` each
own one feature; `src/lib/` holds the pieces used more than once and
`src/services/` the machinery providers share.
