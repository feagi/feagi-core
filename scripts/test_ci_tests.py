"""Tests of ci_tests.py: python3 -B scripts/test_ci_tests.py"""
import contextlib, io, re, sys, unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import ci_tests
from ci_tests import LIB_PARTS, LIVE, LIVE_PARTS, Refused, SLOW, deal, split

OTHER = [f"area::test_{n:03}" for n in range(100)]
LIVE_ONES = [f"runtimes::{LIVE}test_{n}" for n in range(5)]


class Parts(unittest.TestCase):
    def test_every_test_is_in_one_part(self):
        parts = split(OTHER + LIVE_ONES + SLOW)
        lib = [name for part in parts["lib"] for name in part]
        live = [name for part in parts["live"] for name in part]
        self.assertEqual(sorted(lib), sorted(OTHER + SLOW))
        self.assertEqual(sorted(live), sorted(LIVE_ONES))
        self.assertEqual((len(parts["lib"]), len(parts["live"])), (LIB_PARTS, LIVE_PARTS))

    def test_the_slow_tests_are_apart_and_the_parts_even(self):
        parts = split(OTHER + LIVE_ONES + SLOW)["lib"]
        self.assertTrue(all(sum(name in SLOW for name in part) <= 1 for part in parts))
        self.assertLessEqual(max(map(len, parts)) - min(map(len, parts)), 1)

    def test_the_order_of_the_list_does_not_matter(self):
        self.assertEqual(split(OTHER + LIVE_ONES + SLOW), split(list(reversed(OTHER + LIVE_ONES + SLOW))))

    def test_a_slow_test_that_does_not_exist_is_refused(self):
        with self.assertRaisesRegex(Refused, "does not exist"):
            split(OTHER + LIVE_ONES + SLOW[1:])

    def test_a_part_without_a_test_is_refused(self):
        with self.assertRaisesRegex(Refused, "holds no test"):
            deal(["a"], 2)

    def test_a_test_listed_twice_is_refused(self):
        with self.assertRaisesRegex(Refused, "each once"):
            deal(["a", "a", "b"], 2)

    def test_the_workflow_runs_every_part_once(self):
        workflow = Path(__file__).resolve().parent.parent / ".github/workflows/ci.yml"
        runs = re.findall(r'^ +- \{ name: .*, run: "((?:part|rest) .*)" \}$', workflow.read_text(), re.M)
        parts = [f"part test-programs {kind} {k} {count}"
                 for kind, count in (("lib", LIB_PARTS), ("live", LIVE_PARTS)) for k in range(1, count + 1)]
        self.assertEqual(sorted(runs), sorted(parts + ["rest test-programs"]))

    def test_an_unknown_command_fails(self):
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(ci_tests.main(["part"]), 2)


if __name__ == "__main__":
    unittest.main()
