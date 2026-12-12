"""The second run of the tests that failed in a merge's full run: a flaky test alone does not turn a merge red."""
import re
import shlex

FAILED = re.compile(r"test (\S+)(?: - should panic)? \.\.\. FAILED")
PASSED = re.compile(r"test (\S+)(?: - should panic)? \.\.\. ok")
SUMMARY = re.compile(r"test result: FAILED\. \d+ passed; (\d+) failed;")
RED_PROGRAM = re.compile(r"error: test failed(?: \(exit -?\d+\))?, to rerun pass ")
TEST_FAILURE = 101


def failed_tests(code, lines):
    """The failed tests of a full run, or [] unless named tests explain every red test program: a crash, a doctest or a
    build error leaves a program that a second run of names would not repeat."""
    names = [m[1] for line in lines if (m := FAILED.fullmatch(line))]
    counts = [int(m[1]) for line in lines if (m := SUMMARY.match(line))]
    red = sum(1 for line in lines if RED_PROGRAM.match(line))
    if code != TEST_FAILURE or not names or len(names) != sum(counts) or red != len(counts):
        return []
    return list(dict.fromkeys(names))


def command(names):
    # The doctests again as a whole: a red run may end before it reaches them.
    wanted = " ".join(map(shlex.quote, names))
    return f"cargo test --workspace --no-fail-fast -- --exact {wanted} && cargo test --workspace --doc"


def all_passed(names, lines):
    return set(names) <= {m[1] for line in lines if (m := PASSED.fullmatch(line))}
