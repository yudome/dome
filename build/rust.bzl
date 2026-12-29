load("//third-party/agent:members.bzl", AGENT = "MEMBERS")
load("//third-party/desktop:members.bzl", DESKTOP = "MEMBERS")

_VERSION = read_config("dome", "version", "dev")

_RULES = {
    "binary": native.rust_binary,
    "library": native.rust_library,
    "test": native.rust_test,
}

def _place(files):
    if isinstance(files, dict):
        return files
    package = package_name()
    return {file: package + "/" + file for file in files}

def member_deps(dev = False, without = [], members = DESKTOP | AGENT):
    member = members[package_name()]
    found = member["normal"] + [dep for dep in (member["dev"] if dev else []) if dep not in member["normal"]]
    return [dep for dep in found if dep not in without]

def dome_rust(
        name,
        kind = "library",
        root = None,
        srcs = None,
        exclude = [],
        data = {},
        deps = [],
        without = [],
        dev = False,
        env = {},
        member = True,
        members = DESKTOP | AGENT,
        **kwargs):
    package = package_name()
    if kind == "library" and members != DESKTOP and package in AGENT and package in DESKTOP:
        dome_rust(name + "-app", kind, root, srcs, exclude, data, deps, without, dev, env, member, DESKTOP, **kwargs)
    root = root or ("src/main.rs" if kind == "binary" else "src/lib.rs")
    if kind == "library":
        kwargs.setdefault("crate", members[package]["crate"])
    kwargs.setdefault("edition", "2024")
    if host_info().os.is_macos:
        kwargs.setdefault("incremental_enabled", True)
    kwargs.setdefault("visibility", ["PUBLIC"])
    environment = {"CARGO_MANIFEST_DIR": package, "DOME_DIR": package, "DOME_SHARED_BUILD": "1"}
    if kind == "binary":
        environment["DOME_VERSION"] = _VERSION
    _RULES[kind](
        name = name,
        crate_root = package + "/" + root,
        mapped_srcs = _place(srcs if srcs != None else glob(["src/**/*.rs"], exclude = exclude)) | _place(data),
        deps = (member_deps(dev, without, members) if member else []) + deps,
        env = environment | env,
        **kwargs
    )
