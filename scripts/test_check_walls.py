#!/usr/bin/env python3
"""Tests of check_walls.py on small folder trees. Run: python3 test_check_walls.py"""
import contextlib
import io
import os
import re
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import check_walls

def declare(files):
    """Adds a `mod` line for every file of src/ that no file of the tree declares, so that each tree is a crate"""
    files = dict(files)
    todo = [name for name in files if name.startswith("src/") and name.endswith(".rs") and name != "src/lib.rs"]
    for name in todo:  # grows when a mod.rs has to be made
        path = Path(name)
        stem, folder = (path.parent.name, path.parent.parent) if path.name == "mod.rs" else (path.stem, path.parent)
        by_path = rf"{stem}/mod\.rs" if path.name == "mod.rs" else rf"{stem}\.rs"
        declared = rf'\bmod\s+{stem}\b|(path\s*=|include!\()\s*"(?:[^"]*/)?{by_path}"'
        texts = (text for other, text in files.items() if other.startswith("src/") and isinstance(text, str))
        if any(re.search(declared, text) for text in texts):
            continue
        parent = "src/lib.rs" if folder == Path("src") else f"{folder.as_posix()}/mod.rs"
        if parent not in files:
            todo.append(parent)
        files[parent] = files.get(parent, "") + f"\nmod {stem};"
    return files

class Walls(unittest.TestCase):
    def tree(self, files, without=(), declared=True):
        """A layout that passes, with the given files put in or replaced"""
        root = Path(tempfile.mkdtemp(dir=self.tmp.name))
        base = {"src/lib.rs": "", "src/basis/mod.rs": ""}
        base.update({f"src/{part}/mod.rs": "" for part in check_walls.ALLOWED if part not in without})
        if "basis" in without:
            del base["src/basis/mod.rs"]
        files = {**base, **files}
        for name, text in (declare(files) if declared else files).items():
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(text if isinstance(text, bytes) else text.encode())
        return root

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        # The lists name files of the real repository. A small tree sets its own
        for listed in (check_walls.UNDECLARED, check_walls.ALLOWED_INCLUDES):
            patch = mock.patch.dict(listed, clear=True)
            patch.start()
            self.addCleanup(patch.stop)

    def run_check(self, root):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = check_walls.main(["check_walls.py", str(root)])
        self.errors = err.getvalue()
        return code, out.getvalue()

    def allowed(self, files):
        code, out = self.run_check(self.tree(files))
        self.assertEqual(code, 0, f"{files}\n{out}")

    def refused(self, files, *expected, count=1, without=(), declared=True):
        code, out = self.run_check(self.tree(files, without, declared))
        self.assertEqual(code, 1, f"{files}\n{out}")
        self.assertIn(f", {count} findings", out, f"{files}\n{out}")
        for text in expected:
            self.assertIn(text, out)

    def unreadable(self, files, *expected):
        code, out = self.run_check(self.tree(files))
        self.assertEqual(code, 2, f"{files}\n{out}")
        for text in expected:
            self.assertIn(text, self.errors)

    def part(self, part, code):
        return {f"src/{part}/mod.rs": code}

    def test_clean_tree(self):
        self.allowed({})

    def test_crate_paths(self):
        self.allowed(self.part("burst_basis", "fn f() { crate::basis::x(); crate::connectome_basis::y(); }"))
        self.allowed(self.part("basis", "use crate::basis::x;"))
        self.refused(self.part("basis", "\nuse crate::connectome_basis::x;"),
                     "src/basis/mod.rs:2: basis names `crate::connectome_basis::x`", "may name only no other part")
        self.refused(self.part("feagi_io_units", "fn f() -> crate::feagi_genome::X {}"), "not feagi_genome")

    def test_each_row_of_the_table(self):
        for part, may in check_walls.ALLOWED.items():
            self.allowed(self.part(part, "".join(f"use crate::{other}::x;\n" for other in may.split())))
            others = [p for p in check_walls.ALLOWED if p != part and p not in may.split()]
            self.refused(self.part(part, "".join(f"use crate::{other}::x;\n" for other in others)), count=len(others))

    def test_engines_never_each_other(self):
        self.refused(self.part("burst_cpu", "use crate::burst_esp32::x;"), "not burst_esp32")
        self.refused(self.part("runtimes", "use crate::burst_wgpu::x;"), "not burst_wgpu")

    def test_old_names_and_dollar_crate(self):
        self.allowed(self.part("feagi_interop", "use ::feagi_basis::x; fn f() { feagi_basis::y() }"))
        for code in ("use ::feagi_basis::x;", "fn f() { ::feagi_basis::y() }", "fn f() { feagi_basis::y() }",
                     "fn f() -> ::feagi_basis::Y {}", "use feagi_basis;"):
            self.refused(self.part("feagi_migrator", code), "not basis")
        self.refused(self.part("feagi_interop", "fn f() { ::feagi_basis::feagi_genome::y() }"), "not feagi_genome")
        macro = "macro_rules! m { () => { $crate::%s::x() } }"
        self.allowed(self.part("connectome_basis", macro % "basis"))
        self.refused(self.part("connectome_basis", macro % "feagi_genome"), "not feagi_genome")
        in_use = "macro_rules! m { () => { use $crate::feagi_genome::x; } }"
        self.refused(self.part("connectome_basis", in_use), "not feagi_genome")
        glob = "macro_rules! m { () => { use $crate::*; } }"
        self.refused(self.part("connectome_basis", glob), "glob of the crate root")
        self.refused(self.part("basis", "fn f() { ::burst_cpu::y() }"), "not burst_cpu")

    def test_super_chains(self):
        self.allowed({"src/burst_cpu/a/b.rs": "use super::super::x; fn f() { super::y() }"})
        self.allowed({"src/burst_cpu/a/b.rs": "use super::super::super::basis::x;"})
        self.refused({"src/burst_cpu/a/b.rs": "use super::super::super::burst_esp32::x;"}, "not burst_esp32")
        self.refused({"src/burst_cpu/a/mod.rs": "fn f() { self::super::super::burst_esp32::y() }"}, "not burst_esp32")
        self.refused(self.part("burst_cpu", "mod a { use super::super::burst_esp32; }"), "not burst_esp32")
        self.allowed(self.part("burst_cpu", "mod a { use super::*; }"))
        self.refused(self.part("burst_cpu", "use super::*;"), "glob of the crate root")

    def test_nested_use_groups(self):
        self.allowed(self.part("feagi_pns", "use crate::{basis::{a, b}, feagi_interop::c};"))
        self.refused(self.part("feagi_pns", "use crate::{\n    basis::a,\n    {burst_cpu::{b, c::d}},\n};"),
                     "mod.rs:3", "burst_cpu::b", "burst_cpu::c::d", count=2)

    def test_pub_in(self):
        self.allowed(self.part("burst_cpu", "pub(in crate::burst_cpu) fn f() {} pub(crate) fn g() {}"))
        self.refused(self.part("burst_cpu", "pub(in crate::burst_esp32) fn f() {}"), "not burst_esp32")

    def test_globs_and_aliases(self):
        self.allowed(self.part("feagi_pns", "use crate::basis::*; use crate::feagi_genome as g;"))
        self.refused(self.part("basis", "use crate::feagi_genome::*;"), "crate::feagi_genome::*")
        self.refused(self.part("basis", "use crate::feagi_genome as g;"), "as g")
        for code in ("use crate::*;", "use feagi_basis::*;"):
            self.refused(self.part("feagi_pns", code), "glob of the crate root")
        for code in ("use crate as root;", "use crate::{self as root};", "extern crate self as root;"):
            self.refused(self.part("feagi_pns", code), "another name for the crate root")

    def test_re_exports(self):
        through = "use crate::feagi_connectome::connectome_basis::x;"
        self.allowed(self.part("feagi_genome", through))
        self.refused(self.part("feagi_interop", through), "not feagi_connectome")
        self.refused(self.part("basis", "pub use crate::burst_cpu;"), "not burst_cpu")

    def test_names_at_the_crate_root(self):
        basis = {"src/basis/mod.rs": "pub mod quantization;\n#[macro_export]\nmacro_rules! m { () => {} }",
                 "src/basis/voxels.rs": "", "src/basis/quantization.rs": ""}
        engine = self.part("burst_cpu", "#[macro_export]\nmacro_rules! engine_macro { () => {} }")
        use = "use crate::quantization::X; use crate::voxels::Y; fn f() { crate::m!(); }"
        self.allowed({**basis, **self.part("feagi_interop", use)})
        self.refused({**basis, **self.part("feagi_migrator", use)}, "not basis", count=3)
        self.refused({**engine, **self.part("feagi_pns", "fn f() { crate::engine_macro!(); }")}, "not burst_cpu")
        self.refused(self.part("feagi_pns", "use crate::genome::data::X;"), "public API")
        self.allowed(self.part("runtimes", "use crate::genome::data::X;"))

    def test_comments_and_strings(self):
        text = ('// use crate::burst_cpu;\n/* crate::burst_cpu /* inner */ crate::burst_cpu */\n'
                'const A: &str = "crate::burst_cpu \\" crate::burst_cpu";\nconst B: &str = r#"a " crate::burst_cpu"#;\n'
                "const C: char = '\"'; fn f<'a>(x: &'a u8) {} const D: &[u8] = b\"crate::burst_cpu\";\n")
        self.allowed(self.part("basis", text))
        self.refused(self.part("basis", text + "use crate::burst_cpu;"), "mod.rs:6")

    def test_test_code(self):
        use = "use crate::basis::x;"
        for code in (f"#[cfg(test)]\nmod t {{ {use} }}", f"#[cfg(all(test, feature = \"std\"))]\n{use}",
                     f"#[test]\nfn t() {{ {use} }}", f"#![cfg(test)]\n{use}"):
            self.allowed(self.part("feagi_connectome", code))
        for code in (use, f"#[cfg(not(test))]\n{use}", f"#[cfg(any(test, feature = \"x\"))]\n{use}",
                     f"#[cfg(feature = \"test\")]\n{use}", f"#[cfg(test)]\nmod t {{}}\n{use}",
                     f"#[cfg(test)]\nuse crate::basis::y;\n{use}"):
            self.refused(self.part("feagi_connectome", code), "code of feagi_connectome")
        self.refused(self.part("feagi_connectome", "#[cfg(test)]\nuse crate::burst_cpu::x;"), "test code of")

    def test_test_folders(self):
        inner = {"src/feagi_connectome/tests/mod.rs": "mod deep;",
                 "src/feagi_connectome/tests/deep.rs": "use crate::basis::x;"}
        self.allowed({**self.part("feagi_connectome", "#[cfg(test)]\nmod tests;"), **inner})
        self.refused({**self.part("feagi_connectome", "mod tests;"), **inner}, "deep.rs:1")

    def test_lib(self):
        parts = "mod basis;\npub(crate) mod burst_cpu;\npub mod runtimes;\n"
        api = "pub mod genome { pub mod basis {} }\n#[doc(hidden)]\npub use feagi_basis::__private;\n"
        self.allowed({"src/lib.rs": parts + api})
        self.refused({"src/lib.rs": "pub mod burst_cpu;"}, "src/lib.rs:1", "private module")
        for code in ("#[doc(hidden)]\nmod burst_cpu;", "#[doc(hidden)]\n#[cfg(unix)]\npub use burst_cpu;",
                     "#[doc(hidden)]\npub use crate::burst_cpu::*;"):
            self.refused({"src/lib.rs": code}, "not handed out hidden")

    def test_rows_and_folders(self):
        self.refused(self.part("feagi_new", ""), "needs a row")
        self.refused({}, "needs its folder", without=("burst_cuda",))
        code, out = self.run_check(self.tree({"src/burst_cuda.rs": ""}, without=("burst_cuda",)))
        self.assertEqual(code, 0, out)

    def test_gpu_crates(self):
        self.allowed({**self.part("burst_wgpu", "use wgpu::Device;"), **self.part("burst_cuda", "use cust::x; use cuda::y;")})
        for code in ("use wgpu::Device;", "fn f() { ::cust::init() }", "extern crate cuda;", "use wgpu;"):
            self.refused(self.part("burst_cpu", code), "GPU crate")
        self.refused({"src/lib.rs": "use wgpu::x;"}, "GPU crate")
        self.refused({"examples/a.rs": "use cust::x;"}, "GPU crate")

    def test_programs(self):
        good = ("use feagi_core::connectome::burst_basis;\nuse feagi_core::feagi_basis::x;\n"
                "mod feagi_pns;\nfn f() { burst_basis::y(); feagi_pns::z(); crate::burst_cpu(); std::mem::drop(1) }")
        self.allowed({"tests/a.rs": good, "crates/feagi-trainer/src/lib.rs": good,
                      "crates/feagi-macro-components/src/lib.rs": "use feagi_basis::x;", "target/a.rs": "use burst_cpu::x;"})
        for folder in ("tests", "examples", "benches", "crates/feagi-trainer/src"):
            self.refused({f"{folder}/a.rs": "use feagi_basis::x;"}, f"{folder}/a.rs:1", "only feagi_core::")
        for code in ("fn f() { connectome_burst::x() }", "extern crate feagi_genome;",
                     "mod burst_cpu; use ::burst_cpu::x;"):
            self.refused({"tests/a.rs": code}, "only feagi_core::")

    def test_benches(self):
        take = '#[path = "../src/%s/mod.rs"]\nmod %s;\n'
        basis, cpu = take % ("basis", "basis"), take % ("burst_cpu", "burst_cpu")
        use = "extern crate self as feagi_basis;\nuse crate::{basis::x, burst_cpu::y};\nfn f() { burst_cpu::z() }"
        self.allowed({"benches/a.rs": basis + cpu + use})
        for include in ("mod shared;", '#[path = "shared.rs"]\nmod s;', 'include!("shared.rs");'):
            self.allowed({"benches/a.rs": include + use.split("\n")[1], "benches/shared.rs": basis + cpu})
            self.allowed({"benches/a.rs": include + basis + cpu, "benches/shared.rs": use.split("\n")[1]})
        self.refused({"benches/a.rs": basis + "use crate::burst_cpu::y;"}, "parts it declares")
        self.refused({"benches/a.rs": use, "benches/b.rs": basis + cpu}, "parts it declares", count=3)
        self.refused({"benches/a.rs": "use feagi_basis::x;"}, "only feagi_core::")
        for code in (take % ("basis", "other"), '#[path = "../src/basis/x.rs"]\nmod basis;',
                     '#[path = "../src/lib.rs"]\nmod basis;'):
            self.refused({"benches/a.rs": code}, "takes a part from src/")
        for file in ("tests/a.rs", "examples/a.rs"):
            self.refused({file: basis}, "takes a part from src/")
        trainer = '#[path = "../../../src/basis/mod.rs"]\nmod basis;'
        self.refused({"crates/feagi-trainer/src/lib.rs": trainer}, "takes a part from src/")
        self.allowed({"tests/a.rs": '#[path = "src/x.rs"]\nmod x;'})

    def test_files_taken_in(self):
        other = {"src/burst_cpu/x.rs": "", "src/burst_esp32/y.rs": ""}
        for take in ('#[path = "%s"]\nmod m;', 'include!("%s");', 'const A: &str = include_str!("%s");',
                     'const A: &[u8] = include_bytes!("%s");', '#[cfg_attr(unix, path = "%s")]\nmod m;'):
            self.allowed({**other, **self.part("burst_cpu", take % "x.rs")})
            self.refused({**other, **self.part("burst_cpu", take % "../burst_esp32/y.rs")}, "not burst_esp32")
        self.refused({**other, **self.part("burst_cpu", 'include!("../lib.rs");')}, "public API")
        self.allowed({**other, **self.part("burst_cpu", 'mod a { #[path = "../x.rs"] mod m; }')})
        self.refused({**other, **self.part("burst_cpu", 'mod a { #[path = "../../burst_esp32/y.rs"] mod m; }')},
                     "not burst_esp32")
        deep = {"src/burst_cpu/a.rs": 'mod b { #[path = "../../x.rs"] mod m; }'}
        self.allowed({**other, **deep})
        in_test = '#[cfg(test)]\n#[path = "../basis/mod.rs"]\nmod m;'
        self.allowed(self.part("feagi_connectome", in_test))
        self.refused(self.part("feagi_connectome", in_test.replace("#[cfg(test)]\n", "")), "not basis")
        self.allowed(self.part("burst_cpu", 'const A: &[u8] = include_bytes!("../burst_esp32/y.bin");'))
        for code in ('include!(concat!(env!("OUT_DIR"), "/a.rs"));', 'include!(concat!("a", ".rs"));', 'include!("x.in");', 'include!(NAME);'):
            self.refused(self.part("burst_cpu", code), "can't be judged")

    def test_helpers_outside_src(self):
        take = '#[cfg(test)]\n#[path = "../../tests/common/a.rs"]\nmod a;'
        helper = "tests/common/a.rs"
        self.allowed({**self.part("burst_cpu", take), helper: "use crate::basis::x;"})
        self.refused({**self.part("burst_cpu", take), helper: "use crate::burst_esp32::x;"}, "not burst_esp32")
        self.refused(self.part("burst_cpu", take), "has to exist")
        self.allowed({**self.part("burst_esp32", take), helper: "use crate::burst_cpu::x;"})
        self.refused({**self.part("burst_cpu", take.replace("#[cfg(test)]\n", "")), helper: ""}, "only test code")

    def test_test_file_by_path(self):
        files = {"src/feagi_connectome/checks.rs": "use crate::basis::x;"}
        declare = '#[cfg(test)]\n#[path = "checks.rs"]\nmod tests;'
        self.allowed({**files, **self.part("feagi_connectome", declare)})
        self.refused({**files, **self.part("feagi_connectome", '#[path = "checks.rs"]\nmod tests;')}, "checks.rs:1")
        theirs = '#[cfg(test)]\n#[path = "../feagi_connectome/checks.rs"]\nmod t;'
        self.refused({**files, **self.part("feagi_genome", theirs)}, "checks.rs:1", "code of feagi_connectome")

    def test_leading_colons(self):
        self.allowed(self.part("basis", "fn f() { <A as B>::c(); Vec::<u8>::new(); let a = x > ::core::y; }"))
        for code in ("impl<T> ::burst_cpu::X for T {}", "const A: bool = 1 > ::burst_cpu::Y;",
                     "const A: bool = a < b && c > ::burst_cpu::Y;", "pub struct S(pub ::burst_cpu::X);",
                     "fn f(a: *const ::burst_cpu::X) {}"):
            self.refused(self.part("basis", code), "not burst_cpu")
        self.refused(self.part("feagi_migrator", "impl<T> ::feagi_basis::X for T {}"), "not basis")
        self.refused({"tests/a.rs": "impl<T> ::feagi_basis::X for T {}"}, "only feagi_core::")

    def test_nested_cfg(self):
        use = "use crate::basis::x;"
        for cfg in ('all(test, any(feature = "a", feature = "b"))', 'all(test, not(feature = "a"))',
                    "any(test, test)", "not(not(test))", "not(any(not(test), unix))", "any(all(test, unix), all(windows, test))"):
            self.allowed(self.part("feagi_connectome", f"#[cfg({cfg})]\n{use}"))
        for cfg in ('any(test, not(feature = "a"))', "not(all(test, unix))", "all(any(test, unix))", "not(unix)"):
            self.refused(self.part("feagi_connectome", f"#[cfg({cfg})]\n{use}"), "not basis")

    def test_built_and_string_paths(self):
        macro = "macro_rules! m { ($p:ident) => { %s } }"
        self.allowed(self.part("burst_cpu", macro % "crate::basis::$p::x()"))
        for code in ("crate::$p::x()", "$crate::$p::x()", "use $crate::$p::x;", "super::$p::x()"):
            self.refused(self.part("burst_cpu", macro % code), "can't be judged")
        allowed = ('#[serde(with = "crate::basis::x", crate = "::feagi_basis::y")]\nstruct S;\n'
                   '#[doc = "crate::burst_esp32::x"]\n#[deprecated(note = "crate::burst_esp32::x")]\nstruct T;')
        self.allowed(self.part("burst_cpu", allowed))
        for attr in ('serde(with = "crate::burst_esp32::x")', 'serde(crate = "::burst_esp32::x")',
                     'serde(bound = "T: crate :: burst_esp32::X")'):
            self.refused(self.part("burst_cpu", f"#[{attr}]\nstruct S;"), "not burst_esp32")

    def test_bench_rule_edges(self):
        take = '#[path = "../src/%s/mod.rs"]\n%s %s;'
        self.allowed({"benches/a.rs": take % ("basis", "mod", "basis")})
        for code in (take % ("basis", "struct", "basis"), take % ("other", "mod", "other")):
            self.refused({"benches/a.rs": code}, "takes a part from src/")
        parts = '#[path = "../src/basis/mod.rs"]\nmod basis;'
        self.allowed({"benches/a.rs": "mod shared;\n" + parts, "benches/shared/mod.rs": "use crate::basis::x;"})
        self.refused({"benches/a.rs": "mod shared;", "benches/shared/mod.rs": "use crate::basis::x;"},
                     "parts it declares")

    def test_programs_taking_parts(self):
        self.allowed({"tests/a.rs": 'include!("common/x.rs");\nconst A: &str = include_str!("../src/lib.rs");'})
        for file in ("tests/a.rs", "benches/a.rs"):
            for code in ('include!("../src/basis/x.rs");', '#[cfg_attr(unix, path = "../src/basis/mod.rs")]\nmod basis;'):
                self.refused({file: code}, "takes a part from src/")
            self.refused({file: 'include!(concat!("../src/", "x.rs"));'}, "can't be judged")

    def test_part_without_rust(self):
        root = self.tree({"src/burst_cpu/notes.txt": ""}, without=("burst_cpu",))
        self.assertEqual(self.run_check(root)[0], 2)

    def test_unreadable_layouts(self):
        empty = Path(self.tmp.name)
        self.assertEqual(self.run_check(empty)[0], 2)
        self.assertEqual(self.run_check(self.tree({"src/basis/mod.rs": b"\xff\xfe"}))[0], 2)
        bare = self.tree({}, without=tuple(check_walls.ALLOWED))
        (bare / "src/basis").mkdir()
        self.assertEqual(self.run_check(bare)[0], 2)
        for missing in ("src/lib.rs", "src/basis/mod.rs"):
            root = self.tree({})
            (root / missing).unlink()
            if missing != "src/lib.rs":
                (root / "src/basis").rmdir()
            self.assertEqual(self.run_check(root)[0], 2, missing)

    # -------------------------------------------- finding 1: test code only if no normal path reaches a file

    def real(self, declarations):
        return {"src/feagi_connectome/real.rs": "use crate::basis::x;", **self.part("feagi_connectome", declarations)}

    def test_normal_declaration_beats_test_ones(self):
        for code in ('mod real; #[cfg(test)] mod t { const S: &str = include_str!("real.rs"); }',
                     'mod real; #[cfg(test)] mod t { const S: &[u8] = include_bytes!("real.rs"); }',
                     'mod real; #[cfg(test)] #[path = "real.rs"] mod t;',
                     '#[cfg(test)] pub mod real; #[cfg(not(test))] mod real;',
                     '#[cfg_attr(test, path = "fake.rs")] mod real;'):
            files = {**self.real(code), "src/feagi_connectome/fake.rs": ""} if "fake" in code else self.real(code)
            self.refused(files, "real.rs:1", "code of feagi_connectome")
        conditional = self.part("feagi_connectome", '#[cfg_attr(unix, path = "b.rs")] mod a;')
        self.refused({**conditional, "src/feagi_connectome/b.rs": "use crate::basis::x;"}, "b.rs:1")
        self.allowed(self.real('#[cfg(test)] mod real;'))
        self.allowed(self.real('#[cfg(test)] pub mod real; #[cfg(test)] #[path = "real.rs"] mod t;'))
        self.allowed({**self.real('#[cfg_attr(not(test), path = "other.rs")] mod real;'),
                      "src/feagi_connectome/other.rs": ""})

    def test_test_status_passes_down(self):
        deep = {"src/feagi_connectome/real/deep.rs": "use crate::basis::x;"}
        for declare, inside in (("#[cfg(test)] mod real;", "mod deep;"), ("mod real;", "#![cfg(test)]\nmod deep;"),
                                ("mod real;", "#[cfg(test)] mod deep;"), ("mod real;", "#[cfg(test)] mod t { mod x; }")):
            extra = {"src/feagi_connectome/real/t/x.rs": "use crate::basis::x;"} if "mod x" in inside else deep
            self.allowed({**self.part("feagi_connectome", declare), "src/feagi_connectome/real.rs": inside, **extra})
        self.refused({**self.part("feagi_connectome", "mod real;"), "src/feagi_connectome/real.rs": "mod deep;", **deep},
                     "deep.rs:1")

    def test_default_path_beside_conditional_ones(self):
        both = 'cfg_attr(not(test), cfg_attr(feature = "a", path = "other.rs"))'
        files = {**self.real(f"#[{both}] mod real;"), "src/feagi_connectome/other.rs": ""}
        self.refused(files, "real.rs:1", "code of feagi_connectome")

    def test_one_macro_name_in_two_parts(self):
        macro = "#[cfg(%s)]\n#[macro_export]\nmacro_rules! m { () => {} }"
        files = {**self.part("burst_cpu", macro % "unix"), **self.part("basis", macro % "not(unix)")}
        self.refused({**files, **self.part("feagi_pns", "fn f() { crate::m!(); }")}, "not burst_cpu")

    def test_inner_cfg_covers_only_its_block(self):
        self.allowed(self.part("feagi_connectome", "mod t { #![cfg(test)] use crate::basis::x; }"))
        self.refused(self.part("feagi_connectome", "mod t { #![cfg(test)] }\nuse crate::basis::x;"), "mod.rs:2")
        self.refused(self.part("feagi_connectome", "fn f() { #![cfg(test)] }\nuse crate::basis::x;"), "mod.rs:2")

    def test_macro_input_is_not_test_code(self):
        for code in ("keep! { #[cfg(test)] use crate::basis::x; }",
                     "macro_rules! m { () => { #[cfg(test)] use crate::basis::x; } }"):
            self.refused(self.part("feagi_connectome", code), "code of feagi_connectome")
        self.allowed(self.part("feagi_connectome", "#[cfg(test)] keep! { use crate::basis::x; }"))
        self.allowed(self.part("feagi_connectome", "#[cfg(test)] mod t { keep! { use crate::basis::x; } }"))

    def test_attribute_ends_no_later_than_what_it_stands_on(self):
        after = "\nfn g() { crate::basis::x() }"
        for code in ("fn f<#[cfg(test)] T>(a: T) {}", "fn f<#[cfg(test)] const N: usize>() {}",
                     "fn f<T, #[cfg(test)] const N: usize>() {}", "enum E { #[cfg(test)] A = 1 << 2, B }",
                     "fn f() { let v = [#[cfg(test)] a < b, c > d]; }", "struct S { #[cfg(test)] a: u8 }",
                     "fn f(#[cfg(test)] a: u8) {}", "fn f() { match a { #[cfg(test)] A => {} B => {} } }",
                     "fn f() { #[cfg(test)] unsafe { } }", "fn f() { #[cfg(test)] x(); }",
                     "#[cfg(test)] struct S<const N: usize>;", "#[cfg(test)] impl T for S {}"):
            self.refused(self.part("feagi_connectome", code + after), "mod.rs:2")
        for code in ("enum E { #[cfg(test)] A = 1 << 2,\n B(crate::basis::X) }",
                     "fn f() { let v = [#[cfg(test)] a < b,\n crate::basis::X > d]; }",
                     "fn f() { match a { #[cfg(test)] A => {}\n B => crate::basis::x(), } }",
                     "struct S { #[cfg(test)] a: u8,\n b: crate::basis::X }",
                     "fn f<#[cfg(test)] T>\n(a: crate::basis::X) {}",
                     "fn f<U, #[cfg(test)] T>\n(a: crate::basis::X) {}"):
            self.refused(self.part("feagi_connectome", code), "mod.rs:2")

    def test_cfg_forms(self):
        use = "use crate::basis::x;"
        for code in (f"#[cfg_attr(not(feature = \"a\"), cfg(test))]\n{use}", f"#[cfg(any())]\n{use}",
                     f"#[cfg(all(test,),)]\n{use}"):
            self.refused(self.part("feagi_connectome", code), "code of feagi_connectome") if "all" not in code \
                else self.allowed(self.part("feagi_connectome", code))
        self.allowed(self.part("feagi_connectome", f"#[cfg_attr(unix, cfg(test))]\n#[cfg(test)]\n{use}"))
        self.allowed(self.part("feagi_connectome", f"#[cfg_attr(not(test), cfg(test))]\n{use}"))

    def test_undeclared_files(self):
        lib = "\n".join(f"mod {part};" for part in check_walls.ALLOWED)
        stray = "src/burst_cpu/stray.rs"
        self.refused({"src/lib.rs": lib, stray: ""}, "stray.rs:1", "no declaration reaches this file", declared=False)
        self.refused({"src/lib.rs": lib, stray: "use crate::burst_esp32::x;"}, "not burst_esp32", count=2, declared=False)
        self.refused({"src/lib.rs": lib.replace("mod burst_cpu;", "")}, "burst_cpu/mod.rs:1", declared=False)
        listed = "src/basis/ui_parameters.rs"
        check_walls.UNDECLARED[listed] = "not declared"
        for code, count in (("", 0), ("use crate::burst_cpu::x;", 1)):
            code_out, out = self.run_check(self.tree({"src/lib.rs": lib, listed: code}, declared=False))
            self.assertEqual(code_out, count, out)
            self.assertIn("1 files are reached by no declaration and listed in UNDECLARED", out)
        self.refused({listed: ""}, "take it off UNDECLARED")
        check_walls.UNDECLARED.clear()
        orphan = {"src/lib.rs": lib, stray: '#[path = "../burst_esp32/y.rs"]\nmod y;', "src/burst_esp32/y.rs": ""}
        self.refused(orphan, "stray.rs:1", "y.rs:1", "stray.rs:2", "not burst_esp32", count=3, declared=False)

    # -------------------------------------------- finding 2: lifetimes and the other tokens

    def test_lifetimes(self):
        engine = "struct S<'a>(&'a ::feagi_basis::burst_esp32::X);"
        self.refused(self.part("burst_cpu", engine), "not burst_esp32")
        plain = "struct S<'a>(&'a ::feagi_basis::X);"
        self.refused(self.part("feagi_migrator", plain), "not basis")
        self.refused({"tests/a.rs": plain}, "only feagi_core::")
        for code in ("fn f<'a>(x: &'a ::burst_cpu::X) {}", "fn f(x: &'static dyn ::burst_cpu::X) {}",
                     "impl<'a> ::burst_cpu::X for &'a T {}"):
            self.refused(self.part("basis", code), "not burst_cpu")

    def test_literals_and_comments(self):
        before = ("fn f() { 'outer: loop { break 'outer; } } const A: char = 'a'; const B: u8 = b'\\'';\n"
                  "const C: char = '\\u{7b}'; const D: char = '{'; fn g<'a, 'b>(x: &'a u8, y: &'b u8) {}\n"
                  "const E: &[u8] = br\"{ \\\"; const F: &str = r##\"\"# }\"##; /* /* /* */ */ { */\n"
                  "const G: &core::ffi::CStr = c\"}\"; const H: f32 = 1.0e-3;\n")
        self.allowed(self.part("basis", before))
        self.refused(self.part("basis", before + "use crate::r#burst_cpu::x;"), "mod.rs:5", "not burst_cpu")
        self.refused(self.part("basis", "\ufeffuse crate /* a */ :: // b\n burst_cpu::x;"), "not burst_cpu")

    def test_unreadable_source(self):
        for code in ('const A: &str = "abc;', "/* /* */", 'const A: &str = r#"abc";', "fn f() {", "fn f() }",
                     "fn f() { ( ] }", "const A: u8 = `;"):
            self.unreadable(self.part("basis", code), "src/basis/mod.rs:1")
        self.unreadable({"tests/a.rs": "fn f() {"}, "tests/a.rs:1")

    def test_links(self):
        root = self.tree({})
        os.symlink(root / "src/burst_cpu", root / "src/basis/link")
        self.assertEqual(self.run_check(root)[0], 2)
        self.assertIn("src/basis/link:1: a link", self.errors)

    # -------------------------------------------- finding 3: modules inside test helpers outside src/

    def test_helper_submodules(self):
        take = '#[cfg(test)]\n#[path = "../../tests/common/a.rs"]\nmod a;'
        for helper, deep, inside in (
                ("tests/common/a.rs", "tests/common/deep.rs", "mod deep;"),
                ("tests/common/a.rs", "tests/common/deep/mod.rs", "mod deep;"),
                ("tests/common/a.rs", "tests/common/b/deep.rs", "mod b { mod deep; }"),
                ("tests/common/a.rs", "tests/common/b/deep.rs", "mod b { include!(\"deep.rs\"); }")):
            if "include" in inside:
                deep = "tests/common/deep.rs"
            files = {**self.part("burst_cpu", take), helper: inside}
            self.allowed({**files, deep: "use crate::basis::x;"})
            self.refused({**files, deep: "use crate::burst_esp32::x;"}, f"{deep}:1", "not burst_esp32")
        files = {**self.part("burst_cpu", take), "tests/common/a.rs": "mod deep;"}
        self.refused(files, "tests/common/a.rs:1", "has to exist")
        files["tests/common/deep.rs"] = "mod more;"
        self.refused({**files, "tests/common/deep/more.rs": "use super::super::super::super::burst_esp32::x;"},
                     "tests/common/deep/more.rs:1", "not burst_esp32")
        back = {**self.part("burst_cpu", take), "tests/common/a.rs": '#[path = "../../src/burst_esp32/y.rs"]\nmod y;',
                "src/burst_esp32/y.rs": ""}
        self.refused(back, "tests/common/a.rs:2", "not burst_esp32", "only a bench takes a part", count=2)

    # -------------------------------------------- finding 4: test modules of the crate root

    def test_root_test_module(self):
        lib = '#[cfg(test)]\n#[path = "../tests/common/ports.rs"]\nmod test_ports;'
        ports = {"src/lib.rs": lib, "tests/common/ports.rs": "pub fn free() {}"}
        for use in ("#[cfg(test)]\nuse crate::test_ports as ports;", "#[cfg(test)]\nmod t { fn f() { crate::test_ports::free() } }"):
            self.allowed({**ports, **self.part("feagi_interop", use)})
        for use in ("use crate::test_ports as ports;", "fn f() { crate::test_ports::free() }"):
            self.refused({**ports, **self.part("feagi_interop", use)}, "only test code may name")
        both = {**ports, "src/lib.rs": lib + "\n#[cfg(not(test))]\nmod test_ports {}"}
        self.refused({**both, **self.part("feagi_interop", "#[cfg(test)]\nuse crate::test_ports::free;")}, "public API")

    def test_root_test_module_hands_out_no_part(self):
        lib = '#[cfg(test)]\n#[path = "../tests/common/ports.rs"]\nmod test_ports;'
        for helper in ("pub use crate::burst_cpu::X;", "mod deep { pub use super::super::burst_cpu::X; }"):
            self.refused({"src/lib.rs": lib, "tests/common/ports.rs": helper}, "may name only basis, not burst_cpu")
        self.allowed({"src/lib.rs": lib, "tests/common/ports.rs": "pub use crate::basis::X;"})
        self.refused({"src/lib.rs": "#[cfg(test)]\nmod helpers { pub use crate::burst_cpu::X; }"},
                     "src/lib.rs:2", "may name only basis")
        self.refused({"src/lib.rs": "#[cfg(test)]\nmod helpers { mod deep; }",
                      "src/helpers/deep.rs": "use crate::burst_cpu::X;"}, "may name only basis", "needs a row", count=2)

    # -------------------------------------------- finding 5: generics after an attribute

    def test_generics_under_cfg_test(self):
        for code in ("fn f() { #[cfg(test)] let a: M<u8, crate::basis::X> = g(); }",
                     "fn f() { #[cfg(test)] let a = g::<u8, crate::basis::X>(); }",
                     "struct S { #[cfg(test)] a: HashMap<u8, crate::basis::X>, b: u8 }",
                     "struct S { b: u8, #[cfg(test)] pub(crate) a: M<N<u8, u8>, crate::basis::X> }",
                     "struct S(u8, #[cfg(test)] M<u8, crate::basis::X>);",
                     "enum E { #[cfg(test)] A(M<u8, crate::basis::X>), B }",
                     "enum E { A { #[cfg(test)] a: M<u8, crate::basis::X> } }",
                     "fn f(#[cfg(test)] a: M<u8, crate::basis::X>, b: u8) {}",
                     "struct S<T> where T: Copy { #[cfg(test)] a: M<T, crate::basis::X> }",
                     "#[cfg(test)] static A: M<u8, crate::basis::X> = M::new();",
                     "fn f() { S { #[cfg(test)] a: M::<u8, crate::basis::X>::new(), b } }"):
            self.allowed(self.part("feagi_connectome", code))

    # -------------------------------------------- finding 6: include! that isn't a plain string

    def test_include_without_a_plain_string(self):
        out_dir = 'include!(concat!(env!("OUT_DIR"), "/a.rs"));'
        for code in (out_dir, f"#[cfg(test)]\nmod t {{ {out_dir} }}", 'std::include!(env!("A"));', "include! { NAME }",
                     "macro_rules! m { ($p:literal) => { include!($p); } }",
                     'macro_rules! m { () => { include!("x.rs"); } }'):
            self.refused(self.part("burst_cpu", code), "can't be judged")
        self.refused(self.part("burst_cpu", "use std::include as take;"), "can't be followed")
        place = ("src/burst_cpu/mod.rs", 2)
        self.addCleanup(check_walls.ALLOWED_INCLUDES.pop, place, None)
        check_walls.ALLOWED_INCLUDES[place] = "made by build.rs, names nothing"
        self.allowed(self.part("burst_cpu", "\n" + out_dir))
        self.refused(self.part("burst_cpu", "\n\n" + out_dir), "mod.rs:3")
        self.refused(self.part("burst_esp32", "\n" + out_dir), "can't be judged")

    # -------------------------------------------- other ways to name a part without writing its path

    def test_names_the_root_gives(self):
        for lib, use in (("use crate::burst_cpu::Thing;", "use crate::Thing;"),
                         ("use burst_cpu as cpu;", "use crate::cpu::x;"),
                         ("use crate::burst_cpu as cpu;\nuse cpu as two;", "use crate::two::x;"),
                         ("pub use self::burst_cpu::x::Thing;", "fn f() -> crate::Thing {}"),
                         ("use crate as top;", "use crate::top::burst_cpu::x;"),
                         ("extern crate self as top;", "use ::top::burst_cpu::x;"),
                         ("extern crate self as top;", "fn f() { top::burst_cpu::x() }"),
                         ("mod shim { pub use crate::basis::x; }\nuse crate::burst_cpu::y as z;", "use crate::z;")):
            self.refused({"src/lib.rs": lib, **self.part("feagi_pns", use)}, "not burst_cpu")
        shim = "pub mod shim { pub mod deep { pub use crate::basis::a::*; } pub use crate::basis::b; }"
        self.allowed({"src/lib.rs": shim, **self.part("feagi_pns", "use crate::shim::deep::x;")})
        for lib in (shim + "\npub mod other {}", "pub mod shim { pub use crate::burst_cpu::x; }",
                    "pub mod shim { pub fn f() {} }", "pub fn shim() {}", "pub type shim = u8;", "some! { shim }"):
            name = "other" if "other" in lib else "shim"
            self.refused({"src/lib.rs": lib, **self.part("feagi_pns", f"use crate::{name}::x;")}, "public API")
        self.refused({"src/lib.rs": "use crate::burst_cpu::*;", **self.part("feagi_pns", "use crate::Thing;")}, "not burst_cpu")

    def test_crate_root_handed_on(self):
        for code in ("m!(crate);", "m!(crate, burst_cpu);", "m!(feagi_basis);", "fn f() { m!(super) }",
                     "macro_rules! m { () => { n!($crate) } }", "paste! { crate::[<a b>]::x() }"):
            self.refused(self.part("feagi_pns", code), "hands the crate root on")
        self.allowed(self.part("feagi_pns", "pub(crate) fn a() {} pub(super) fn b() {} mod m { pub(in super::super) fn c() {} "
                                            "pub(self) fn d() {} }"))
        self.refused(self.part("feagi_pns", "use super::{self as up};"), "another name for the crate root")
        self.refused(self.part("basis", "fn f() { m!($c::x, crate::burst_cpu) }"), "not burst_cpu")

    def test_super_in_a_macro(self):
        test_mod = "macro_rules! t { ($n:ident) => { #[cfg(test)] mod $n { use super::*; } } }"
        in_fn = "mod tests { macro_rules! t { ($n:ident) => { #[test] fn $n(){ super::go() } } } }"
        for code in (test_mod, f"#[cfg(test)]\nmod tests {{ {test_mod} }}", in_fn,
                     "macro_rules! t { () => { mod x { use super::*; } } }",
                     "mod a { macro_rules! m { () => { assert!(super::x()) } } }"):
            self.allowed(self.part("burst_cpu", code))
        inside = "mod a { %s macro_rules! m { () => { super::x::y() } } %s }"
        self.allowed(self.part("burst_cpu", inside % ("", "")))
        for before, after in (("#[macro_export]", ""), ("#[cfg_attr(unix, macro_export)]", ""), ("", "pub(crate) use m;"),
                              ("", "pub(crate) use {m as n};"), ("#![macro_use]", ""), ("#![cfg_attr(unix, macro_use)]", ""),
                              ("", "macro_rules! r { ($n:ident) => { use $n; } }")):
            self.refused(self.part("burst_cpu", inside % (before, after)), "depends on where it is used")
        for code in (f"#[macro_use]\nmod b {{ {inside % ('', '')} }}",
                     "mod a { macro_rules! m { () => { super::super::x() } } }",
                     "macro_rules! m { () => { mod x { use super::super::*; } } }",
                     "macro_rules! m { () => { use super::*; } }",
                     "macro_rules! m { () => { drop_it! { mod x { use super::y; } } } }",
                     "mod a { macro_rules! o { () => { macro_rules! i { () => { super::x() } } } } }",
                     "mod a { macro_rules! o { ($n:ident) => { macro_rules! $n { () => { super::x() } } } } }"):
            self.refused(self.part("burst_cpu", code), "depends on where it is used")

    def test_macro_use_above_the_file_of_a_macro(self):
        files = {"src/burst_cpu/a.rs": "mod b;", "src/burst_cpu/a/b.rs": "macro_rules! m { () => { super::x() } }"}
        self.allowed({**files, **self.part("burst_cpu", "mod a;")})
        self.refused({**files, **self.part("burst_cpu", "#[macro_use]\nmod a;")}, "b.rs:1")
        files.update({"src/burst_cpu/a.rs": "mod b; mod other;", "src/burst_cpu/a/other.rs": "pub(crate) use m;"})
        self.refused({**files, **self.part("burst_cpu", "mod a;")}, "b.rs:1")

    # -------------------------------------------- lists, a part's own macro_use, and rules that had no test

    def test_listed_files_that_are_gone(self):
        check_walls.UNDECLARED["src/basis/gone.rs"] = "why"
        self.refused({}, "src/basis/gone.rs:1: UNDECLARED", "take it off the list")
        check_walls.UNDECLARED.clear()
        check_walls.ALLOWED_INCLUDES[("src/basis/gone.rs", 7)] = "why"
        self.refused({}, "src/basis/gone.rs:7: ALLOWED_INCLUDES", "take it off the list")
        check_walls.ALLOWED_INCLUDES.clear()
        check_walls.ALLOWED_INCLUDES[("src/basis/mod.rs", 1)] = "why"
        self.allowed({})

    def test_macro_use_in_a_part_root_file(self):
        for code in ("#![macro_use]", "#![cfg_attr(unix, macro_use)]", "#![cfg_attr(unix, cfg_attr(test, macro_use))]"):
            self.refused(self.part("burst_cpu", code), "src/burst_cpu/mod.rs:1", "without naming it")
        code, out = self.run_check(self.tree({"src/burst_cuda.rs": "#![macro_use]"}, without=("burst_cuda",)))
        self.assertIn("src/burst_cuda.rs:1", out)
        self.allowed({**self.part("burst_cpu", "mod a; mod b { #![macro_use] }"), "src/burst_cpu/a.rs": "#![macro_use]"})

    def test_reached_by_tests_first_and_by_normal_code(self):
        files = {**self.part("feagi_connectome", "#[cfg(test)] pub mod a; #[cfg(not(test))] mod a;"),
                 "src/feagi_connectome/a.rs": 'include!("../basis/x.rs");', "src/basis/x.rs": ""}
        self.refused(files, "a.rs:1", "include ../basis/x.rs", "code of feagi_connectome")

    def test_test_mark_of_a_use_in_lib(self):
        lib = {"src/lib.rs": "#[cfg(test)]\nuse crate::basis::x as shim;"}
        self.allowed({**lib, **self.part("feagi_pns", "#[cfg(test)]\nuse crate::shim;")})
        self.refused({**lib, **self.part("feagi_pns", "use crate::shim;")}, "only test code may name")

    def test_test_mark_of_a_glob_in_lib(self):
        lib = {"src/lib.rs": "#[cfg(test)]\nuse crate::basis::*;"}
        self.allowed({**lib, **self.part("feagi_pns", "#[cfg(test)]\nuse crate::Thing;")})
        self.refused({**lib, **self.part("feagi_pns", "use crate::Thing;")}, "only test code may name")

    def test_include_keeps_the_module_depth(self):
        take = self.part("burst_cpu", 'mod a { include!("b.rs"); }')
        self.refused({**take, "src/burst_cpu/b.rs": "use super::super::burst_esp32::x;"}, "b.rs:1", "not burst_esp32")
        self.allowed({**take, "src/burst_cpu/b.rs": "use super::burst_esp32::x;"})

    def test_test_code_takes_nothing_from_outside_the_repository(self):
        (Path(self.tmp.name) / "outside.rs").write_text("")
        for take in ('#[path = "../../../outside.rs"]\nmod a;', 'include!("../../../outside.rs");'):
            self.refused(self.part("burst_cpu", f"#[cfg(test)]\nmod t {{}}\n#[cfg(test)]\n{take}"),
                         "outside the repository")

    def test_lib_hands_out_no_part(self):
        for code, text in (("pub use crate::burst_cpu;", "private module"), ("pub use burst_cpu as cpu;", "private module"),
                           ("pub use crate::burst_cpu::*;", "private module"),
                           ("use crate::burst_cpu as cpu;\npub use cpu as other;", "private module"),
                           ("#[macro_use]\nmod burst_cpu;", "without naming it"),
                           ("#[cfg_attr(unix, macro_use)]\nmod burst_cpu;", "without naming it"),
                           ("macro_rules! m { () => { crate::burst_cpu::x() } }", "without naming anything")):
            self.refused({"src/lib.rs": code}, text)
        self.allowed({"src/lib.rs": "pub use crate::burst_esp32::{esp_32, esp_32_s3};\npub extern crate self as feagi_basis;"})

    # -------------------------------------------- declarations the check can't follow

    def test_program_path_inside_inline_module(self):
        for start in ("../../", "../../../"):
            take = f'mod a {{ #[path = "{start}../src/basis/x.rs"] mod m; }}'
            self.refused({"tests/common/shared.rs": take}, "takes a part from src/")

    def test_modules_it_cant_follow(self):
        self.refused(self.part("burst_cpu", "mod gone;"), "mod.rs:1", "has to exist")
        self.refused({**self.part("burst_cpu", "mod two;"), "src/burst_cpu/two.rs": "", "src/burst_cpu/two/mod.rs": ""},
                     "two files could be this module")
        self.refused(self.part("burst_cpu", 'macro_rules! m { ($n:ident) => { mod $n; } }'), "a macro declares")
        self.refused({**self.part("burst_cpu", "macro_rules! m { () => { mod x; } }"), "src/burst_cpu/x.rs": ""},
                     "a macro declares", "no declaration reaches", count=2)
        self.refused(self.part("burst_cpu", '#[path = concat!("a", ".rs")]\nmod a;'), "not a plain string", count=1)
        self.refused({**self.part("burst_cpu", "mod a;"), "src/burst_cpu/a.rs": '#[path = "mod.rs"]\nmod again;'},
                     "files take each other in")
        both = {"src/burst_cpu/a.rs": "", "src/burst_cpu/b.rs": "use crate::burst_esp32::x;"}
        self.refused({**self.part("burst_cpu", '#[cfg_attr(unix, path = "b.rs")]\nmod a;'), **both}, "b.rs:1")
        self.allowed({**self.part("burst_cpu", "mod a; fn f() { m!(mod) }"), "src/burst_cpu/a.rs": ""})

    def test_part_compiled_elsewhere(self):
        files = {"src/burst_cpu/x.rs": ""}
        self.refused({"src/lib.rs": '#[path = "burst_cpu/mod.rs"]\nmod helper;'}, "compiled only as its own module")
        for lib in ('mod api { #[path = "../burst_cpu/x.rs"] mod y; }', 'include!("burst_cpu/x.rs");'):
            self.refused({**files, "src/lib.rs": lib}, "compiled only as its own module")
        theirs = {"src/feagi_genome/x.rs": "use super::super::burst_cpu::y;"}
        take = '#[path = "../feagi_genome/x.rs"]\nmod x;'
        self.refused({**theirs, **self.part("feagi_pns", take)}, "not burst_cpu", "code of feagi_pns", count=2)

if __name__ == "__main__":
    unittest.main()
