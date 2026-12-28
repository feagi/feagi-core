#!/usr/bin/env python3
"""Compiles the tests once and runs them on several machines (.github/workflows/ci.yml).

cargo test --no-run --message-format=json-render-diagnostics ... > build.json
python3 -B scripts/ci_tests.py pack build.json OUT           copies the test programs into OUT
python3 -B scripts/ci_tests.py check OUT FILTER...           the parts hold every test once, each FILTER matches a test
python3 -B scripts/ci_tests.py part OUT lib K LIB_PARTS      runs part K of the library's tests, without a running brain
python3 -B scripts/ci_tests.py part OUT live K LIVE_PARTS    runs part K of the tests with a running brain
python3 -B scripts/ci_tests.py rest OUT                      runs every other test program

A part is one process, as `cargo test` is: tests share a clock and a port range within a process."""
import json, os, re, shutil, subprocess, sys
from pathlib import Path

# Tests with a running brain have time limits, so they run on machines of their own
LIVE = "brain_server::tests::live_data::"
LIB_PARTS = 6
LIVE_PARTS = 2
# Tests that run for a minute or more. Each goes to another part, as far as there are parts
SLOW = [
    "feagi_connectome::tests::memory_engine::many_memories_of_a_full_area_make_room_the_same_on_1_and_8_threads",
    "feagi_connectome::tests::memory_engine::many_memories_of_an_area_age_the_same_on_1_2_and_8_threads",
    "feagi_connectome::tests::memory_engine::many_twins_of_a_large_source_play_the_same_on_1_2_and_8_threads",
    "burst_cpu::parallel_burst_engines::rayon_engine::fire_limit_tests::a_limit_of_1600",
]
# The package whose library holds most tests, and is split
MAIN = "feagi"
MANIFEST = "tests.json"
RESULT = re.compile(rb"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored;")


class Refused(Exception):
    pass


def pack(messages, out, root):
    out.mkdir(parents=True, exist_ok=True)
    programs = []
    for line in messages.read_text().splitlines():
        if not line.startswith("{"):
            continue
        message = json.loads(line)
        if message.get("reason") != "compiler-artifact" or not message["profile"]["test"] or not message.get("executable"):
            continue
        source = Path(message["executable"])
        folder = Path(message["manifest_path"]).parent
        package = re.search(r'^name\s*=\s*"([^"]+)"', Path(message["manifest_path"]).read_text(), re.M).group(1)
        kind = message["target"]["kind"]
        library = any(k in ("lib", "rlib", "proc-macro", "dylib", "cdylib", "staticlib") for k in kind)
        shutil.copy2(source, out / source.name)
        programs.append({"file": source.name, "folder": folder.relative_to(root).as_posix(), "package": package,
                         "target": message["target"]["name"], "library": library})
    if sum(p["library"] and p["package"] == MAIN for p in programs) != 1:
        raise Refused(f"expected one test program of the library of {MAIN}")
    (out / MANIFEST).write_text(json.dumps(programs, indent=1))
    print(f"{len(programs)} test programs")


def programs_of(out):
    return json.loads((out / MANIFEST).read_text())


def main_program(out):
    return next(p for p in programs_of(out) if p["library"] and p["package"] == MAIN)


def environment(program, root):
    """What `cargo test` would set that a test program may read, and the folder it starts in"""
    folder = (root / program["folder"]).resolve()
    env = dict(os.environ, CARGO_MANIFEST_DIR=str(folder), CARGO_PKG_NAME=program["package"])
    # The test program of a macro crate loads the standard library of the toolchain
    if shutil.which("rustc"):
        libraries = subprocess.run(["rustc", "--print", "target-libdir"], capture_output=True, text=True, check=True).stdout.strip()
        variable = "DYLD_FALLBACK_LIBRARY_PATH" if sys.platform == "darwin" else "LD_LIBRARY_PATH"
        env[variable] = os.pathsep.join(filter(None, [libraries, env.get(variable)]))
    return env, folder


def names(out, program, root, ignored=False):
    env, folder = environment(program, root)
    command = [str((out / program["file"]).resolve()), "--list", "--format", "terse"] + (["--ignored"] if ignored else [])
    listed = subprocess.run(command, capture_output=True, text=True, check=True, env=env, cwd=folder).stdout
    return [line[: -len(": test")] for line in listed.splitlines() if line.endswith(": test")]


def deal(tests, parts, slow=()):
    """The tests in `parts` lists: the slow ones first, one after the other, then the rest in the order of their names"""
    missing = [name for name in slow if name not in tests]
    if missing:
        raise Refused("a test named as slow does not exist: " + ", ".join(missing))
    order = list(slow) + sorted(set(tests) - set(slow))
    dealt = [order[k::parts] for k in range(parts)]
    together = [name for part in dealt for name in part]
    if sorted(together) != sorted(tests):
        raise Refused("the parts together are not the list of tests, each once")
    if not all(dealt):
        raise Refused("a part holds no test")
    return dealt


def split(tests):
    """The library's tests as the parts of `lib` and of `live`"""
    live = [name for name in tests if LIVE in name]
    other = [name for name in tests if LIVE not in name]
    return {"lib": deal(other, LIB_PARTS, SLOW), "live": deal(live, LIVE_PARTS)}


def check(out, filters, root):
    tests = names(out, main_program(out), root)
    parts = split(tests)
    every = [name for kind in parts.values() for part in kind for name in part]
    if sorted(every) != sorted(tests):
        raise Refused("lib and live parts together are not the list of tests, each once")
    for kind, dealt in parts.items():
        print(f"{kind}: {sum(map(len, dealt))} tests in parts of {', '.join(str(len(p)) for p in dealt)}")
    print(f"together: {len(every)} of {len(tests)}, each once")
    # What `cargo test --lib FILTER` would run. All of it runs in the parts, so a match here is a test that runs
    run = []
    for program in programs_of(out):
        if program["library"]:
            skipped = set(names(out, program, root, ignored=True))
            run += [name for name in names(out, program, root) if name not in skipped]
    for text in filters:
        found = sum(text in name for name in run)
        print(f"filter {text}: {found} tests")
        if not found:
            raise Refused(f"no test matches {text}")


def execute(out, program, root, arguments):
    """Runs one test program. Gives its exit code and the numbers of its last result line"""
    env, folder = environment(program, root)
    result = None
    with subprocess.Popen([str((out / program["file"]).resolve())] + arguments, stdout=subprocess.PIPE,
                          env=env, cwd=folder) as run:
        for line in run.stdout:
            sys.stdout.buffer.write(line)
            sys.stdout.buffer.flush()
            found = RESULT.match(line)
            if found:
                result = tuple(map(int, found.groups()))
    return run.returncode, result


def run_part(out, kind, number, of, root):
    expected = {"lib": LIB_PARTS, "live": LIVE_PARTS}[kind]
    if of != expected or not 1 <= number <= of:
        raise Refused(f"`{kind}` has {expected} parts, asked for part {number} of {of}")
    program = main_program(out)
    part = split(names(out, program, root))[kind][number - 1]
    print(f"{kind} part {number} of {of}: {len(part)} tests", flush=True)
    code, result = execute(out, program, root, ["--exact"] + part)
    if code:
        raise Refused(f"the tests failed (exit code {code})")
    passed, _, ignored = result or (0, 0, 0)
    if not passed or passed + ignored != len(part):
        raise Refused(f"{len(part)} tests were asked for, {passed} passed and {ignored} are ignored")


def run_rest(out, root):
    main = main_program(out)
    failed, passed = [], 0
    for program in programs_of(out):
        if program == main:
            continue
        print(f"\n== {program['package']}: {program['target']}", flush=True)
        code, result = execute(out, program, root, [])
        passed += result[0] if result else 0
        if code or not result:
            failed.append(f"{program['package']}: {program['target']}")
    if failed:
        raise Refused("failed: " + ", ".join(failed))
    if not passed:
        raise Refused("no test ran")


def main(argv, root=None):
    root = (root or Path.cwd()).resolve()
    try:
        if len(argv) == 3 and argv[0] == "pack":
            pack(Path(argv[1]), Path(argv[2]), root)
        elif len(argv) >= 2 and argv[0] == "check":
            check(Path(argv[1]), argv[2:], root)
        elif len(argv) == 5 and argv[0] == "part" and argv[2] in ("lib", "live"):
            run_part(Path(argv[1]), argv[2], int(argv[3]), int(argv[4]), root)
        elif len(argv) == 2 and argv[0] == "rest":
            run_rest(Path(argv[1]), root)
        else:
            print(__doc__, file=sys.stderr)
            return 2
    except Refused as refused:
        print(f"ci_tests.py: {refused}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
