"""Tests of require_tests.py: python3 -B scripts/test_require_tests.py"""
import io, sys, unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import require_tests

RESULT = "test result: ok. %d passed; 0 failed; %d ignored; 0 measured; %d filtered out"

def command(*lines, code=0):
    """A program that prints the lines and ends with `code`, in place of cargo"""
    return [sys.executable, "-c", "import sys\nfor line in %r: print(line)\nsys.exit(%d)" % (list(lines), code)]

class RequireTests(unittest.TestCase):
    def run_it(self, *lines, code=0):
        out = io.BytesIO()
        return require_tests.main(command(*lines, code=code), out), out.getvalue().decode()

    def test_a_filter_that_matches_no_test_fails(self):
        self.assertEqual(self.run_it("running 0 tests", RESULT % (0, 0, 12))[0], 1)

    def test_ignored_tests_that_did_not_run_do_not_count(self):
        self.assertEqual(self.run_it(RESULT % (0, 3, 0))[0], 1)

    def test_output_without_a_result_fails(self):
        self.assertEqual(self.run_it("measure_the_wait: test")[0], 1)

    def test_a_failing_command_fails_with_its_code(self):
        self.assertEqual(self.run_it(RESULT % (2, 0, 0), code=101)[0], 101)

    def test_a_run_passes_and_is_shown(self):
        code, out = self.run_it("test a ... ok", RESULT % (0, 0, 5), RESULT % (1, 0, 0))
        self.assertEqual(code, 0)
        self.assertIn("test a ... ok", out)

    def test_no_command_fails(self):
        self.assertEqual(require_tests.main([]), 2)

if __name__ == "__main__":
    unittest.main()
