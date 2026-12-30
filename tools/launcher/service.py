import json
import os
import shutil
import socket
import subprocess
import sys
import time
from pathlib import Path

from .settings import CACHE, GB, MAC, ROOT, SETTINGS, memory_total, number
from .setup import Lock, replace

HOME = CACHE / "service"
KEYS = CACHE / "keys"
PORT = int(os.environ.get("DOME_BUILD_PORT") or 47000 + os.getuid() % 1000 * 2)
UNIT = f"dome-build-service-{PORT}"
SLICE = "dome-build.slice"
LOG = os.environ.get("DOME_BUILD_LOG", "warn")


GROUP = Path(f"/sys/fs/cgroup/user.slice/user-{os.getuid()}.slice/user@{os.getuid()}.service/dome.slice/{SLICE}")


def address():
    return f"grpc://localhost:{PORT}"


def systemd():
    return not MAC and Path(os.environ.get("XDG_RUNTIME_DIR", ""), "systemd/private").exists()


def alive():
    try:
        with socket.create_connection(("127.0.0.1", PORT), 0.5):
            return True
    except OSError:
        return False


def limits():
    return {
        "cpu": number("cpus"),
        "memory_kb": memory_total() * number("memory_percent") // 100 // 1024,
        "disk": number("disk_gb") * GB,
    }


def make_keys():
    if (KEYS / "client.pem").exists():
        return
    fresh = KEYS.with_name(f"keys.{os.getpid()}")
    shutil.rmtree(fresh, ignore_errors=True)
    fresh.mkdir(parents=True, mode=0o700)

    def openssl(*args):
        subprocess.run(["openssl", *map(str, args)], cwd=fresh, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    curve = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-pkeyopt", "ec_param_enc:named_curve", "-nodes"]
    (fresh / "ca.conf").write_text(
        "[req]\ndistinguished_name=name\nx509_extensions=ca\nprompt=no\n[name]\nCN=dome build\n"
        "[ca]\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\nsubjectKeyIdentifier=hash\n"
    )
    openssl("req", "-x509", *curve, "-config", "ca.conf", "-days", 3650, "-keyout", "ca.key", "-out", "ca.crt")
    for name, use in (("server", "serverAuth"), ("client", "clientAuth")):
        (fresh / f"{name}.conf").write_text(f"[req]\ndistinguished_name=name\nprompt=no\n[name]\nCN=dome {name}\n")
        (fresh / f"{name}.ext").write_text(
            f"basicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage={use}\n"
            "subjectAltName=DNS:localhost,IP:127.0.0.1\n"
        )
        openssl("req", *curve, "-config", f"{name}.conf", "-keyout", f"{name}.key", "-out", f"{name}.csr")
        openssl("x509", "-req", "-sha256", "-in", f"{name}.csr", "-CA", "ca.crt", "-CAkey", "ca.key", "-CAcreateserial", "-days", 3650, "-extfile", f"{name}.ext", "-out", f"{name}.crt")
    (fresh / "client.pem").write_text((fresh / "client.crt").read_text() + (fresh / "client.key").read_text())
    for file in fresh.iterdir():
        file.chmod(0o600)
    (fresh / "ca.key").unlink()
    shutil.rmtree(KEYS, ignore_errors=True)
    fresh.rename(KEYS)


def filesystem(name, size):
    return {"filesystem": {"content_path": str(HOME / name), "temp_path": str(HOME / f"{name}.tmp"), "eviction_policy": {"max_bytes": size}}}


def listener(port):
    tls = {"cert_file": str(KEYS / "server.crt"), "key_file": str(KEYS / "server.key"), "client_ca_file": str(KEYS / "ca.crt")}
    return {"http": {"socket_address": f"127.0.0.1:{port}", "tls": tls}}


def action_environment():
    value = os.environ.get("DOME_ACTION_PATH", "/usr/local/bin:/usr/bin:/bin")
    found = {"PATH": {"value": value}}
    for name in ("SSL_CERT_FILE", "GIT_SSL_CAINFO", "NIX_SSL_CERT_FILE", "LD_LIBRARY_PATH"):
        if os.environ.get(name):
            found[name] = {"value": os.environ[name]}
    return found


def config():
    limit = limits()
    client = {"ca_file": str(KEYS / "ca.crt"), "cert_file": str(KEYS / "client.crt"), "key_file": str(KEYS / "client.key")}
    return {
        "stores": [
            {"name": "CAS", **filesystem("cas", limit["disk"] * 3 // 4)},
            {"name": "AC_FILES", **filesystem("ac", GB // 2)},
            {"name": "AC", "completeness_checking": {"backend": {"ref_store": {"name": "AC_FILES"}}, "cas_store": {"ref_store": {"name": "CAS"}}}},
            {"name": "WORKER", "fast_slow": {"fast": {"ref_store": {"name": "CAS"}}, "slow": {"noop": {}}}},
        ],
        "schedulers": [
            {
                "name": "MAIN",
                "simple": {
                    "supported_platform_properties": {"cpu_count": "minimum", "memory_kb": "minimum"},
                    "live_memory_veto": "memory_kb",
                    "reservation_hold": {"hold_after_s": 20},
                    "max_job_retries": 2,
                    "max_worker_loss_retries": 2,
                },
            }
        ],
        "workers": [
            {
                "local": {
                    "worker_api_endpoint": {"uri": f"grpcs://localhost:{PORT + 1}", "tls_config": client},
                    "cas_fast_slow_store": "WORKER",
                    "upload_action_result": {"ac_store": "AC"},
                    "work_directory": str(HOME / "work"),
                    "platform_properties": {
                        "cpu_count": {"values": [str(limit["cpu"])]},
                        "memory_kb": {"values": [str(limit["memory_kb"])]},
                    },
                    "experimental_active_input_leases": True,
                    "additional_environment": action_environment(),
                }
            }
        ],
        "servers": [
            {
                "name": "client",
                "listener": listener(PORT),
                "services": {
                    "cas": [{"instance_name": "main", "cas_store": "CAS"}],
                    "ac": [{"instance_name": "main", "ac_store": "AC"}],
                    "bytestream": [{"instance_name": "main", "cas_store": "CAS"}],
                    "execution": [{"instance_name": "main", "cas_store": "CAS", "scheduler": "MAIN"}],
                    "capabilities": [{"instance_name": "main", "remote_execution": {"scheduler": "MAIN"}}],
                },
            },
            {
                "name": "worker",
                "listener": listener(PORT + 1),
                "services": {"worker_api": {"scheduler": "MAIN"}},
            },
        ],
        "global": {"max_open_files": 24576, "default_digest_hash_function": "blake3"},
    }


def limit_slice():
    names = {
        "slice_memory_high": "MemoryHigh",
        "slice_memory_max": "MemoryMax",
        "slice_swap_max": "MemorySwapMax",
        "slice_cpu_weight": "CPUWeight",
        "slice_io_weight": "IOWeight",
    }
    values = [f"{unit}={SETTINGS[name]}" for name, unit in names.items()]
    subprocess.run(["systemctl", "--user", "set-property", "--runtime", SLICE, *values, "TasksMax=4096"], check=True)


def start():
    program = os.environ.get("DOME_NATIVELINK") or shutil.which("nativelink")
    if not program:
        return "nativelink is not installed"
    HOME.mkdir(parents=True, exist_ok=True)
    used, closing = HOME / "used", HOME / "closing"
    used.touch()
    if alive() and not closing.exists():
        if (KEYS / "client.pem").exists():
            return None
        return f"port {PORT} is already in use by another service"
    with Lock("service"):
        for _ in range(200):
            if not closing.exists() or not alive():
                break
            time.sleep(0.05)
        if alive():
            return None
        try:
            make_keys()
        except (OSError, subprocess.CalledProcessError) as problem:
            return f"no keys for the build service: {problem}"
        shutil.rmtree(closing, ignore_errors=True)
        file = HOME / "config.json5"
        replace(file, json.dumps(config(), indent=1))
        used.touch()
        keeper = shutil.copyfile(Path(__file__).with_name("keeper.sh"), HOME / "keeper.sh")
        shell = os.environ.get("DOME_NIX_SH") or shutil.which("sh") or "/bin/sh"
        entry = os.environ.get("DOME_LAUNCHER") or str(ROOT / "tools" / "launcher" / "main.py")
        command = [shell, str(keeper), str(HOME), str(number("idle_minutes")), sys.executable, entry, program, str(file)]
        if systemd():
            limit_slice()
            subprocess.run(["systemctl", "--user", "reset-failed", UNIT], stderr=subprocess.DEVNULL)
            output = [f"--property=Standard{stream}=append:{HOME / 'log'}" for stream in ("Output", "Error")]
            kept_names = (
                "XDG_CACHE_HOME", "DOME_BUILD_PORT", "PATH", "DOME_ACTION_PATH", "DOME_NIX_SH",
                "DOME_WORKSPACE", "BUILD_WORKSPACE_DIRECTORY", "DOME_LAUNCHER",
                "SSL_CERT_FILE", "GIT_SSL_CAINFO", "NIX_SSL_CERT_FILE", "HOME",
            )
            kept = [f"--setenv={name}={os.environ[name]}" for name in kept_names if name in os.environ]
            (HOME / "log").write_bytes(b"")
            subprocess.run(
                ["systemd-run", "--user", "--quiet", "--collect", f"--unit={UNIT}", f"--slice={SLICE}", "--property=OOMPolicy=continue", "--property=LimitNOFILE=65536", *output, *kept, f"--setenv=RUST_LOG={LOG}", "--setenv=MIMALLOC_PURGE_DELAY=0", *command],
                check=True,
            )
        else:
            with open(HOME / "log", "wb") as log:
                subprocess.Popen(["nice", "-n", "5", *command], stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True, env={**os.environ, "RUST_LOG": LOG, "MIMALLOC_PURGE_DELAY": "0"})
        for _ in range(200):
            if alive():
                return None
            time.sleep(0.05)
    return f"the build service did not start, see {HOME / 'log'}"


def busy():
    try:
        return any((HOME / "work").iterdir())
    except OSError:
        return False


def stop():
    keeper = ["-u", str(os.getuid()), "-f", str(HOME / "keeper.sh")]
    if systemd():
        subprocess.run(["systemctl", "--user", "stop", UNIT], stderr=subprocess.DEVNULL)
    else:
        subprocess.run(["pkill", "-TERM", *keeper])
    for _ in range(300):
        if not alive() and (systemd() or subprocess.run(["pgrep", *keeper], stdout=subprocess.DEVNULL).returncode):
            return True
        time.sleep(0.05)
    return False
