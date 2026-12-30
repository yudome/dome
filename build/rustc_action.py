import os
import subprocess
import sys

INHERITED_ENV = [
    "RUSTC_LOG", "RUST_BACKTRACE", "PATH", "PWD", "HOME", "RUSTUP_HOME", "TMPDIR",
    "LOCALAPPDATA", "PROGRAMDATA", "TEMP", "TMP",
    "EXECUTION_ID", "SESSION_ID", "ACTION_DIGEST", "RE_PLATFORM", "BUDGET_ENTITY",
    "CAS_DAEMON_PORT", "CAS_DAEMON_ADDR", "USER", "DOTSLASH_CACHE", "SYSTEMROOT",
    "USERNAME", "CHGDISABLE",
    "NIX_BINTOOLS", "NIX_BINTOOLS_FOR_TARGET", "NIX_BINTOOLS_WRAPPER_TARGET_HOST_*",
    "NIX_BINTOOLS_WRAPPER_TARGET_TARGET_*", "NIX_CC", "NIX_CC_FOR_TARGET",
    "NIX_CC_WRAPPER_TARGET_HOST_*", "NIX_CC_WRAPPER_TARGET_TARGET_*",
    "NIX_CFLAGS_COMPILE", "NIX_CFLAGS_COMPILE_FOR_TARGET", "NIX_COREFOUNDATION_RPATH",
    "NIX_DEBUG", "NIX_DONT_SET_RPATH", "NIX_DONT_SET_RPATH_FOR_BUILD",
    "NIX_ENFORCE_NO_NATIVE", "NIX_HARDENING_ENABLE", "NIX_IGNORE_LD_THROUGH_GCC",
    "NIX_LDFLAGS", "NIX_LDFLAGS_FOR_TARGET", "NIX_NO_SELF_RPATH",
]
OUT_DIR_SENTINEL = "${__BUILDSCRIPT_OUT_DIR__}"
FALLBACK_FLAGS = (
    "--failure-filter", "--required-output", "--keep-outputs-on-error", "--echo",
    "--strip-dwo-members", "--archiver", "--archiver-deterministic", "--program-args",
    "--passthrough-stderr",
)


def failure(original, args):
    os.execv(sys.executable, [sys.executable, "-S", original, *args])


def spread(argv):
    out = []
    for arg in argv:
        if arg.startswith("@"):
            with open(arg[1:]) as file:
                out.extend(spread(file.read().splitlines()))
        else:
            out.append(arg)
    return out


def evaluate(arg):
    if "$(" not in arg:
        return arg
    out = ""
    while True:
        at = arg.find("$(")
        if at < 0:
            return out + arg
        out += arg[:at]
        rest = arg[at:]
        if rest.startswith("$(cat "):
            path, tail = rest[6:].split(")", 1)
            with open(path) as file:
                out += file.read().strip()
            arg = tail
        elif rest.startswith("$(abspath "):
            path, tail = rest[10:].split(")", 1)
            out += os.path.abspath(path)
            arg = tail
        else:
            out += "$("
            arg = rest[2:]


def unescape(value):
    if "\\" not in value:
        return value
    import re
    pattern = re.compile(r"\\(?:[\\nrvf]|x[0-9a-fA-F]{2}|u[0-9a-fA-F]{4})")
    escapes = {"\\": "\\", "n": "\n", "r": "\r", "v": "\x0b", "f": "\x0c"}
    def decode(match):
        escape = match.group()[1:]
        if escape[0] in "xu":
            return chr(int(escape[1:], 16))
        return escapes[escape]
    return pattern.sub(decode, value)


def inherited():
    env = {}
    for pattern in INHERITED_ENV:
        if pattern.endswith("*"):
            prefix = pattern[:-1]
            for key in os.environ:
                if key.startswith(prefix):
                    env[key] = os.environ[key]
        elif pattern in os.environ:
            env[pattern] = os.environ[pattern]
    return env


def main():
    original = sys.argv[1]
    argv = sys.argv[2:]
    for flag in FALLBACK_FLAGS:
        if any(arg == flag or arg.startswith(flag + "=") for arg in argv):
            failure(original, argv)
    args = spread(argv)
    diag_json = diag_txt = remap_prefix = buck_target = None
    env_items = []
    path_env_items = []
    crate_map_items = []
    i = 0
    while i < len(args):
        arg = args[i]
        if arg.startswith("--"):
            name, equals, value = arg.partition("=")
            if not equals:
                failure(original, argv)
            if name == "--diag-json":
                diag_json = value
            elif name == "--diag-txt":
                diag_txt = value
            elif name == "--remap-cwd-prefix":
                remap_prefix = value
            elif name == "--buck-target":
                buck_target = value
            elif name == "--env":
                if "=" not in value:
                    failure(original, argv)
                key, val = value.split("=", 1)
                env_items.append((key, evaluate(unescape(val))))
            elif name == "--path-env":
                key, eq, val = evaluate(value).partition("=")
                if not eq:
                    failure(original, argv)
                path_env_items.append((key, os.path.abspath(val)))
            elif name == "--crate-map":
                key, eq, val = evaluate(value).partition("=")
                if not eq:
                    failure(original, argv)
                crate_map_items.append((key, val))
            else:
                failure(original, argv)
            i += 1
        else:
            break
    rest = [evaluate(arg) for arg in args[i:]]
    try:
        sep = rest.index("--rustc-action-separator")
    except ValueError:
        failure(original, argv)
    rustc_cmd = rest[:sep]
    rustc_args = rest[sep + 1 :]
    env = inherited()
    env.update(env_items)
    env.update(path_env_items)
    crate_map = dict(crate_map_items)
    out_dir = env.get("OUT_DIR")
    final_args = []
    for arg in rustc_args:
        if out_dir is not None and OUT_DIR_SENTINEL in arg:
            arg = arg.replace(OUT_DIR_SENTINEL, out_dir)
        if arg.startswith("--remap-path-prefix="):
            flag, buck_out, mapped = arg.split("=", 2)
            if mapped.startswith("./"):
                mapped = mapped[2:]
            arg = f"{flag}={buck_out}={mapped}"
        if arg.startswith("--env-set="):
            flag, key, value = arg.split("=", 2)
            env[key] = value
            continue
        final_args.append(arg)
    if remap_prefix is not None:
        cwd = os.getcwd()
        final_args.append(f"--remap-path-prefix={cwd}={remap_prefix}")
        final_args.append(f"--remap-path-prefix={os.path.realpath(cwd)}={remap_prefix}")
    json_file = open(diag_json, "wb") if diag_json else None
    txt_file = open(diag_txt, "wb") if diag_txt else None
    scratch = os.environ.get("BUCK_SCRATCH_PATH") or os.environ.get("TMPDIR") or "/tmp"
    args_file = os.path.join(scratch, f"rustc-args-{os.urandom(16).hex()}.txt")
    with open(args_file, "xb") as file:
        file.write(("\n".join(final_args) + "\n").encode())
    try:
        proc = subprocess.Popen(
            [*rustc_cmd, "@" + args_file],
            env=env,
            stdin=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
        )
        got_error = False
        stderr = proc.stderr
        while True:
            line = stderr.readline()
            if not line:
                break
            diag = None
            if line.startswith(b"{"):
                import json
                try:
                    diag = json.loads(line)
                except ValueError:
                    diag = None
            if not isinstance(diag, dict):
                sys.stderr.buffer.write(line + b"\n")
                continue
            if "unused_extern_names" in diag:
                names = diag["unused_extern_names"]
                if not names:
                    continue
                if diag.get("lint_level") in ("deny", "forbid"):
                    got_error = True
                if buck_target:
                    rendered = []
                    for name in names:
                        rendered.append(f"{crate_map[name]}: {name}" if name in crate_map else name)
                    rendered.sort()
                    diag["buck_target"] = buck_target
                    diag["rendered"] = f"Target `{buck_target}` has unused dependencies:\n    " + "\n    ".join(rendered)
                diag["unused_deps"] = {name: crate_map[name] for name in names if name in crate_map}
            elif diag.get("level") == "error":
                got_error = True
            if json_file:
                json_file.write(json.dumps(diag, separators=(",", ":")).encode() + b"\n")
            if "rendered" in diag:
                rendered = diag["rendered"].encode() + b"\n"
                if txt_file:
                    txt_file.write(rendered)
                sys.stderr.buffer.write(rendered)
        status = proc.wait()
        if json_file:
            json_file.close()
        if txt_file:
            txt_file.close()
    finally:
        try:
            os.unlink(args_file)
        except OSError:
            pass
    if status == 0 and got_error:
        status = 1
    if status < 0:
        sys.stderr.write(f"Command exited with signal {-status}\n")
        status = 1
    raise SystemExit(status)


if __name__ == "__main__":
    main()
