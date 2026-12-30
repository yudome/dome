import json
import os
import sys


def symlink_relative(link, target):
    os.symlink(os.path.relpath(target, start=os.path.dirname(link)), link)


def main(args):
    out_dir = None
    artifacts = None
    flat = False
    index = 0
    while index < len(args):
        arg = args[index]
        index += 1
        if arg == "--flat":
            flat = True
            continue
        name, equals, value = arg.partition("=")
        if not equals:
            if index >= len(args):
                sys.exit(f"argument {name}: expected one argument")
            value = args[index]
            index += 1
        if name == "--out-dir":
            out_dir = value
        elif name == "--artifacts":
            artifacts = value
        elif name == "--name":
            pass
        else:
            sys.exit(f"unrecognized arguments: {arg}")
    if out_dir is None or artifacts is None:
        sys.exit("the following arguments are required: --out-dir, --artifacts")
    os.makedirs(out_dir, exist_ok=True)
    if not flat:
        sys.exit("only flat output is supported")
    with open(artifacts) as file:
        data = json.load(file)
    names = {}
    for entry in data["crates"] + data["proc_macros"]:
        if entry is None:
            continue
        artifact, crate_name = entry
        if crate_name is not None:
            with open(crate_name) as file:
                crate_name = file.read().strip()
            original = os.path.basename(artifact)
            filename = "lib{}-{}".format(crate_name, original.rsplit("-", 1)[1])
        else:
            filename = os.path.basename(artifact)
        stem, extension = os.path.splitext(filename)
        counter = 0
        while filename in names:
            counter += 1
            filename = "{}-{}{}".format(stem, counter, extension)
        names[filename] = artifact
    for filename, artifact in names.items():
        symlink_relative(os.path.join(out_dir, filename), artifact)


if __name__ == "__main__":
    main(sys.argv[1:])
