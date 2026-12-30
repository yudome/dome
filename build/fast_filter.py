import json
import os
import shutil
import sys


def main(args):
    build_status = None
    stderr = None
    required = []
    index = 0
    while index < len(args):
        arg = args[index]
        index += 1
        name, equals, value = arg.partition("=")
        if name in ("--build-status", "--stderr"):
            if not equals:
                if index >= len(args):
                    sys.exit(f"argument {name}: expected one argument")
                value = args[index]
                index += 1
            if name == "--build-status":
                build_status = value
            else:
                stderr = value
        elif name == "--required-file":
            if equals:
                sys.exit("--required-file takes three arguments")
            if index + 3 > len(args):
                sys.exit("argument --required-file: expected 3 arguments")
            required.append(tuple(args[index : index + 3]))
            index += 3
        else:
            sys.exit(f"unrecognized arguments: {arg}")
    if build_status is None:
        sys.exit("the following arguments are required: --build-status")
    if stderr is not None:
        with open(stderr) as file:
            sys.stderr.write(file.read())
    with open(build_status) as file:
        status = json.load(file)
    for short, source, target in required:
        if short in status["files"]:
            try:
                os.link(source, target)
            except OSError:
                shutil.copy(source, target)
        else:
            print(f"Missing required input file {short} ({source})", end="\n", file=sys.stderr, flush=True)
            return status["status"]
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
