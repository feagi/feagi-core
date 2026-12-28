#!/usr/bin/env python3
"""Fails when a part of feagi-core names a part it may not. Usage: check_walls.py [repo root]

Exit 0: no findings. 1: findings. 2: the layout or a file can't be read.
What it can't resolve is a finding, never a pass.
"""
import os
import re
import sys
from collections import namedtuple
from pathlib import Path

LOW = "basis connectome_basis burst_basis"
UNBUILT = ["burst_wasm", "burst_wgpu", "burst_cuda"]
ENGINES = ["burst_cpu", "burst_esp32", *UNBUILT]
# What each part may name, from the old [dependencies]
ALLOWED = {
    "basis": "", "connectome_basis": "basis", "burst_basis": "basis connectome_basis", **dict.fromkeys(ENGINES, LOW),
    "connectome_burst": f"{LOW} {' '.join(ENGINES)}", "feagi_connectome": "connectome_basis connectome_burst",
    "feagi_io_units": "basis", "feagi_interop": "basis", "feagi_genome": "basis feagi_connectome feagi_io_units",
    "migrator_legacy_v7": "basis feagi_connectome feagi_genome feagi_io_units", "feagi_migrator": "migrator_legacy_v7",
    "feagi_agent_loop": "basis feagi_interop feagi_io_units", "feagi_pns": "basis feagi_interop feagi_genome",
}
ALLOWED["runtimes"] = " ".join(part for part in ALLOWED if part not in UNBUILT)
# What test code may name on top, from the old [dev-dependencies]
TEST_ALLOWED = {"feagi_connectome": "basis", "feagi_genome": "feagi_connectome",
                "feagi_migrator": "basis feagi_connectome feagi_genome", "burst_esp32": "basis burst_basis burst_cpu"}
# `include!` lines in src/ whose argument is not a plain string: (file, line) -> why it is safe. There are none today
ALLOWED_INCLUDES = {}
# Files of src/ that no declaration reaches today: path -> why. They are judged like compiled code, and counted
REFERENCE_ONLY = "agent burst_engine connectome cortical_area cortical_mapping evolution genome input insight monitoring " \
    "morphology network neuroplasticity outputs physiology plasticity region simulation snapshot system training visualization"
UNDECLARED = {
    **{f"src/feagi_interop/reference_endpoints/{name}.rs": "its `mod` line is commented out in reference_endpoints/mod.rs"
       for name in REFERENCE_ONLY.split()},
    "src/basis/ui_parameters.rs": "its `mod` line is commented out in basis/mod.rs",
    "src/basis/collections/generic_collections/combining_range_vector.rs": "its `mod` line is commented out beside it",
    "src/burst_esp32/esp_32/burst_engine.rs": "its `mod` line is inside a block comment in esp_32/mod.rs",
}
GPU = {"wgpu": "burst_wgpu", "cust": "burst_cuda", "cuda": "burst_cuda"}
MACRO_CRATES = ("crates/feagi-macro-components/", "crates/feagi-basis/feagi-basis-proc-common/")
# Old crate names a program outside src/ may not name
INNER = (set(ALLOWED) - {"basis", "runtimes"}) | {"feagi_basis", "feagi_basis_proc_common"}
# Names the crate root has for itself. `extern crate self as x` adds to them
ROOT_NAMES = {"feagi_basis", "feagi", "feagi_core"}
KEYWORDS = set("as async await break const continue crate dyn else enum extern false fn for if impl in let loop match "
               "mod move mut pub ref return self Self static struct super trait true type unsafe use where while "
               "abstract become box do final gen macro override priv try typeof unsized virtual yield".split())
PATH_WORDS = {"crate", "super", "self", "Self"}
BLOCK_WORDS = set("fn mod impl trait struct enum unsafe async extern match for loop while if macro_rules const".split())
# A path written inside a string of an attribute, such as `with = "crate::x::y"`
IN_STRING = re.compile(r"(?:::)?[A-Za-z_]\w*(?:\s*::\s*[A-Za-z_]\w*)+")

# ---------------------------------------------------------------------------------------------- tokens

# `<<` and `<=` are one token, so they never open generics. `>` is always alone, so `>>` closes two
LEXEME = re.compile(r"""
    (?P<space>[\s\u200e\u200f]+) | (?P<comment>//[^\n]*) | (?P<block>/\*)
  | (?P<raw_string>[bc]?r(?P<hashes>\#*)") | (?P<str>[bc]?"(?:\\.|[^"\\])*")
  | (?P<char>b?'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]*\}|.)|[^\\'\n])')
  | (?P<life>'(?:r\#)?[^\W\d]\w*) | (?P<raw>r\#[^\W\d]\w*) | (?P<name>[^\W\d]\w*) | (?P<num>\d\w*(?:\.\d\w*)?)
  | (?P<punct>::|->|=>|<<=|<<|<=|==|!=|&&|\|\||\.\.\.|\.\.=|\.\.|[-+*/%^!&|=<>@.,;:\#$?~{}()\[\]])
""", re.S | re.X)
BLOCK_MARK = re.compile(r"/\*|\*/")
PAIRS = {")": "(", "]": "[", "}": "{"}

class Unreadable(Exception):
    pass

def lex(source, name):
    """Splits Rust source into texts, kinds and lines, and matches the brackets"""
    texts, kinds, lines, close, stack = [], [], [], {}, []
    at, line = 0, 1
    while at < len(source):
        match = LEXEME.match(source, at)
        if not match:
            raise Unreadable(f"{name}:{line}: not readable as Rust from {source[at:at + 20]!r}")
        kind, end = match.lastgroup, match.end()
        if kind == "block":
            depth = 1
            while depth:
                mark = BLOCK_MARK.search(source, end)
                if not mark:
                    raise Unreadable(f"{name}:{line}: a block comment never ends")
                depth, end = depth + (1 if mark[0] == "/*" else -1), mark.end()
        elif kind == "raw_string":
            stop = source.find('"' + match["hashes"], end)
            if stop < 0:
                raise Unreadable(f"{name}:{line}: a raw string never ends")
            kind, end = "str", stop + 1 + len(match["hashes"])
        if kind not in ("space", "comment", "block"):
            text, i = source[at:end], len(texts)
            if kind == "punct" and text in PAIRS.values():
                stack.append(i)
            elif kind == "punct" and text in PAIRS:
                if not stack or texts[stack[-1]] != PAIRS[text]:
                    raise Unreadable(f"{name}:{line}: `{text}` closes nothing")
                close[stack.pop()] = i
            texts.append(text)
            kinds.append(kind)
            lines.append(line)
        line += source.count("\n", at, end)
        at = end
    if stack:
        raise Unreadable(f"{name}:{lines[stack[-1]]}: `{texts[stack[-1]]}` is never closed")
    return texts, kinds, lines, close

def literal(text):
    """The content of a plain or raw string literal. None for anything else, and for one with escapes"""
    found = re.fullmatch(r'r?(\#*)"(.*)"\1', text, re.S)
    return found[2] if found and (text.startswith("r") or "\\" not in found[2]) else None

# ---------------------------------------------------------------------------------------------- cfg

def split_commas(tokens):
    args, depth = [[]], 0
    for t in tokens:
        depth += (t == "(") - (t == ")")
        args.append([]) if t == "," and not depth else args[-1].append(t)
    return [arg for arg in args if arg]

def can_be(pred, wanted):
    """Whether a cfg predicate can come out as `wanted` in a build without `test`"""
    if pred == ["test"]:
        return not wanted
    if pred[:2] not in (["all", "("], ["any", "("], ["not", "("]):
        return True
    args = split_commas(pred[2:-1])
    if not args:
        return True
    if pred[0] == "not":
        return can_be(args[0], not wanted)
    return (all if (pred[0] == "all") == wanted else any)(can_be(arg, wanted) for arg in args)

def attribute_parts(body, when=()):
    """What an attribute says, `cfg_attr` opened: (conditions it needs, attribute)"""
    if body[:2] == ["cfg_attr", "("]:
        args = split_commas(body[2:-1])
        for inner in args[1:]:
            yield from attribute_parts(inner, (*when, args[0]))
    else:
        yield when, body

def only_in_tests(body):
    """Whether what carries this attribute is missing from every build without `test`"""
    if body == ["test"]:
        return True
    for when, attr in attribute_parts(body):
        # Under `cfg_attr(p, cfg(q))` the item stays when p is false or q is true
        if attr[:2] == ["cfg", "("] and not can_be(attr[2:-1], True) and not any(can_be(p, False) for p in when):
            return True
    return False

def has_macro_use(bodies):
    """Whether attributes, as (token, body), hold `macro_use`, also through `cfg_attr`"""
    return any(attr[:1] == ["macro_use"] for _, body in bodies for _, attr in attribute_parts(body))

# ---------------------------------------------------------------------------------------------- one file

Path_ = namedtuple("Path_", "segs alias glob at how")  # how: use, extern, path, visibility, attribute
Include = namedtuple("Include", "at macro value out_dir")

class Source:
    def __init__(self, path, root):
        self.path = path
        self.name = path.relative_to(root).as_posix()
        try:
            text = path.read_text(encoding="utf-8-sig")
        except UnicodeError as error:
            raise Unreadable(f"{self.name}:1: {error}") from None
        texts, kinds, lines, self.close = lex(text, self.name)
        self.n = len(texts)
        pad = [""] * 4
        self.t, self.k, self.line = texts + pad, kinds + pad, lines + [lines[-1] if lines else 1] * 4
        self.open = {end: start for start, end in self.close.items()}
        self.parent, stack = [None] * (self.n + 4), []
        for i in range(self.n):
            if i in self.open:
                stack.pop()
            self.parent[i] = stack[-1] if stack else None
            if i in self.close:
                stack.append(i)
        self.find_macros()
        self.find_attributes()
        self.find_modules()
        self.paths = list(self.find_paths())

    def is_ident(self, i):
        return self.k[i] in ("name", "raw")

    def word(self, i):
        """The name a token stands for, without `r#`"""
        return self.t[i].removeprefix("r#")

    def find_macros(self):
        """Marks what stands inside a macro call, and inside a `macro_rules!` body"""
        self.in_macro, self.in_rules = [False] * (self.n + 4), [False] * (self.n + 4)
        for start, end in self.close.items():
            rules = self.t[start - 3:start - 1] == ["macro_rules", "!"] if start >= 3 else False
            call = start >= 2 and self.t[start - 1] == "!" and self.is_ident(start - 2) and self.t[start - 2] not in KEYWORDS
            if rules or call:
                self.in_macro[start + 1:end] = [True] * (end - start - 1)
            if rules:
                self.in_rules[start + 1:end] = [True] * (end - start - 1)

    def find_attributes(self):
        """Attributes by the item they stand on, and the tokens that exist only in test builds"""
        self.test_only, self.attrs_at, self.hidden_from = [False] * (self.n + 4), {}, []
        self.inner_attrs = []  # `#![..]` as (group that holds it or None, token, (body token, body))
        done = 0
        for i in range(self.n):
            if i < done or self.t[i] != "#":
                continue
            inner = self.t[i + 1] == "!"
            at, bodies = i, []
            while self.t[at] == "#" and self.t[at + 1 + inner] == "[" and (self.t[at + 1] == "!") == inner:
                start = at + 1 + inner
                bodies.append((start + 1, self.t[start + 1:self.close[start]]))
                at = self.close[start] + 1
            if not bodies:
                continue
            done = at
            tests = not self.in_macro[i] and any(only_in_tests(body) for _, body in bodies)
            if inner:
                holder = self.parent[i]
                span = (0, self.n) if holder is None else (holder, self.close[holder] + 1)
                self.inner_attrs += [(holder, i, body) for body in bodies]
            else:
                self.attrs_at.setdefault(self.skip_visibility(at), []).extend(bodies)
                span = (i, self.item_end(at, i) + 1) if tests else (i, i)
            if tests:
                self.test_only[span[0]:span[1]] = [True] * (span[1] - span[0])

    def skip_visibility(self, i):
        if self.t[i] != "pub":
            return i
        return self.close[i + 1] + 1 if self.t[i + 1] == "(" else i + 1

    def type_position(self, holder):
        """Whether a group lists types, where every `<` opens generics"""
        if holder is None or self.t[holder] not in ("(", "{"):
            return False
        j = holder - 1
        while j >= 0:
            t = self.t[j]
            if t in (")", "]"):
                j = self.open[j] - 1
                continue
            if t in ("}", ";", "{", "(", "[", "=", "=>"):
                break
            if t in ("struct", "enum") or t == "union" and self.is_ident(j + 1):
                return True
            if t == "fn":
                return self.t[holder] == "("
            j -= 1
        outer = self.parent[holder]
        return outer is not None and self.t[outer] == "{" and self.type_position(outer)

    def item_end(self, start, hash_at):
        """The last token of what an attribute stands on. When in doubt it ends early: less counts as test code"""
        i = self.skip_visibility(start)
        holder = self.parent[hash_at]
        limit = self.n if holder is None else self.close[holder]
        if self.t[i] == "{":
            return self.close[i]
        listed = hash_at > 0 and self.t[hash_at - 1] in ("(", "[", ",", "<")
        word, follows = self.t[i], self.t[i + 1]
        if not listed:
            if word in ("use", "type", "static", "let") or word == "const" and follows not in ("fn", "unsafe", "async", "extern", "{"):
                while i < limit and self.t[i] != ";":
                    i = self.close.get(i, i) + 1
                return min(i, limit - 1)
            call = self.is_ident(i) and follows == "!" and self.t[i + 2] == "{"
            if word in BLOCK_WORDS or word == "union" and self.is_ident(i + 1) or call:
                while i < limit and self.t[i] not in (";", "{"):
                    i = self.close.get(i, i) + 1
                return min(self.close.get(i, i), limit - 1)
        # A field, variant, parameter, match arm or expression
        types, depth = self.type_position(holder), 0
        while i < limit:
            t = self.t[i]
            if i in self.close:
                if t == "{" and not depth and self.t[self.close[i] + 1] not in (",", ";", "=>", "="):
                    return self.close[i]
                i = self.close[i] + 1
                continue
            if t == "<" and (types or depth or self.t[i - 1] == "::"):
                depth += 1
            elif t == ">":
                if not depth:
                    return i - 1
                depth -= 1
            elif t in (",", ";") and not depth:
                return i
            i += 1
        return limit - 1

    def find_modules(self):
        """Inline modules as (open, close, name, keyword), file modules as (keyword, name), and the includes"""
        self.inline, self.declared, self.includes = [], [], []
        self.variable_mods, self.definitions = [], []  # `mod $n {`, and `macro_rules!` as (open, close, keyword, name)
        for i in range(self.n):
            if self.t[i] == "macro_rules" and self.t[i + 1] == "!":
                named = self.is_ident(i + 2)
                start = i + (3 if named else 4)
                if start in self.close:
                    self.definitions.append((start, self.close[start], i, self.word(i + 2) if named else None))
            elif self.t[i] == "mod" and self.t[i + 1] == "$" and self.t[i + 3] == "{":
                self.variable_mods.append((i + 3, self.close[i + 3]))
            if self.t[i] == "mod":
                if self.is_ident(i + 1) and self.t[i + 2] == "{":
                    self.inline.append((i + 2, self.close[i + 2], self.word(i + 1), i))
                elif self.is_ident(i + 1) and self.t[i + 2] == ";":
                    self.declared.append((i, self.word(i + 1)))
                elif self.t[i + 1] == "$" and self.t[i + 3] == ";":
                    self.declared.append((i, "$" + self.t[i + 2]))
            elif self.t[i] in ("include", "include_str", "include_bytes") and self.t[i + 1] == "!" and i + 2 in self.close:
                inside = range(i + 3, self.close[i + 2])
                values = [j for j in inside if self.t[j] != ","]
                value = literal(self.t[values[0]]) if len(values) == 1 and self.k[values[0]] == "str" else None
                out_dir = any("OUT_DIR" in self.t[j] for j in inside)
                self.includes.append(Include(i, self.t[i], value, out_dir))

    def around(self, i):
        """The inline modules that hold a token, outermost first"""
        return [m for m in self.inline if m[0] < i < m[1]]

    def module_at(self, base, i):
        return [*base, *(m[2] for m in self.around(i))]

    def use_tree(self, i, prefix, out):
        """Reads one use tree, and returns where it ends"""
        lead = self.t[i] == "::"
        segs, i = [*prefix, *["::"] * lead], i + lead
        while True:
            if self.t[i] == "$":
                if self.t[i + 1] != "crate":
                    out.append(Path_([*segs, "$"], None, False, i, "use"))
                    return i + 2
                i += 1
            if self.t[i] == "{":
                end, i = self.close[i], i + 1
                while i < end:
                    after = self.use_tree(i, segs, out)
                    i = max(after, i + 1)
                    i += self.t[i] == ","
                return end + 1
            if self.t[i] == "*":
                out.append(Path_(segs, None, True, i, "use"))
                return i + 1
            if not self.is_ident(i):
                return i + 1
            segs, at, i = [*segs, self.word(i)], i, i + 1
            if self.t[i] != "::":
                break
            i += 1
        alias = self.word(i + 1) if self.t[i] == "as" else None
        if len(segs) > 1 and segs[-1] == "self":
            segs.pop()
        out.append(Path_(segs, alias, False, at, "use"))
        return i + 2 if alias else i

    def path_from(self, i, lead):
        """The segments of a path that starts at token i, and where it ends"""
        segs = [*lead, self.word(i)]
        while self.t[i + 1] == "::" and (self.is_ident(i + 2) or self.t[i + 2] == "$"):
            i += 2
            if self.t[i] == "$":
                return [*segs, "$"], i + 1
            segs.append(self.word(i))
        return segs, i + 1

    def find_paths(self):
        i, t = 0, self.t
        while i < self.n:
            if t[i] == "use" and t[i + 1] != "<":
                out = []
                i = self.use_tree(i + 1, [], out)
                yield from out
                continue
            if t[i:i + 2] == ["extern", "crate"] and self.is_ident(i + 2):
                segs = ["crate"] if t[i + 2] == "self" else ["::", self.word(i + 2)]
                alias = self.word(i + 4) if t[i + 3] == "as" else None
                yield Path_(segs, alias, False, i, "extern")
                i += 5 if alias else 3
                continue
            if t[i] == "pub" and t[i + 1] == "(":
                end = self.close[i + 1]
                if t[i + 2] == "in":
                    out = []
                    self.use_tree(i + 3, [], out)
                    yield from (p._replace(how="visibility") for p in out)
                    i = end + 1
                    continue
                if end == i + 3 and t[i + 2] in ("crate", "super", "self"):
                    i = end + 1
                    continue
            if t[i] == "::" and self.is_ident(i + 1):
                segs, end = self.path_from(i + 1, ["::"])
                yield Path_(segs, None, False, i, "path")
                i = end
                continue
            variable = i > 0 and t[i - 1] == "$" and t[i] != "crate"
            if self.is_ident(i) and (t[i] not in KEYWORDS or t[i] in PATH_WORDS):
                segs, end = self.path_from(i, [])
                key = segs == ["crate"] and t[end] == "="  # the attribute key of `serde(crate = "..")`
                if not variable and not key:
                    yield Path_(segs, None, False, i, "path")
                i = end
                continue
            i += 1
        for bodies in self.attrs_at.values():
            yield from self.string_paths(bodies)
        for i in range(self.n):
            if t[i:i + 2] == ["#", "!"] and t[i + 2] == "[":
                yield from self.string_paths([(i + 3, t[i + 3:self.close[i + 2]])])

    def string_paths(self, bodies):
        for start, body in bodies:
            for k, key in enumerate(body[:-2]):
                if body[k + 1] == "=" and key not in ("doc", "note", "reason") and self.k[start + k + 2] == "str":
                    for found in IN_STRING.findall(literal(body[k + 2]) or ""):
                        segs = [seg.strip() for seg in found.split("::")]
                        yield Path_(segs if segs[0] else ["::", *segs[1:]], None, False, start + k, "attribute")

    def path_attributes(self, i):
        """The `path` attributes of the module at keyword i: (conditions, kind, value or None)"""
        for _, body in self.attrs_at.get(i, []):
            for when, attr in attribute_parts(body):
                if attr[:1] == ["path"]:
                    value = literal(attr[2]) if len(attr) == 3 and attr[1] == "=" else None
                    yield when, "cfg_attr" if body[0] == "cfg_attr" else "path", value

    def child_dirs(self, i, mod_rs):
        """Where `mod x;` and a `path` attribute at token i start looking"""
        base = self.path.parent
        folder = base if mod_rs else base / self.path.stem
        for _, _, name, keyword in self.around(i):
            given = [value for _, _, value in self.path_attributes(keyword) if value is not None]
            folder = base / given[0] if given else folder / name
            base = folder
        return folder, base

# ---------------------------------------------------------------------------------------------- the crate root

Decl = namedtuple("Decl", "kind name target test at public")  # target: path of a use, or scope of an inline module

class Scope:
    def __init__(self):
        self.names, self.globs, self.opaque, self.decls = {}, [], False, []

    def add(self, decl):
        self.decls.append(decl)
        if decl.name and decl.name != "_":
            self.names.setdefault(decl.name, []).append(decl)

def scope(f, start, end):
    """What a module of lib.rs declares"""
    out, i = Scope(), start
    while i < end:
        t = f.t[i]
        if i in f.close:
            i = f.close[i] + 1
            continue
        test, public = f.test_only[i], i > 0 and f.t[i - 1] == "pub"
        if t == "mod" and f.is_ident(i + 1):
            inner = scope(f, i + 3, f.close[i + 2]) if f.t[i + 2] == "{" else None
            out.add(Decl("mod", f.word(i + 1), inner, test, i, public))
        elif t == "use" and f.t[i + 1] != "<":
            found = []
            after = f.use_tree(i + 1, [], found)
            for p in found:
                if p.glob:
                    out.globs.append(Decl("glob", None, p.segs, test, i, public))
                    out.decls.append(out.globs[-1])
                else:
                    out.add(Decl("use", p.alias or p.segs[-1], p.segs, test, i, public))
            i = after
            continue
        elif t == "extern" and f.t[i + 1] == "crate":
            if f.t[i + 2] != "self":
                out.add(Decl("item", f.word(i + 4) if f.t[i + 3] == "as" else f.word(i + 2), None, test, i, public))
            i += 5 if f.t[i + 3] == "as" else 3
            continue
        elif (t in ("struct", "enum", "trait", "type", "static", "fn") or t == "union") and f.is_ident(i + 1):
            out.add(Decl("item", f.word(i + 1), None, test, i, public))
        elif t == "const" and f.is_ident(i + 1) and f.t[i + 1] != "fn":
            out.add(Decl("item", f.word(i + 1), None, test, i, public))
        elif t == "macro_rules" and f.t[i + 1] == "!":
            i += 3
            continue
        elif f.is_ident(i) and t not in KEYWORDS and f.t[i + 1] == "!":
            out.opaque = True  # a macro may declare any name
        i += 1
    return out

# ---------------------------------------------------------------------------------------------- the check

Edge = namedtuple("Edge", "f at module test kind value target name")

class Walls:
    def __init__(self, root):
        self.root, self.findings = root.resolve(), set()
        src = self.src = self.root / "src"
        bare = [d.name for d in src.iterdir() if d.is_dir() and not any(d.rglob("*.rs"))] if src.is_dir() else []
        if bare or not (src / "lib.rs").is_file() or not (src / "basis").exists():
            raise OSError(f"{root} needs src/lib.rs, src/basis and a Rust file in every part folder {bare}")
        self.parts = {p.stem for p in src.iterdir() if p.is_dir() or p.suffix == ".rs" and p.stem != "lib"}
        self.sources, self.instances, self.edges, self.walked = {}, {}, {}, set()
        self.scan()
        self.files = [self.source(path) for path in sorted(self.src_files)]
        self.lib = self.source(src / "lib.rs")
        self.scope = scope(self.lib, 0, self.lib.n)
        self.aliases = ROOT_NAMES | {p.alias for f in self.files for p in f.paths
                                     if p.how == "extern" and p.segs == ["crate"] and p.alias}
        self.find_owners()

    def source(self, path):
        if path not in self.sources:
            self.sources[path] = Source(path, self.root)
        return self.sources[path]

    def scan(self):
        """The .rs files under src/ and outside it. A link would hide which part a file belongs to"""
        self.src_files, self.program_files = [], []
        for folder, dirs, files in os.walk(self.root):
            here = Path(folder)
            inside = here == self.src or here.is_relative_to(self.src)
            if not inside:
                dirs[:] = [d for d in dirs if not d.startswith(".") and not (here == self.root and d == "target")]
            for name in [*dirs, *files]:
                path = here / name
                if path.is_symlink() and (path.is_dir() or name.endswith(".rs")):
                    raise OSError(f"{path.relative_to(self.root).as_posix()}:1: a link, so its part can't be told")
            for name in files:
                if not name.endswith(".rs"):
                    continue
                path = here / name
                if inside:
                    self.src_files.append(path)
                elif not path.relative_to(self.root).as_posix().startswith(MACRO_CRATES):
                    self.program_files.append(path)

    def add(self, f, i, part, named, rule):
        self.findings.add((f.name, f.line[i] if i >= 0 else 1, part, named, rule))

    def home(self, path):
        """The part a file under src/ lies in"""
        return Path(path.relative_to(self.src).parts[0]).stem

    def location(self, path):
        """The module path a file under src/ has by where it lies"""
        module = list(path.relative_to(self.src).with_suffix("").parts)
        return tuple(module[:-1] if module[-1] == "mod" else [] if module == ["lib"] else module)

    # ------------------------------------------------------------------ the graph of declarations

    def walk(self, path, module, mod_rs, test, chain=()):
        """Follows every declaration from a file, carrying the module path and whether only tests reach it"""
        key = (path, module, test, mod_rs)
        if key in self.walked:
            return
        self.walked.add(key)
        self.instances.setdefault(path, set()).add((module, test))
        f = self.source(path)
        chain = (*chain, path)
        for i, name in f.declared:
            here = tuple(f.module_at(module, i))
            if f.in_rules[i] or name.startswith("$"):
                self.add(f, i, here[0] if here else "lib", f"mod {name}", "a macro declares this module, so it can't be judged")
                continue
            folder, base = f.child_dirs(i, mod_rs)
            given = list(f.path_attributes(i))
            targets = []
            for when, kind, value in given:
                if value is None:
                    self.add(f, i, here[0] if here else "lib", f"mod {name}", "its path is not a plain string, so it can't be judged")
                else:
                    targets.append((base / value, not all(can_be(p, True) for p in when), kind, value))
            if all(when for when, _, _ in given):
                # Without a `path` that always holds, the usual file is taken too
                found = [p for p in (folder / f"{name}.rs", folder / name / "mod.rs") if p.is_file()]
                # It is taken when every conditional path has one condition that is false
                only_test = any(when and not any(can_be(p, False) for p in when) for when, _, _ in given)
                if len(found) > 1:
                    self.add(f, i, here[0] if here else "lib", f"mod {name}", "two files could be this module")
                targets += [(p, only_test, "mod", name) for p in found]
                if not found and not given:
                    targets.append((folder / f"{name}.rs", False, "mod", name))
            for target, only_test, kind, value in targets:
                target = target.resolve()
                reached = test or f.test_only[i] or only_test
                self.take(Edge(f, i, here, reached, kind, value, target, name), chain,
                          (*here, name), kind != "mod" or target.name == "mod.rs")
        for include in f.includes:
            i, macro, value = include.at, include.macro, include.value
            here = tuple(f.module_at(module, i))
            rust = value is not None and value.endswith(".rs")
            if macro == "include" and (not rust or f.in_rules[i]):
                if (f.name, f.line[i]) not in ALLOWED_INCLUDES:
                    self.add(f, i, here[0] if here else "lib", "include!",
                             "takes in code that can't be judged: only a plain string ending in .rs can be followed")
            elif rust:
                target = (path.parent / value).resolve()
                edge = Edge(f, i, here, test or f.test_only[i], macro, value, target, "")
                self.take(edge, chain, here if macro == "include" else None, True)

    def take(self, edge, chain, module, mod_rs):
        """Notes that a file is taken in, and walks it when its code is compiled there"""
        key = (edge.f.path, edge.at, edge.module, edge.target, edge.kind)
        if key not in self.edges or self.edges[key].test and not edge.test:
            self.edges[key] = edge
        compiled = edge.kind not in ("include_str", "include_bytes")
        if not (compiled and edge.target.is_file() and edge.target.is_relative_to(self.root)):
            return
        if edge.target == self.src / "lib.rs":
            return  # refused by name, and walking it would only repeat the crate
        if edge.target in chain:
            self.add(edge.f, edge.at, edge.module[0] if edge.module else "lib", f"{edge.kind} {edge.value}",
                     "files take each other in, so they can't be judged")
            return
        self.walk(edge.target, module, mod_rs, edge.test, chain)

    def walk_all(self):
        """From the crate root and from the benches. Tests and examples may not take from src/, which is refused"""
        self.walk(self.src / "lib.rs", (), True, False)
        for path in self.program_files:
            if path.is_relative_to(self.root / "benches"):
                f = self.source(path)
                for i, name in f.declared:
                    for _, _, value in f.path_attributes(i):
                        if name in ALLOWED and value == f"../src/{name}/mod.rs" and (self.src / name / "mod.rs").is_file():
                            self.walk(self.src / name / "mod.rs", (name,), True, False)
        orphans = sorted((p for p in self.src_files if p not in self.instances), key=lambda p: (len(p.parts), p.name != "mod.rs", p))
        self.listed = 0
        for path in orphans:
            if self.source(path).name in UNDECLARED:
                self.listed += 1
            else:
                self.add(self.source(path), -1, self.home(path), path.relative_to(self.src).as_posix(),
                         "no declaration reaches this file, so it isn't known how it is compiled")
        for path in set(self.src_files) - set(orphans):
            if self.source(path).name in UNDECLARED:
                self.add(self.source(path), -1, self.home(path), path.relative_to(self.src).as_posix(),
                         "a declaration reaches this file now, so take it off UNDECLARED")
        for path in orphans:
            if path not in self.instances:
                self.walk(path, self.location(path), path.name == "mod.rs", False)
        # An entry left behind would let a new file of that name pass without a word
        listed = [(name, 1, "UNDECLARED") for name in UNDECLARED]
        listed += [(name, line, "ALLOWED_INCLUDES") for name, line in ALLOWED_INCLUDES]
        for name, line, table in listed:
            if not (self.root / name).is_file():
                self.findings.add((name, line, table, name, "is listed and there is no such file, so take it off the list"))

    # ------------------------------------------------------------------ what a name at the root reaches

    def find_owners(self):
        """Which part has each exported macro, and which names are basis's"""
        self.macros = {}
        basis_names = {p.stem for p in (self.src / "basis").glob("*")} - {"mod"}
        for f in self.files:
            module = self.location(f.path)
            for i, bodies in f.attrs_at.items():
                exported = any(attr == ["macro_export"] or attr[:2] == ["macro_export", "("]
                               for _, body in bodies for _, attr in attribute_parts(body))
                if exported and f.t[i] == "macro_rules" and module:
                    self.macros.setdefault(f.word(i + 2), set()).add(module[0])
            if module == ("basis",):
                basis_names |= {f.word(i + 1) for i in range(f.n) if f.t[i] in ("mod", "struct", "enum", "trait")}
                basis_names |= {p.alias or p.segs[-1] for p in f.paths if p.how == "use" and not p.glob}
        self.basis_names = basis_names

    def known(self, name):
        return name in self.parts or name in ALLOWED

    def from_lib(self, segs, where):
        """A path written in lib.rs, as segments from the root. None when it leads outside the crate"""
        rooted = segs[:1] == ["::"]
        segs = segs[rooted:]
        if segs[:1] == ["crate"]:
            return segs[1:]
        if segs and segs[0] in self.aliases:
            return segs[1:]
        if rooted:
            return None
        if segs[:1] == ["self"]:
            segs = segs[1:]
        head = segs[0] if segs else ""
        return segs if head in where.names or head in self.scope.names or self.known(head) else None

    def reach(self, segs, legacy=False, seen=frozenset()):
        """What `crate::segs` reaches: (kind, name, only tests declare it) with kind part, api, testmod, built or root"""
        while segs and segs[0] in self.aliases:
            segs, legacy = segs[1:], True
        if not segs:
            return {("root", "", False)}
        head, root = segs[0], self.scope
        if head == "$":
            return {("built", "", False)}
        if head in root.names:
            found = set()
            for decl in root.names[head]:
                if decl.kind == "use":
                    target = self.from_lib(decl.target, root)
                    if target is None or id(decl) in seen:
                        found.add(("api", head, decl.test))
                        continue
                    for kind, name, test in self.reach([*target, *segs[1:]], legacy, seen | {id(decl)}):
                        found.add((kind, name, test or decl.test))
                elif decl.kind == "mod" and self.known(head):
                    found.add(("part", head, False))
                elif decl.kind == "mod" and decl.test:
                    found.add(("testmod", head, True))
                elif decl.kind == "mod" and decl.target and self.only_basis(decl.target):
                    found.add(("part", "basis", False))
                else:
                    found.add(("api", head, decl.test))
            return found
        if head in self.macros:
            return {("part", part, False) for part in self.macros[head]}
        if self.known(head):
            return {("part", head, False)}
        if root.globs:
            found = set()
            for glob in root.globs:
                target = self.from_lib(glob.target, root)
                if target is None or id(glob) in seen:
                    found.add(("api", head, glob.test))
                    continue
                found |= {(k, n, t or glob.test) for k, n, t in self.reach(target, legacy, seen | {id(glob)})}
            return found
        if not root.opaque and (legacy or head in self.basis_names):
            return {("part", "basis", False)}
        return {("api", head, False)}

    def only_basis(self, module):
        """A module of lib.rs that does nothing but hand out basis, for generated code"""
        if module.opaque or not module.decls:
            return False
        for decl in module.decls:
            if decl.kind == "mod":
                if not (decl.target and self.only_basis(decl.target)):
                    return False
            elif decl.kind in ("use", "glob"):
                target = self.from_lib(decl.target, module)
                if not target or {(k, n) for k, n, _ in self.reach(target)} != {("part", "basis")}:
                    return False
            else:
                return False
        return True

    def is_test_module(self, name):
        decls = [d for d in self.scope.names.get(name, []) if d.kind == "mod"]
        return bool(decls) and name not in ALLOWED and all(d.test for d in decls)

    # ------------------------------------------------------------------ the rules of the parts

    def judge(self, f, i, part, test, target, named):
        if part in ALLOWED:
            may = ALLOWED[part].split() + TEST_ALLOWED.get(part, "").split() * test
        else:
            may = ["basis"]
        if target != part and target not in may:
            if part in ALLOWED:
                rule = f"{'test ' * test}code of {part} may name only {', '.join(may) or 'no other part'}, not {target}"
            else:
                rule = f"a test module of the crate root serves every part's tests, so it may name only basis, not {target}"
            self.add(f, i, part, named, rule)

    def from_root(self, f, i, part, test, rest, p, named, legacy=False):
        """A path of a part that starts at the crate root"""
        if not rest and legacy and p.segs[-1] == "feagi_basis" and not p.alias and not p.glob and p.how != "path":
            rest = ["basis"]  # `use feagi_basis;` is the old crate
        reached = self.reach(rest, legacy)
        for kind, name, test_name in sorted(reached):
            if test_name and not test:
                self.add(f, i, part, named, "only test code may name what the crate root declares for tests")
            elif kind == "part":
                self.judge(f, i, part, test, name, named)
            elif kind == "root":
                if p.how == "visibility":
                    continue
                self.add(f, i, part, named, "a glob of the crate root brings in every part" if p.glob
                         else "another name for the crate root hides which part is named" if p.how != "path"
                         else "hands the crate root on, so what gets named can't be judged")
            elif kind == "built":
                self.add(f, i, part, named, "a macro builds this path, so it can't be judged")
            elif kind == "api" and part != "runtimes":
                self.add(f, i, part, named, "names the public API at the crate root, which reaches any part")

    def stays_inside(self, f, part, base, at, ups):
        """Whether `ups` times `super` in a `macro_rules!` body can't leave the part, wherever the macro is used"""
        holding = [d for d in f.definitions if d[0] < at < d[1]]
        if len(holding) != 1 or holding[0][3] is None:
            return False
        start, _, keyword, name = holding[0]
        exported = any(attr[:1] == ["macro_export"] for _, body in f.attrs_at.get(keyword, [])
                       for _, attr in attribute_parts(body))
        if exported or self.reexported(f, part, name) or self.macro_used(f, keyword):
            return False

        def in_a_call(opener):  # a macro called in the body may drop the `mod` around what it is given
            while opener is not None and opener > start:
                if f.t[opener - 1] == "!" and f.is_ident(opener - 2) and f.t[opener - 2] not in KEYWORDS:
                    return True
                opener = f.parent[opener]
            return False

        # Unexported, it is used where it is defined or further down, so the definition is the highest place
        opened = [m[0] for m in f.around(at)] + [a for a, b in f.variable_mods if a < at < b]
        return ups < len(base) + sum(not in_a_call(opener) for opener in opened)

    def reexported(self, f, part, name):
        """Whether a `use` of the part can hand a macro of this name to other modules"""
        files = [f] + [self.source(path) for path, found in self.instances.items()
                       if any(module[:1] == (part,) for module, _ in found)]
        return any(p.how == "use" and not p.glob and (p.segs[-1] == name or p.segs in (["$"], ["self", "$"]))
                   for other in files for p in other.paths)

    def macro_used(self, f, at, seen=frozenset()):
        """Whether `macro_use` can show a macro at this token above its own module"""
        if any(has_macro_use([body]) for holder, _, body in f.inner_attrs
               if holder is None or holder < at < f.close[holder]):
            return True
        if any(has_macro_use(f.attrs_at.get(m[3], [])) for m in f.around(at)):
            return True
        return any(has_macro_use(e.f.attrs_at.get(e.at, [])) or self.macro_used(e.f, e.at, seen | {f.path})
                   for e in list(self.edges.values())
                   if e.target == f.path and e.kind not in ("include_str", "include_bytes") and e.f.path not in seen)

    def check_part(self, f, part, base, test, span=None):
        """The paths of one file, compiled as the module `base` of `part`"""
        for p in f.paths:
            if span and not span[0] < p.at < span[1]:
                continue
            segs = p.segs
            named = "::".join(segs).removeprefix("::") + ("::*" if p.glob else "") + (f" as {p.alias}" if p.alias else "")
            rooted = segs[:1] == ["::"]
            segs = segs[rooted:]
            segs = segs[segs[:1] == ["self"]:]
            head = segs[0] if segs else ""
            here_test = test or f.test_only[p.at]
            if p.how == "use" and segs[-1:] == ["include"]:
                self.add(f, p.at, part, named, "an imported `include!` can't be followed")
            if head == "crate" or head in self.aliases:
                if p.how == "path" and len(segs) == 1 and head in self.aliases:
                    # Alone it is only a problem inside a macro call, which may build a path from it
                    if not f.in_macro[p.at]:
                        continue
                    rest = []
                else:
                    rest = segs[1:]
                self.from_root(f, p.at, part, here_test, rest, p, named, legacy=head == "feagi_basis")
            elif head == "super":
                ups = next((n for n, s in enumerate(segs) if s != "super"), len(segs))
                if f.in_rules[p.at]:
                    if not self.stays_inside(f, part, base, p.at, ups):
                        self.add(f, p.at, part, named, "`super` in a macro depends on where it is used, so it can't be judged")
                elif ups >= len(f.module_at(base, p.at)):
                    self.from_root(f, p.at, part, here_test, segs[ups:], p, named)
            elif rooted and head in ALLOWED:
                self.judge(f, p.at, part, here_test, head, named)

    def check_edge(self, e):
        """A file taken into a part is judged like the part it comes from"""
        part = e.module[0] if e.module else "lib"
        named = f"{e.kind} {e.value}"
        inside = e.target.is_relative_to(self.src)
        compiled = e.kind not in ("include_str", "include_bytes")
        if e.kind == "mod":
            named = f"mod {e.name}"
        if not e.target.is_file() and (compiled or not inside):
            if not compiled and not e.target.is_relative_to(self.root):
                return
            rule = "the file has to exist" if inside else "only test code takes a file from outside src/, and it has to exist"
            self.add(e.f, e.at, part, named, rule)
        elif compiled and not e.target.is_relative_to(self.root):
            self.add(e.f, e.at, part, named, "takes in code from outside the repository")
        if not e.target.is_file():
            return
        judged = part in ALLOWED or e.module and self.is_test_module(part)
        if not inside:
            if compiled and not e.test:
                self.add(e.f, e.at, part, named, "only test code takes a file from outside src/, and it has to exist")
            return
        top = self.home(e.target)
        if not judged:
            own = e.kind != "include" and e.name == top and e.target in (self.src / top / "mod.rs", self.src / f"{top}.rs")
            if compiled and top != "lib" and not own:
                self.add(e.f, e.at, part, named, "a part is compiled only as its own module")
        elif top == "lib" and compiled:
            self.add(e.f, e.at, part, named, "takes in the crate root, which brings in the public API and every part")
        elif top != "lib":
            self.from_root(e.f, e.at, part, e.test, [top], Path_([], None, False, e.at, "path"), named)

    def check_lib(self):
        f = self.lib
        for i in range(f.n):
            if f.t[i:i + 2] == ["macro_rules", "!"]:
                self.add(f, i, "lib", f"macro_rules! {f.t[i + 2]}", "a part could use this macro without naming anything")

        def whole_part(segs, where, seen=frozenset()):
            """The part a `use` hands out whole, following the names lib.rs gives"""
            if [s for s in segs if s not in ("::", "crate", "self")] == ["feagi_basis"]:
                return "feagi_basis"
            target = self.from_lib(segs, where)
            if not target:
                return None
            for decl in self.scope.names.get(target[0], []):
                if decl.kind == "use" and id(decl) not in seen:
                    found = whole_part([*decl.target, *target[1:]], self.scope, seen | {id(decl)})
                    if found:
                        return found
            return target[0] if len(target) == 1 and target[0] in ALLOWED else None

        def check(module, top):
            for decl in module.decls:
                attrs = [attr for _, body in f.attrs_at.get(decl.at, []) for _, attr in attribute_parts(body)]
                hidden = any(attr[:1] == ["doc"] and "hidden" in attr for attr in attrs)
                if decl.kind == "mod":
                    if top and decl.public and decl.name in ALLOWED and decl.name != "runtimes":
                        self.add(f, decl.at, "lib", f"pub mod {decl.name}", "a part is a private module")
                    if top and ["macro_use"] in attrs:
                        self.add(f, decl.at, "lib", f"#[macro_use] mod {decl.name}", "its macros could be used without naming it")
                    if hidden and decl.name in ALLOWED:
                        self.add(f, decl.at, "lib", f"#[doc(hidden)] {decl.name}", "a part is not handed out hidden")
                    if decl.target:
                        check(decl.target, False)
                elif decl.kind in ("use", "glob"):
                    part = whole_part(decl.target, module)
                    if part and hidden:
                        self.add(f, decl.at, "lib", f"#[doc(hidden)] {part}", "a part is not handed out hidden")
                    elif part and decl.public and part != "runtimes":
                        self.add(f, decl.at, "lib", f"pub use {part}", "a part is a private module")

        check(self.scope, True)
        for part in sorted(self.parts):
            for path in (self.src / part / "mod.rs", self.src / f"{part}.rs"):
                if path.is_file():
                    top = self.source(path)
                    for holder, i, body in top.inner_attrs:
                        if holder is None and has_macro_use([body]):
                            self.add(top, i, part, "#![macro_use]", "its macros could be used without naming it")
        for _, end, name, keyword in f.inline:
            if not f.around(keyword) and self.is_test_module(name):
                self.check_part(f, name, (), True, span=(keyword, end))

    # ------------------------------------------------------------------ GPU crates and programs

    def check_names(self, f, part, declared=None):
        paths = f.paths
        local = {p.alias or p.segs[-1] for p in paths if p.how in ("use", "visibility") and len(p.segs) > 1 and not p.glob}
        local |= {f.word(i + 1) for i in range(f.n) if f.t[i] == "mod"}
        for p in paths:
            segs = p.segs
            if not segs or p.how == "path" and len(segs) == 1:
                continue
            rooted = segs[0] == "::"
            head = segs[rooted] if len(segs) > rooted else ""
            if declared is not None and segs[0] == "crate" and set(segs[1:2]) & (ALLOWED.keys() - declared):
                self.add(f, p.at, part, "::".join(segs), "a bench names only the parts it declares")
            if head in GPU and part != GPU[head]:
                self.add(f, p.at, part, head, f"only {GPU[head]} may name the GPU crate {head}")
            if part == "program" and head in INNER and (rooted or head not in local):
                self.add(f, p.at, part, "::".join(segs).removeprefix("::"), "a program names only feagi::")

    def pulls(self, f):
        """Files a program takes in by `path` attributes and include macros: (token, kind, text or None, target)"""
        for keyword in f.attrs_at:
            for _, kind, value in f.path_attributes(keyword):
                # Inside an inline module the start depends on how the file was loaded, so both are taken
                for target in {(f.child_dirs(keyword, mod_rs)[1] / (value or "")).resolve() for mod_rs in (True, False)}:
                    yield keyword, kind, value, target
        for include in f.includes:
            if include.out_dir:
                continue
            value = include.value if include.value is not None and include.value.endswith(".rs") else None
            if include.macro == "include" or value:
                yield include.at, include.macro, value, (f.path.parent / (value or "")).resolve()

    def check_programs(self):
        """Every .rs outside src/; a bench may also compile parts into itself"""
        benches = self.root / "benches"
        files = {p: self.source(p) for p in self.program_files}
        parts, included = {}, {}
        for path, f in files.items():
            parts[path], bench = set(), path.is_relative_to(benches)
            included[path] = {(path.parent / f"{name}{end}").resolve() for _, name in f.declared for end in (".rs", "/mod.rs")}
            for i, kind, value, target in self.pulls(f):
                included[path].add(target)
                name = f.word(i + 1)
                if value is None:
                    self.add(f, i, "program", kind, "takes in code that can't be judged")
                elif bench and kind == "path" and f.t[i] == "mod" and name in ALLOWED \
                        and value == f"../src/{name}/mod.rs":
                    parts[path].add(name)
                elif kind in ("path", "cfg_attr", "include") and target.is_relative_to(self.src):
                    self.add(f, i, "program", f"{kind} {value}", "only a bench takes a part from src/, as its mod.rs")
        # A bench and the files it includes are one crate, so they share what any of them declares
        declared = {path: set() for path in files if path.is_relative_to(benches)}
        for root in declared:
            crate = [root]
            for path in crate:  # grows while it is read
                crate += [other for other in included[path] & declared.keys() if other not in crate]
            for path in crate:
                declared[path] |= set().union(*(parts[other] for other in crate))
        for path, f in files.items():
            self.check_names(f, "program", declared.get(path))

    # ------------------------------------------------------------------ all of it

    def check_file(self, path):
        """One file that is compiled into the crate, as every module it is"""
        f = self.source(path)
        found = self.instances.get(path, set())
        compiled_as = {module for module, _ in found}
        if path.is_relative_to(self.src):
            home = "lib" if path == self.src / "lib.rs" else self.home(path)
            own = {module for module in compiled_as if module[:1] == (home,)}
            # Test code only when no normal build reaches it, and its own part declares it
            test = bool(own) and all(test for _, test in found)
            self.check_names(f, home)
            if home in ALLOWED:
                for module in own or {self.location(path)}:
                    self.check_part(f, home, module, test)
            else:
                own = set()  # no row, so it is judged only as what compiles it
        else:
            own = set()
        for module, test in found:
            if module and module not in own and (module[0] in ALLOWED or self.is_test_module(module[0])):
                self.check_names(f, module[0])
                self.check_part(f, module[0], module, test)

    def run(self):
        for part in self.parts ^ ALLOWED.keys():
            rule = "a part folder needs a row in the table" if part in self.parts else "a table row needs its folder"
            self.findings.add((f"src/{part}", 1, part, part, rule))
        self.walk_all()
        for path in sorted(set(self.src_files) | set(self.instances)):
            self.check_file(path)
        for edge in self.edges.values():
            self.check_edge(edge)
        self.check_lib()
        self.check_programs()
        return sorted(self.findings)

def main(argv):
    try:
        walls = Walls(Path(argv[1] if len(argv) > 1 else Path(__file__).resolve().parent.parent))
        findings = walls.run()
    except (OSError, Unreadable, RecursionError) as error:
        print(f"check_walls: can't read the layout: {error}", file=sys.stderr)
        return 2
    for path, line, part, named, rule in findings:
        print(f"{path}:{line}: {part} names `{named}`: {rule}")
    if walls.listed:
        print(f"check_walls: {walls.listed} files are reached by no declaration and listed in UNDECLARED")
    print(f"check_walls: {len(walls.files)} files under src/, {len(findings)} findings")
    return 1 if findings else 0

if __name__ == "__main__":
    sys.exit(main(sys.argv))
