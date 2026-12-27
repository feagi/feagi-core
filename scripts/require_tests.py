#!/usr/bin/env python3
"""Runs a `cargo test` command and fails when no test ran: a filter that matches nothing passes in cargo.
python3 -B scripts/require_tests.py cargo test --lib some::path::
The command's output is shown as it comes, and its exit code is passed on."""
import re, subprocess, sys

PASSED = re.compile(rb"^test result: \w+\. (\d+) passed;")

def main(command, out=None):
    out = out or sys.stdout.buffer
    if not command:
        print("require_tests.py: no command given", file=sys.stderr)
        return 2
    passed = 0
    # Only stdout is read: the results of the tests are there, and stderr stays the command's own
    with subprocess.Popen(command, stdout=subprocess.PIPE) as run:
        for line in run.stdout:
            out.write(line)
            out.flush()
            found = PASSED.match(line)
            if found:
                passed += int(found.group(1))
    if run.returncode:
        # A command that a signal ended has a negative code
        return run.returncode if run.returncode > 0 else 1
    if not passed:
        print("require_tests.py: no test ran, so this check checked nothing", file=sys.stderr)
        return 1
    return 0

if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
