import subprocess as _subprocess


class Process:
    pass


class subprocess:
    Process = Process


class _Stream:
    def __init__(self, stream):
        self.stream = stream

    async def readline(self):
        return self.stream.readline()


class _Process:
    def __init__(self, process):
        self.process = process
        self.stderr = _Stream(process.stderr)

    async def wait(self):
        return self.process.wait()


async def create_subprocess_exec(*argv, env=None, stdin=None, stdout=None, stderr=None, limit=None):
    process = _subprocess.Popen(list(argv), env=env, stdin=stdin, stdout=stdout, stderr=stderr)
    return _Process(process)


def run(coroutine):
    try:
        coroutine.send(None)
    except StopIteration as done:
        return done.value
    raise RuntimeError("coroutine suspended")
