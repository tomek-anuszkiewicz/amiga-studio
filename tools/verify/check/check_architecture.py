"""Repository architecture checks; source inspection requires no Rust build."""
from dataclasses import dataclass
import json
from pathlib import Path
import re
import subprocess
import sys
import tomllib
import unittest
from urllib.parse import unquote


REPO_ROOT = Path(__file__).resolve().parents[3]

# Preserve the reviewed exceptions; pruning requires explicit user approval.
LINE_COUNT_EXCEPTIONS = (
    "dispatch_table.rs", "move_w.rs", "move_b.rs", "move_l.rs", "add.rs",
    "sub.rs", "and.rs", "or.rs",
)
CORE_EMULATION_CRATES = (
    "cpu", "physical_memory", "memory_bus", "config", "rtc", "disassembler",
    "debugger", "agnus", "frame_builder", "denise", "floppy", "paula",
    "keyboard", "game_ports", "cia", "machine_loop",
)
MAX_AGENTS_MD_BYTES = 24_576
REQUIRED_MULTI_MODULE_TESTS = {
    "disassembler": ("test_align.rs", "test_alu.rs", "test_branch.rs", "test_data.rs", "test_ea.rs"),
    "config": ("test_config.rs", "test_mutation.rs"),
    "physical_memory": ("test_address_bus.rs", "test_map.rs", "test_physical_memory_bus_and_overlay.rs", "test_presets.rs"),
}

# These FPS files live outside crates/ but keep their previous checker roles.
MIXED_LOAD_FPS_EXAMPLE_PATHS = {
    "mixed_load_fps": "tests/fps/mixed_load_fps/benchmark/native/mixed_load_fps.rs",
    "mixed_load_fps_wasm": "tests/fps/mixed_load_fps/benchmark/browser/mixed_load_fps_wasm.rs",
}
FLOPPY_FPS_EXAMPLE_PATHS = {
    "floppy_fps": "tests/fps/floppy_fps/benchmark/native/windowless.rs",
    "floppy_fps_wasm": "tests/fps/floppy_fps/benchmark/browser/floppy_fps_wasm.rs",
}
GUI_FPS_SOURCE_PATHS = (
    "tests/fps/runners/gui/session.rs",
    "tests/fps/runners/gui/browser.rs",
    "tests/fps/runners/gui/focus.rs",
    "tests/fps/runners/gui/progress.rs",
    "tests/fps/runners/gui/protocol.rs",
    "tests/fps/mixed_load_fps/window.rs",
    "tests/fps/floppy_fps/window.rs",
)
FPS_TEST_PATHS = {
    ("gui", "test_game_fps"): "tests/fps/runners/gui/tests/test_game_fps.rs",
    ("machine_loop", "test_mixed_load_fps_loader"): "tests/fps/mixed_load_fps/tests/test_mixed_load_fps_loader.rs",
    ("machine_loop", "test_sample"): "tests/fps/floppy_fps/tests/test_sample.rs",
}
FPS_TEST_MODULE_PATHS = (
    "tests/fps/runners/gui/tests/test_focus.rs",
    "tests/fps/runners/gui/tests/test_progress.rs",
    "tests/fps/runners/gui/tests/test_window.rs",
)

# Direct workspace dependencies only; omitted kinds allow no dependencies.
# Keep new permissions explicit rather than deriving them from the manifests.
APPROVED_CRATE_DEPENDENCIES = {
    "agnus": {"normal": {"config"}},
    "blep_generator": {},
    "cia": {"normal": {"config"}},
    "config": {},
    "cpu": {"normal": {"physical_memory", "config"}},
    "debugger": {
        "normal": {"config", "cpu", "disassembler", "machine_loop", "physical_memory", "save_state"},
    },
    "denise": {"normal": {"config", "frame_builder"}},
    "disassembler": {},
    "exchange": {"normal": {"config", "cpu", "debugger", "keyboard", "machine_loop",
                            "physical_memory", "rtc", "save_state"}},
    "floppy": {"normal": {"config"}},
    "floppy_image": {"normal": {"config"}, "dev": {"machine_loop"}},
    "frame_builder": {"normal": {"config"}},
    "game_ports": {"normal": {"config"}},
    "gui": {"normal": {"exchange", "floppy_image"}, "dev": {"exchange"}},
    "keyboard": {},
    "machine_loop": {"normal": {
        "agnus", "cia", "config", "cpu", "denise", "floppy", "game_ports",
        "keyboard", "memory_bus", "paula", "physical_memory", "rtc",
    }, "dev": {"floppy_image"}},
    "memory_bus": {"normal": {"agnus", "cia", "config", "denise", "paula", "physical_memory", "rtc"}},
    "paula": {"normal": {"config"}},
    "physical_memory": {"normal": {"config", "rtc"}},
    "rtc": {"normal": {"config"}},
    "save_state": {"normal": {"machine_loop"}, "dev": {"config"}},
    "cpu_tests": {"dev": {
        "agnus", "cia", "cpu", "denise", "disassembler", "memory_bus", "paula", "physical_memory", "rtc",
    }},
}


RUST_NAME = r"(?:r#)?[^\W\d]\w*"
RUST_TOKEN = re.compile(
    rf'(?P<comment>//[^\n]*|/\*)'
    rf'|(?:br|cr|r)(?P<hashes>\#*)".*?"(?P=hashes)'
    rf'|(?:b|c)?"(?:\\.|[^"\\])*"'
    rf"""|b?'(?:\\(?:u\{{[0-9a-fA-F_]+\}}|x[0-9a-fA-F]{{2}}|.)|[^'\\\n])'"""
    rf"|{RUST_NAME}|[^\s]",
    re.DOTALL,
)
RUST_COMMENT_DELIMITER = re.compile(r"/\*|\*/")
RUST_ESCAPE = re.compile(r"\\(?:x([0-9a-fA-F]{2})|u\{([0-9a-fA-F_]+)\}|(\n\s*)|(.))")
RUST_ESCAPES = {"n": "\n", "r": "\r", "t": "\t", "0": "\0", "\\": "\\", '"': '"', "'": "'"}


@dataclass
class RustModule:
    name: str
    line: int
    path_literal: str | None
    conditional_path: bool
    body: list["RustModule"] | None


def source_files(directory):
    return sorted(path for path in directory.rglob("*.rs") if path.is_file() and path.suffix == ".rs")


def read_lines(path):
    # Rust str::lines splits on LF, strips CRLF, and omits the final empty line.
    with path.open(encoding="utf-8", newline="") as source:
        text = source.read()
    lines = text.split("\n")
    terminated = len(lines) - 1
    if lines[-1] == "":
        lines.pop()
    return [line.removesuffix("\r") if index < terminated else line for index, line in enumerate(lines)]


def rust_tokens(source):
    tokens = []
    ends = {}
    opened = []
    closers = {")": "(", "]": "[", "}": "{"}
    line = 1
    offset = 0
    while match := RUST_TOKEN.search(source, offset):
        line += source.count("\n", offset, match.start())
        offset = match.end()
        token = match[0]
        if token == "/*":
            depth = 1
            for delimiter in RUST_COMMENT_DELIMITER.finditer(source, offset):
                depth += 1 if delimiter[0] == "/*" else -1
                if not depth:
                    offset = delimiter.end()
                    break
            else:
                offset = len(source)
        if not match["comment"]:
            index = len(tokens)
            if token in ("(", "[", "{"):
                opened.append(index)
            elif token in closers and opened and tokens[opened[-1]][0] == closers[token]:
                ends[opened.pop()] = index
            tokens.append((token, line))
        line += source.count("\n", match.start(), offset)
    return tokens, ends


def rust_path_value(literal):
    if literal.startswith("r"):
        return literal[literal.index('"') + 1:literal.rindex('"')]

    def unescape(match):
        hexadecimal, unicode, continuation, escape = match.groups()
        if hexadecimal or unicode:
            return chr(int((hexadecimal or unicode).replace("_", ""), 16))
        return "" if continuation else RUST_ESCAPES[escape]

    try:
        return RUST_ESCAPE.sub(unescape, literal[1:-1])
    except (KeyError, ValueError):
        return None


def conditional_rust_path(tokens, ends, arguments):
    # The first cfg_attr argument is a predicate. Inspect the attributes that follow it.
    stop = ends[arguments]
    index = arguments + 1
    while index < stop:
        if tokens[index][0] == "," and index + 1 < stop:
            name = tokens[index + 1][0]
            if name == "path":
                return True
            if name == "cfg_attr" and index + 2 in ends:
                if conditional_rust_path(tokens, ends, index + 2):
                    return True
        index = ends.get(index, index) + 1
    return False


def rust_modules(source):
    tokens, ends = rust_tokens(source)

    def scope(index, stop):
        modules = []
        literal = None
        conditional = False
        while index < stop:
            token, line = tokens[index]
            following = tokens[index + 1][0] if index + 1 < stop else ""
            if token == "#" and following == "[" and index + 1 in ends:
                end = ends[index + 1]
                attribute = [part for part, _ in tokens[index + 2:end]]
                if len(attribute) == 3 and attribute[:2] == ["path", "="]:
                    value = attribute[2]
                    if value.startswith('"') or (value.startswith(('r"', "r#")) and '"' in value):
                        literal = value
                elif attribute[:2] == ["cfg_attr", "("] and index + 3 in ends:
                    conditional |= conditional_rust_path(tokens, ends, index + 3)
                index = end + 1
                continue
            if token == "pub":
                index = ends.get(index + 1, index) + 1 if following == "(" else index + 1
                continue
            if token == "#" and following == "!":
                index = ends.get(index + 2, index)
            elif token == "mod" and re.fullmatch(RUST_NAME, following) and index + 2 < stop:
                end = index + 2
                if tokens[end][0] == ";":
                    modules.append(RustModule(following.removeprefix("r#"), line, literal, conditional, None))
                    index = end
                elif tokens[end][0] == "{" and end in ends:
                    body = scope(end + 1, ends[end])
                    modules.append(RustModule(following.removeprefix("r#"), line, literal, conditional, body))
                    index = ends[end]
            elif token == "!" and index > 0 and re.fullmatch(RUST_NAME, tokens[index - 1][0]):
                # Macro token trees can contain text that looks like a module item.
                opening = index + 2 if tokens[index - 1][0] == "macro_rules" else index + 1
                index = ends.get(opening, index)
            elif index in ends:
                modules.extend(scope(index + 1, ends[index]))
                index = ends[index]
            index += 1
            literal = None
            conditional = False
        return modules

    return scope(0, len(tokens))


def rust_module_path_violations(root, files, targets):
    sources = {}
    violations = set()
    seen = set()

    def file_modules(path):
        if path not in sources:
            source = path.read_text(encoding="utf-8")
            sources[path] = rust_modules(source) if re.search(r"\bmod\b", source) else []
        return sources[path]

    def visit(path, modules, ancestors, path_base, module_dir, stack):
        for item in modules:
            value = rust_path_value(item.path_literal) if item.path_literal is not None else None
            names = (*ancestors, item.name)
            if item.body is not None:
                base = module_dir / item.name if value is None else path_base / value
                visit(path, item.body, names, base, base, () if item.conditional_path else stack)
                continue
            if item.conditional_path:
                continue
            if value is not None:
                target = Path(value)
                if path in files and target.name.endswith(".rs") and target.name != "mod.rs":
                    stem = target.name.removesuffix(".rs")
                    shortened = [stem[len(name) + 1:] for name in reversed(ancestors)
                                 if stem.startswith(name + "_") and stem != name + "_"]
                    if item.name != stem and item.name not in shortened:
                        expected = shortened[0] if shortened else stem
                        violations.add(
                            f"{path.relative_to(root).as_posix()}:{item.line}: "
                            f"{item.path_literal} declares '{item.name}', expected '{expected}'"
                        )
                candidates = (path_base / target,)
            else:
                candidates = (module_dir / (item.name + ".rs"), module_dir / item.name / "mod.rs")
            if stack:
                existing = [candidate.resolve() for candidate in candidates if candidate.is_file()]
                if len(existing) == 1 and existing[0].is_relative_to(root):
                    child = existing[0]
                    # Rust gives files loaded with #[path] the same directory rules as mod.rs.
                    directory = child.parent
                    if value is None and child.name != "mod.rs":
                        directory = child.with_suffix("")
                    visit_file(child, names, directory, stack)

    def visit_file(path, ancestors, module_dir, stack):
        key = (path, ancestors, module_dir)
        if path in stack or key in seen:
            return
        seen.add(key)
        visit(path, file_modules(path), ancestors, path.parent, module_dir, (*stack, path))

    for target in targets:
        path = Path(target["src_path"]).resolve()
        if path.is_relative_to(root) and path.is_file():
            visit_file(path, (target["name"].replace("-", "_"),), path.parent, ())
    # Inspect unreferenced files too. Only their explicit inline nesting is known.
    for path in files.difference(sources):
        visit(path, file_modules(path), (), path.parent, path.parent, ())
    return sorted(violations)


class ArchitectureChecks(unittest.TestCase):
    def setUp(self):
        self.root = REPO_ROOT

    def relative(self, path):
        return path.relative_to(self.root).as_posix()

    def production_files(self):
        return ([path for path in source_files(self.root / "crates") if "src" in path.parts]
                + [self.root / path for path in GUI_FPS_SOURCE_PATHS if (self.root / path).is_file()])

    def external_test_files(self, crate):
        files = sorted(path for path in (crate / "tests").glob("*.rs") if path.is_file())
        for (owner, _), relative in FPS_TEST_PATHS.items():
            if owner != crate.name:
                continue
            path = self.root / relative
            if path.is_file():
                files.append(path)
        return files

    def fps_rust_files(self):
        paths = (
            *MIXED_LOAD_FPS_EXAMPLE_PATHS.values(),
            *GUI_FPS_SOURCE_PATHS,
            *FPS_TEST_PATHS.values(),
            *FPS_TEST_MODULE_PATHS,
        )
        return [self.root / path for path in paths if (self.root / path).is_file()]

    def checked_rust_files(self):
        return source_files(self.root / "crates") + self.fps_rust_files()

    def crates(self):
        return sorted(path for path in (self.root / "crates").iterdir()
                      if path.is_dir() and (path / "Cargo.toml").exists())

    def no_violations(self, violations, description):
        self.assertFalse(violations, description + "\n" + "\n".join(violations))

    def cargo_metadata(self):
        result = subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--no-deps", "--offline", "--locked"],
            cwd=self.root, capture_output=True, text=True, encoding="utf-8",
        )
        self.assertEqual(result.returncode, 0, "Cargo metadata failed:\n" + result.stderr)
        return json.loads(result.stdout)

    def test_workspace_crate_dependencies_follow_approved_rules(self):
        metadata = self.cargo_metadata()
        members = {
            package["name"]: package for package in metadata["packages"]
            if package["id"] in metadata["workspace_members"]
        }
        violations = []
        for name, package in sorted(members.items()):
            if name not in APPROVED_CRATE_DEPENDENCIES:
                violations.append(f"{name}: No approved dependency rules for this workspace crate")
                continue
            rules = APPROVED_CRATE_DEPENDENCIES[name]
            for dependency in package["dependencies"]:
                peer = dependency["name"]  # Cargo resolves inheritance and keeps the original package name for aliases.
                if peer not in members:
                    continue
                kind = dependency["kind"] or "normal"
                if peer not in rules.get(kind, set()):
                    target = dependency["target"] or "all targets"
                    violations.append(f"{name} -> {peer} ({kind}, {target}): Dependency is not approved")
        self.no_violations(
            violations, "Architecture Rule Violation: Update APPROVED_CRATE_DEPENDENCIES "
            "only for an explicitly approved architecture change.",
        )

    def test_exchange_runtime_module_boundaries(self):
        exchange = self.root / "crates/exchange/src"
        forbidden = {
            "host": {"worker", "host_runtime", "machine_loop", "save_state"},
            "shared": {"host", "host_runtime", "worker", "save_state"},
            "worker": {"host", "host_media"},
        }
        live_state = {"A500Machine", "A500State", "CpuState"}
        violations = []
        for part, peers in forbidden.items():
            directory = exchange / part
            self.assertTrue(directory.is_dir(), f"Missing Exchange runtime module {part}")
            for path in source_files(directory):
                tokens, _ = rust_tokens(path.read_text(encoding="utf-8"))
                in_use = False
                for index, (name, line) in enumerate(tokens):
                    name = name.removeprefix("r#")
                    if name == "use":
                        in_use = True
                    elif name == ";":
                        in_use = False
                    previous = [token for token, _ in tokens[max(index - 2, 0):index]]
                    following = [token for token, _ in tokens[index + 1:index + 3]]
                    qualified = previous == [":", ":"] or following == [":", ":"]
                    forbidden_path = name in peers and (in_use or qualified)
                    forbidden_type = part == "shared" and name in live_state
                    if forbidden_path or forbidden_type:
                        violations.append(f"{self.relative(path)}:{line}: {part} references {name}")
        self.no_violations(violations, "Exchange runtime module boundary violation")

    def test_file_size_limits(self):
        violations = []
        for path in self.production_files():
            if path.name not in LINE_COUNT_EXCEPTIONS:
                count = len(read_lines(path))
                if count > 800:
                    violations.append(f"{self.relative(path)} ({count} lines > 800 line limit)")
        self.no_violations(violations, "Architecture Rule Violation: Rust source file size limit")

    def test_no_stale_line_count_exceptions(self):
        violations = []
        files = self.production_files()
        for name in LINE_COUNT_EXCEPTIONS:
            matching = [path for path in files if path.name == name]
            if not matching:
                violations.append(f"Exception '{name}' matches no production file")
            for path in matching:
                count = len(read_lines(path))
                if count <= 800:
                    violations.append(f"{self.relative(path)} ({count} lines <= 800 limit; exception is stale)")
        self.no_violations(violations, "Architecture Rule Violation: Stale or missing LINE_COUNT_EXCEPTIONS. "
                           "Notify the user for explicit approval before removing any entry.")

    def test_zero_runtime_panics_or_unwraps(self):
        violations = []
        for crate in CORE_EMULATION_CRATES:
            for path in source_files(self.root / "crates" / crate / "src"):
                in_block_comment = False
                for number, line in enumerate(read_lines(path), 1):
                    trimmed = line.strip()
                    if in_block_comment:
                        if "*/" in trimmed:
                            in_block_comment = False
                            rest = trimmed.split("*/", 1)[1]
                            if ".unwrap()" in rest or ".expect(" in rest:
                                violations.append(f"{self.relative(path)}:{number} -> {trimmed}")
                        continue
                    if trimmed.startswith("/*"):
                        in_block_comment = "*/" not in trimmed
                        continue
                    if trimmed.startswith("//"):
                        continue
                    code = trimmed.split("//", 1)[0]
                    if ".unwrap()" in code or ".expect(" in code:
                        violations.append(f"{self.relative(path)}:{number} -> {trimmed}")
        self.no_violations(violations, "Architecture Rule Violation: .unwrap() or .expect() in core emulation")

    def test_no_external_hardcoded_paths(self):
        violations = []
        patterns = ("C:\\Users\\", "C:/Users/", "/home/", "Google Drive")
        for path in self.checked_rust_files():
            for number, line in enumerate(read_lines(path), 1):
                for pattern in patterns:
                    if pattern in line:
                        violations.append(f"{self.relative(path)}:{number} contains forbidden external path pattern '{pattern}'")
        self.no_violations(violations, "Path Privacy Violation: Hardcoded external paths")

    def test_zero_user_defined_macros(self):
        violations = []
        for path in self.checked_rust_files():
            for number, line in enumerate(read_lines(path), 1):
                trimmed = line.strip()
                if not trimmed.startswith("//") and "macro_rules!" in trimmed:
                    violations.append(f"{self.relative(path)}:{number} -> {trimmed}")
        self.no_violations(violations, "Architecture Rule Violation: Custom macros are forbidden")

    def test_zero_const_generic_handlers(self):
        violations = []
        for path in source_files(self.root / "crates/cpu/src"):
            for number, line in enumerate(read_lines(path), 1):
                trimmed = line.strip()
                if not trimmed.startswith("//") and "<const " in trimmed:
                    violations.append(f"{self.relative(path)}:{number} -> {trimmed}")
        self.no_violations(violations, "Architecture Rule Violation: Const-generic handlers in CPU core")

    def test_inlining_guidelines_compliance(self):
        for path in source_files(self.root / "crates/cpu/src"):
            lines = read_lines(path)
            for index, line in enumerate(lines):
                trimmed = line.strip()
                if trimmed.startswith(("pub fn trigger_", "fn trigger_")):
                    self.assertTrue(any("#[inline(never)]" in previous for previous in lines[max(0, index - 2):index]),
                                    f"Inlining Guideline Violation: {self.relative(path)}:{index + 1} -> {trimmed} requires #[inline(never)]")
        setters = ("pub fn set_ccr_xnzvc", "pub fn set_ccr_nzvc", "pub fn set_ccr_nz_clear_vc",
                   "pub fn set_ccr_z_only", "pub fn set_ccr_v_clear_c")
        lines = read_lines(self.root / "crates/cpu/src/state.rs")
        for setter in setters:
            matching = [index for index, line in enumerate(lines) if setter in line]
            self.assertTrue(matching, f"Could not find CCR setter '{setter}' in state.rs")
            for index in matching:
                self.assertTrue(any("#[inline(always)]" in previous for previous in lines[max(0, index - 2):index]),
                                f"Inlining Guideline Violation: CCR setter '{setter}' requires #[inline(always)]")
        prefixes = tuple("pub fn " + name + "_" for name in (
            "add", "sub", "and", "or", "eor", "cmp", "asr", "asl", "lsr", "lsl",
            "ror", "rol", "roxr", "roxl", "neg", "negx", "not", "tst", "abcd", "sbcd",
            "nbcd", "bchg", "bclr", "bset", "btst"))
        for path in source_files(self.root / "crates/cpu/src/instructions"):
            lines = read_lines(path)
            for index, line in enumerate(lines):
                trimmed = line.strip()
                if trimmed.startswith(prefixes):
                    self.assertTrue(any("#[inline(always)]" in previous for previous in lines[max(0, index - 2):index]),
                                    f"Inlining Guideline Violation: {self.relative(path)}:{index + 1} -> {trimmed} requires #[inline(always)]")

    def test_flat_instruction_hierarchy_and_zero_subdirectories(self):
        directory = self.root / "crates/cpu/src/instructions"
        self.assertTrue(directory.exists(), "CPU instructions directory does not exist")
        subdirectories = [self.relative(path) for path in sorted(directory.rglob("*")) if path.is_dir()]
        self.no_violations(subdirectories, "Architecture Rule Violation: Instruction subdirectories are forbidden")
        legacy = ("mul.rs", "div.rs", "link_unlk.rs", "bcd.rs", "privileged.rs", "bits.rs", "shifts.rs", "system.rs")
        self.no_violations([name for name in legacy if (directory / name).exists()],
                           "Architecture Rule Violation: Legacy bundled instruction files")
        self.no_violations([self.relative(path) for path in sorted(directory.iterdir())
                            if path.is_file() and path.suffix != ".rs"],
                           "Architecture Rule Violation: Non-Rust instruction files")

    def test_idle_microstep_naming_and_prohibition_of_anonymous_idle_structs(self):
        aliases = ("READ_WORD_FINISH", "READ_BYTE_FINISH", "PREFETCH_NEXT_RETIRE", "REFILL_FIRST_FINISH",
                   "REFILL_SECOND_FINISH", "READ_TARGET_OPCODE_FINISH", "READ_VECTOR_HIGH_FINISH", "ALU_INTERNAL_2CLK")
        violations = []
        for path in source_files(self.root / "crates/cpu/src/instructions"):
            lines = read_lines(path)
            for number, line in enumerate(lines, 1):
                if not line.strip().startswith("//"):
                    for alias in aliases:
                        if alias in line.strip():
                            violations.append(f"{self.relative(path)}:{number} -> Uses legacy alias '{alias}'. Use common::BUS_READ_IDLE or common::ALU_IDLE.")
            for index, line in enumerate(lines):
                if "MicroStep {" in line:
                    block = " ".join(lines[index:index + 6])
                    if "bus_fn: None" in block and "alu_fn: None" in block:
                        hint = "standardized idle constant from common"
                        for clocks, name in ((2, "ALU_IDLE"), (4, "ALU_IDLE_4CLK"), (8, "ALU_IDLE_8CLK"), (128, "ALU_IDLE_128CLK")):
                            if f"base_clocks: {clocks}" in block:
                                hint = "common::" + name
                                break
                        violations.append(f"{self.relative(path)}:{index + 1} -> Anonymous idle MicroStep struct. Replace with '{hint}'.")
        self.no_violations(violations, "Architecture Rule Violation: Non-standard or anonymous idle micro-step usage")

    def test_rule_files_size_limit_and_truncation_safety(self):
        agents = self.root / "AGENTS.md"
        if agents.exists():
            size = agents.stat().st_size
            self.assertLessEqual(
                size, MAX_AGENTS_MD_BYTES,
                f"Architecture Rule Violation: AGENTS.md is {size} bytes "
                f"(exceeds {MAX_AGENTS_MD_BYTES} byte ceiling)",
            )

    def test_obsidian_design_docs_links_integrity(self):
        directory = self.root / "Obsidian/Amiga/Design"
        self.assertTrue(directory.is_dir(), "Obsidian design directory does not exist")
        files = sorted(path for path in directory.rglob("*.md") if path.suffix == ".md")
        self.assertGreaterEqual(len(files), 25, f"Expected at least 25 design documents, found {len(files)}")
        violations = []
        count = 0
        for path in files:
            remaining = path.read_text(encoding="utf-8")
            while "](" in remaining:
                after = remaining.split("](", 1)[1]
                if ")" not in after:
                    break
                link, remaining = after.split(")", 1)
                link = link.strip()
                if link.startswith(("http://", "https://", "mailto:")):
                    continue
                target = link.split("#", 1)[0].strip()
                if not target:
                    continue
                count += 1
                if not (path.parent / unquote(target)).exists():
                    violations.append(f"[{path.relative_to(directory).as_posix()}] Broken link '{link}'")
        self.assertGreaterEqual(count, 300, f"Expected at least 300 links across design docs, found {count}")
        self.no_violations(violations, "Architecture Rule Violation: Broken design document links")

    def test_zero_inline_tests_in_crates_src(self):
        violations = []
        for path in self.production_files():
            for number, line in enumerate(read_lines(path), 1):
                trimmed = line.strip()
                if trimmed in ("#[cfg(test)]", "mod tests {", "mod test {") or trimmed.startswith("#[test]"):
                    violations.append(f"{self.relative(path)}:{number} -> Found inline test attribute or module: '{trimmed}'")
        self.no_violations(violations, "Architecture Rule Violation: Inline tests in production Rust files")

    def test_zero_backward_compatibility_shims_and_stale_aliases(self):
        phrases = ("backward compatibility alias", "legacy compatibility", "compatibility alias", "run_dual_test")
        identifiers = ("reset_cold", "dispatch_custom_write", "dispatch_agnus_action", "dispatch_paula_action",
                       "dispatch_denise_action", "dispatch_cia_action", "propagate_agnus_write", "propagate_paula_write",
                       "propagate_denise_write", "propagate_cia_write", "inject_kickstart_rom", "save_state_self_contained")
        crates_directory = self.root / "crates"
        violations = []
        for path in self.checked_rust_files():
            lines = read_lines(path)
            for number, line in enumerate(lines, 1):
                for phrase in phrases:
                    if phrase in line.lower():
                        violations.append(f"{self.relative(path)}:{number} -> Contains forbidden compatibility phrase/alias '{phrase}'")
                for name in identifiers:
                    if name in line:
                        violations.append(f"{self.relative(path)}:{number} -> Contains forbidden stale/legacy identifier '{name}'")
            if crates_directory in path.parents and path.stem == path.parent.parent.name:
                for index, line in enumerate(lines):
                    trimmed = line.strip()
                    if trimmed.startswith("pub mod ") and trimmed.endswith("{"):
                        name = trimmed[len("pub mod "):].removesuffix("{").strip()
                        if name in ("micro", "function_code"):
                            continue
                        block = " ".join(lines[index:index + 5])
                        if "pub use " in block and "*" in block:
                            violations.append(f"{self.relative(path)}:{index + 1} -> Dummy compatibility wrapper module '{trimmed}'")
        self.no_violations(violations, "Architecture Rule Violation: Compatibility shims or stale aliases")

    def test_existing_external_test_suites_are_executable(self):
        violations = []
        for crate in self.crates():
            files = self.external_test_files(crate)
            if not files:
                continue
            count = sum(line.strip().startswith("#[test]") for path in files for line in read_lines(path))
            if not count:
                violations.append(f"{self.relative(crate)} -> At least one executable #[test] function is required")
        self.no_violations(violations, "Architecture Rule Violation: Empty external test suites")

    def test_named_crate_roots_and_zero_generic_lib_rs(self):
        files = source_files(self.root / "crates")
        tools = self.root / "tools"
        if tools.is_dir():
            for path in sorted(tools.iterdir()):
                if path.is_dir() and (path / "Cargo.toml").is_file():
                    files.extend(source_files(path))
        violations = [f"{self.relative(path)}: Generic lib.rs is forbidden" for path in files if path.name == "lib.rs"]
        for crate in self.crates():
            manifest = tomllib.loads((crate / "Cargo.toml").read_text(encoding="utf-8"))
            harness_targets = ([path for path in self.external_test_files(crate) if path.name.startswith("test_")]
                               + source_files(crate / "benches"))
            if (crate.name not in CORE_EMULATION_CRATES and "lib" not in manifest
                    and not source_files(crate / "src") and harness_targets):
                continue
            if not (crate / "src" / (crate.name + ".rs")).is_file():
                violations.append(f"{self.relative(crate)}: Missing expected crate root src/{crate.name}.rs")
            expected = f'path = "src/{crate.name}.rs"'
            if expected not in (crate / "Cargo.toml").read_text(encoding="utf-8"):
                violations.append(f"{self.relative(crate)}/Cargo.toml: Missing [lib] configuration with '{expected}'")
        self.no_violations(violations, "Architecture Rule Violation: Crate root naming")

    def test_rust_module_paths(self):
        files = {
            path for crate in (self.root / "crates").glob("*")
            for directory in ("src", "tests", "examples", "benches")
            for path in source_files(crate / directory)
        }
        files.update(self.fps_rust_files())
        if not files:
            return
        metadata = self.cargo_metadata()
        targets = [
            target for package in metadata["packages"] if package["id"] in metadata["workspace_members"]
            for target in package["targets"]
        ]
        self.no_violations(
            rust_module_path_violations(self.root, files, targets),
            "Architecture Rule Violation: Rust module names in direct path declarations",
        )

    def test_canonical_test_file_naming_convention(self):
        violations = []
        for crate in self.crates():
            for path in self.external_test_files(crate):
                if not path.name.startswith("test_"):
                    violations.append(f"{self.relative(path)}: Test file does not start with test_ prefix")
        self.no_violations(violations, "Architecture Rule Violation: Non-canonical test filenames")

    def test_required_fps_cargo_targets(self):
        expected = [("machine_loop", "example", name, path)
                    for examples in (MIXED_LOAD_FPS_EXAMPLE_PATHS, FLOPPY_FPS_EXAMPLE_PATHS)
                    for name, path in examples.items()]
        expected.extend((crate, "test", name, path)
                        for (crate, name), path in FPS_TEST_PATHS.items())
        violations = []
        for crate, kind, name, relative in expected:
            crate_dir = self.root / "crates" / crate
            manifest_path = crate_dir / "Cargo.toml"
            path = self.root / relative
            if not manifest_path.is_file():
                violations.append(f"{self.relative(manifest_path)}: Missing manifest for {kind} '{name}'")
                continue
            manifest = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
            entries = manifest.get(kind, [])
            by_name = [entry for entry in entries if entry.get("name") == name]
            by_path = [entry for entry in entries if "path" in entry
                       and (crate_dir / entry["path"]).resolve() == path.resolve()]
            if len(by_name) != 1 or by_name != by_path or not path.is_file():
                violations.append(f"{self.relative(manifest_path)}: Expected one {kind} '{name}' at {relative}")
                continue
            if kind == "test":
                entry = by_name[0]
                if not entry.get("harness", True) or not entry.get("test", True) or entry.get("required-features"):
                    violations.append(f"{relative}: Test must run in the default Cargo test harness")
                if not any(line.strip().startswith("#[test]") for line in read_lines(path)):
                    violations.append(f"{relative}: At least one executable #[test] function is required")
        self.no_violations(violations, "Architecture Rule Violation: Required FPS Cargo targets")

    def test_multi_module_crate_test_parity(self):
        violations = []
        for crate, names in REQUIRED_MULTI_MODULE_TESTS.items():
            for name in names:
                path = self.root / "crates" / crate / "tests" / name
                if not path.is_file():
                    violations.append(f"{self.relative(path)}: Missing 1:1 modular unit test file for submodule")
        self.no_violations(violations, "Architecture Rule Violation: Missing modular unit test files")


def main(argv=None):
    args = list(sys.argv[1:] if argv is None else argv)
    if len(args) > 1:
        print("Use check_architecture.py [FILTER]", file=sys.stderr)
        return 2
    names = unittest.defaultTestLoader.getTestCaseNames(ArchitectureChecks)
    if args:
        names = [name for name in names if args[0] in name]
    suite = unittest.TestSuite(ArchitectureChecks(name) for name in names)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    sys.exit(main())
