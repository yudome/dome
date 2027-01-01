load("//third-party/rust:members.bzl", "MEMBERS")

_VERSION = read_config("dome", "version", "dev")
_NATIVE = ["-Lnative=" + path for path in read_root_config("dome", "lib_paths", "").split(":") if path]
_HOST_LIBRARY_PATH = read_root_config("dome", "ld_library_path", "")
_VK_DRIVER_FILES = read_root_config("dome", "vk_driver_files", "")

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

def member_deps(dev = False, without = []):
    member = MEMBERS[package_name()]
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
        **kwargs):
    package = package_name()
    root = root or ("src/main.rs" if kind == "binary" else "src/lib.rs")
    if kind == "library":
        kwargs.setdefault("crate", MEMBERS[package]["crate"])
    kwargs.setdefault("edition", "2024")
    kwargs.setdefault("rustc_flags", [])
    kwargs["rustc_flags"] = _NATIVE + kwargs["rustc_flags"]
    kwargs.setdefault("visibility", ["PUBLIC"])
    environment = {"CARGO_MANIFEST_DIR": package, "DOME_DIR": package, "DOME_SHARED_BUILD": "1"}
    if kind == "binary":
        environment["DOME_VERSION"] = _VERSION
    if kind == "test" and _HOST_LIBRARY_PATH:
        environment["LD_LIBRARY_PATH"] = _HOST_LIBRARY_PATH
    if kind == "test" and _VK_DRIVER_FILES:
        environment["VK_DRIVER_FILES"] = _VK_DRIVER_FILES
    _RULES[kind](
        name = name,
        crate_root = package + "/" + root,
        mapped_srcs = _place(srcs if srcs != None else glob(["src/**/*.rs"], exclude = exclude)) | _place(data),
        deps = (member_deps(dev, without) if member else []) + deps,
        env = environment | env,
        **kwargs
    )
