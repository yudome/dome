# Remote builds and releases

Status: approved. Work starts once the Buck2 build is committed.

## Why

Builds should be able to run with the PC off, faster, and free. Someone new to the repo sets nothing up: without a login everything builds locally as before. Releases come from one command.

## Goals

- `--remote` runs the same build somewhere else. Commands and result paths stay the same.
- The place is a choice: BuildBuddy, a computer over SSH, or any Buck2 remote execution server.
- It works from the Mac and from the PC, for debug, release, small and full builds, and tests.
- `./dome release` publishes from GitHub Actions with an automatic version. `./dome notes` edits the description.

## Not goals

- Paid plans.
- Building Linux programs locally on a Mac.
- Remote `install`, `run` and `sim`: they act on the machine you use.
- Apple notarization.
- Rewriting the `./dome` launcher. It stays Python and small.

## Choosing where

A `[remote]` section in the existing `~/.config/dome/build.conf`. It is per user, so every worktree sees it and it cannot be committed.

The first `./dome` run creates the file if it is missing, with every setting commented out, and prints its path once. It never changes a file that exists, and a failure to write it does not stop the build.

~~~ini
[remote]
# buildbuddy, ssh or server
# use = buildbuddy
# ssh = user@host
# server = grpcs://build.example.com
~~~

Not a `.env` in the repo: each worktree would need its own copy, and a key in it could end up in a commit or be sent to another computer.

- `use` is `buildbuddy`, `ssh` or `server`. Missing means `buildbuddy`.
- `DOME_REMOTE`, `DOME_REMOTE_SSH` and `DOME_REMOTE_SERVER` override the file.
- `--remote=ssh` overrides both for one build.
- Setting a place does not turn remote on. Only `--remote` does.

Keys are never in this file. BuildBuddy: `BUILDBUDDY_API_KEY`, else `git config buildbuddy.api-key`, which `bb login` writes. Server: `DOME_REMOTE_KEY`. They reach Buck2 through its environment, never through arguments, generated config or logs.

## The places

| | `buildbuddy`, `server` | `ssh` |
|---|---|---|
| Who runs Buck2 | this machine; every step runs remotely | the other computer |
| What is sent | the inputs of each step | the sources, over SSH |
| Compilers and libraries | the image | its own, or the image through podman or docker |
| Good for | big builds, many steps at once | a computer or server you already have |

**SSH.** Send tracked and untracked files, never ignored ones. Files deleted here are deleted there. Each worktree has its own folder in `~/.cache/dome/remote` on the other computer. Run `./dome` there and copy the finished programs back to `target/bin`. If it has `buck2`, build directly; otherwise use the image; with neither, stop and say what is missing. Use the normal SSH config and keys, and reject a host that starts with `-`.

**Mac app.** It builds only when named, or in a release. With `use = ssh` and a Mac on the other end, it builds there, uncommitted work included. Otherwise `--remote dome-app` runs a GitHub Action on a macOS runner and downloads the app. That needs a pushed commit, because the repo is public; with local changes it stops and says so.

## The image

Arch with the system libraries from `check.yml`, plus the pinned Rust and Zig. A GitHub Action publishes it to the public GitHub registry when its inputs change. Builds pin it by digest. The image's libraries must not be newer than what a current Arch system has.

Remote steps cannot use paths in the home folder, so the toolchain paths, the Zig cache, the incremental Rust state and the system fingerprint come from the image when remote is on. The platform is Linux x86-64 whatever the host is; today it is read from the host.

Local and remote builds must not disturb each other's Buck2 daemon or results.

## When it fails

- No login, or no connection, on Linux: one line, then a local build.
- The same on a Mac for Linux programs: stop and say how to set up a place.
- A compile error is reported as it is and never retried locally.

## Releases

~~~
./dome release                 next patch version; the first is 0.1.0
./dome release --minor         or --major
./dome release --version 1.0.0
./dome release --name TEXT     title
./dome release --notes TEXT    description; written from the merged PRs without it
./dome release --draft
./dome notes VERSION           edit the description in $EDITOR
./dome notes VERSION --auto    write it again from the PRs
~~~

`./dome release` starts `release.yml` through `gh` and prints the link. The same form works on GitHub's website. All logic is in the workflow:

1. Take `main` as it is on GitHub and work out the version from the latest tag. One release runs at a time.
2. Refuse a version that exists or is not `X.Y.Z`.
3. Build and test on Linux and macOS, with the version stamped into the programs and `Info.plist`.
4. Only if all of it passes, create the tag and the release.

Contents: a Linux archive with the daemon, shell and Lupa, `Dome.app` zipped, and SHA-256 checksums. Text typed by the user reaches scripts through the environment, never pasted into them. Only the publishing job may write to the repo.

The app is signed ad hoc, so other people's Macs warn before opening it.

## Approaches

| | Trade-off |
|---|---|
| **Buck2 remote execution** (recommended for cloud) | parallel, shared cache; needs an image and toolchains that do not depend on the home folder |
| **Run `./dome` on another computer over SSH** (added on request) | simple; as fast as that one computer |
| GitHub runners for daily builds | free, but slow to start and unfinished code becomes public; kept for releases and the Mac app |

`just` or `make` would only add a layer: they name commands, and the setup would still need the script.

## Order

1. Image and toolchains that work without the home folder.
2. `--remote` with BuildBuddy and `server`, from the PC and then the Mac.
3. `ssh`.
4. Releases, notes and the Mac app on GitHub.

After step 2, measure a clean build and a small edit, local and remote. If remote is not faster for clean builds, stop and report before step 3.

## Checks

- Unit tests for choosing the place, finding the key, the version bump and refusing bad input.
- The key does not appear in generated config, process arguments or the event log.
- All tests that need no screen or VM pass remotely.
- Remote programs start in a VM.
- The settings file is created once and an existing one is left alone.
- With no login, `./dome build` prints nothing new after the first run.
- A draft release from the workflow has every file and the right version.

## Needs the user

- `buck2` installed on the Mac.
- A BuildBuddy login, free plan, no card.
- To confirm: BuildBuddy's free limits, and that it runs our image on that plan.
