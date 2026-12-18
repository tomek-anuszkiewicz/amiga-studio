"""Provide expected command inventories and synthetic verification results."""

from hashlib import sha256
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import commit_handoff
from cli import parse_args
from commands import select_phases



MILESTONE_PYTHON_GROUPS = (
    ('Bootstrap contracts', 'tools/bootstrap/tests'),
    ('Graphify contracts', 'tools/graphify/tests'),
    ('Conversion contracts', 'tools/bootstrap/conversion/tests'),
    ('HTML conversion contracts', 'tools/bootstrap/html-to-markdown/tests'),
    ('PDF conversion contracts', 'tools/bootstrap/pdf-to-markdown/tests'),
    ('Book review contracts', 'tools/bootstrap/book-to-markdown/tests'),
    ('RAG MCP contracts', 'tools/amiga-rag-mcp-server/tests'),
)
COMMIT_PYTHON_GROUPS = (
    ('Artifact report contracts', 'tools/artifacts/tests'),
    ('Verification CLI contracts', 'tools/verify/tests'),
    ('Workflow capture contracts', 'tools/telemetry/tests'),
    ('Application and repository contracts', 'tools/tests'),
    ('Worktree contracts', 'tools/worktree/test'),
    ('Test launcher contracts', 'tools/test_launchers/tests'),
    ('Kickstart copy contracts', 'tests/kickstarts/tests'),
    ('Vigilante checkpoint contracts', 'tests/e2e/vigilante'),
    ('Floppy media contracts', 'tests/media'),
    ('FPS contracts', 'tests/fps'),
    ('Design vault contracts', 'tools/scripts/tests'),
    ('Roadmap checker contracts', 'tools/skills/tests'),
)
PYTHON_GROUPS = (*MILESTONE_PYTHON_GROUPS, *COMMIT_PYTHON_GROUPS)
FPS_COMMAND = [sys.executable, 'tools/verify/verify.py', '--_fps', 'check']
WEB_BUILD_GROUP = 'WebAssembly build'
WEB_BUILD_COMMAND = [sys.executable, 'tools/app.py', 'browser', 'build']
BROWSER_OBSERVATION_BUILD = 'Browser observation build'
BROWSER_OBSERVATION_COMMAND = [sys.executable, 'tests/e2e/browser_support.py', 'build']
BROWSER_COMMANDS = (
    ('disk-write-back Browser disk write-back',
     [sys.executable, 'tests/e2e/browser_disk_write_back/test_disk_write_back.py', '--visible']),
    ('worker-runtime Browser worker runtime',
     [sys.executable, 'tests/e2e/browser_worker_runtime/test_worker_runtime.py', '--visible']),
    ('browser-game-floppy-01 Browser Game floppy writes',
     [sys.executable, 'tests/e2e/game_floppy/test_browser_game_floppy.py']),
)
NATIVE_CASES = (
    ('APP-01 Workbench', 'workbench/test_workbench_file_copy.py', 'workbench'),
    ('APP-02 X-Copy', 'xcopy/test_xcopy_doscopy.py', 'xcopy'),
    ('EXT-06 Vigilante', 'vigilante/test_vigilante_title_and_ram.py', 'vigilante'),
)
STANDARD_TARGETS = ('test_benchmark_workloads', 'test_singlestep_mutations',
                    'test_singlestep_overrides', 'test_transactions')
COMMIT_FORMS = ((), ('--no-coverage',))
COVERAGE_LAUNCHER = 'tools/verify/coverage_run.py'
ORDINARY_TEST_GROUP = 'All ordinary crate tests'
ORDINARY_NEXTEST_COMMAND = ['cargo', 'nextest', 'run', '--no-fail-fast', '--workspace', '--exclude',
                            'cpu_tests', '--config-file', '.config/nextest.toml', '--profile', 'default',
                            '--retries', '0', '--no-tests', 'fail']


def native_command(target, case):
    return [sys.executable, f'tests/e2e/{target}']


def python_inventory(suites):
    groups = []
    for name, directory in suites:
        command = [sys.executable, 'tools/verify/run_tests.py', '-s', directory, '-q']
        if name == 'Book review contracts':
            command = [sys.executable, 'tools/bootstrap/book-to-markdown/run_tests.py']
        groups.append(('Verification', name, command))
    return groups


def coverage_inventory(package=None, run_directory=None):
    scope = ['-p', package] if package else ['--workspace', '--exclude', 'cpu_tests']
    report_scope = ['--package', package] if package else []
    directory = ['--run-dir', str(run_directory)] if run_directory is not None else []
    return [
        ('Coverage', 'Ordinary crate tests' if package else ORDINARY_TEST_GROUP,
         [sys.executable, COVERAGE_LAUNCHER, 'test', *scope, *directory]),
        ('Coverage', 'Export ordinary crate coverage', [sys.executable, COVERAGE_LAUNCHER, 'export', *directory]),
        ('Coverage', 'Ordinary crate coverage summary',
         [sys.executable, 'tools/verify/coverage_report.py', *report_scope, *directory]),
    ]


def successful_profile_command(command, overrides, **options):
    if "tools/verify/coverage_report.py" in command:
        directory = Path(command[command.index("--run-dir") + 1])
        for name in commit_handoff.COVERAGE_FILES:
            content = '{"data":[{}]}\n' if name.endswith('.json') else '# Ordinary Rust coverage gaps\n'
            (directory / name).write_text(content, encoding='utf-8')
    return 0, 'ok', 0.25


NATIVE_COMPILER_SETTINGS = {"target": "x86_64-pc-windows-msvc", "compiler": {"release": "fixture-native"},
                            "linker": {"kind": "fixture linker", "version": "1"}}
WASM_COMPILER_SETTINGS = {"target": "wasm32-unknown-unknown", "compiler": "rustc fixture-wasm"}
NATIVE_SUPPORT_DIGEST = sha256(b"MX-FPS-01").hexdigest()


def build_receipt(settings, **identity):
    return {**identity, "lto": "off", "local_overrides": False, "pgo": {
        "mode": "off", "profile_sha256": None, "settings": settings,
    }}


def expected_build_settings(compiler_settings):
    return {"lto": "off", "pgo": {"mode": "off", "settings": compiler_settings}}


def native_settings(kind, profile, features):
    return {**NATIVE_COMPILER_SETTINGS, "artifact": {
        "package": "fixture-package", "kind": kind, "name": "fixture-target", "cargo_profile": profile,
        "features": features,
    }}


def native_receipt(settings, digest):
    return build_receipt(settings, sha256=digest, profile={"opt_level": "3"},
                         cargo_lock_sha256=sha256(b"fixture lockfile").hexdigest())


def benchmark_inputs(case, digest=None, *, support_digest=NATIVE_SUPPORT_DIGEST):
    component = isinstance(case, str)
    browser = not component and case.platform == "browser"
    case_id = case if component else case.id
    digest = digest or sha256(case_id.encode()).hexdigest()
    features = ["fps-benchmark"] if not component and case.group == "game" else []
    profile = "bench" if component else "release"
    if browser:
        artifact = build_receipt(WASM_COMPILER_SETTINGS, files={"player.wasm": digest}, profile=profile,
                                 opt_level="3", features=features)
    else:
        kind = "bench" if component else {"engine": "example", "game": "bin"}[case.group]
        settings = native_settings(kind, profile, features)
        artifact = native_receipt(settings, digest)
    inputs = {"artifact": artifact}
    if component:
        inputs["environment"] = {**expected_build_settings(settings), "cargo_profile": "bench",
                                 "profile": {"opt_level": "3"}, "rustc": "rustc fixture-native", "cargo": "cargo fixture",
                                 "local_build_overrides_present": False, "launch_mode": "native benchmark process"}
    else:
        inputs["platform"] = case.platform
        inputs["build"] = {"local_overrides": False, "profile": profile, "features": features,
                           "compiler": "rustc fixture-wasm" if browser else "rustc fixture-native", "cargo": "cargo fixture"}
    if case_id == "MX-FPS-03":
        support_settings = native_settings("example", "release", [])
        artifact["native_support"] = native_receipt(support_settings, support_digest)
        inputs["native_support"] = {**expected_build_settings(support_settings), "platform": "native",
                                    "launch_mode": "native-uncapped", "build": {
                                        "profile": "release", "features": [], "local_overrides": False,
                                        "compiler": "rustc fixture-native", "cargo": "cargo fixture",
                                    }}
    return inputs


class SyntheticBenchmark:
    evidence_inputs = staticmethod(benchmark_inputs)

    def run_case(self, case):
        return {"case_id": case if isinstance(case, str) else case.id,
                "inputs": self.evidence_inputs(case), "verdict": "passed",
                "raw": [0, 1000000000]}


def synthetic_backends(directory, cases, calibration, report):
    return {"fps": SyntheticBenchmark(), "component": SyntheticBenchmark()}


def commit_inventory(*, ordinary=False, run_directory=None):
    python = sys.executable
    checks = 'tools/verify/check'
    rust_tests = ([('Rust tests', ORDINARY_TEST_GROUP, ORDINARY_NEXTEST_COMMAND)] if ordinary
                  else coverage_inventory(run_directory=run_directory))
    return [
        ('Preflight', 'Obsidian Frontmatter', [python, f'{checks}/check_obsidian_frontmatter.py']),
        ('Preflight', 'Formatting', ['cargo', 'fmt', '--all', '--', '--check']),
        ('Preflight', 'Architecture Rules', [python, f'{checks}/check_architecture.py']),
        ('Preflight', 'Hardware Quality', [python, f'{checks}/audit_hardware_quality.py']),
        ('Preflight', 'Code Quality', [python, f'{checks}/audit_code_quality.py']),
        ('Build checks', 'Clippy Invariants', [python, f'{checks}/check_clippy_policy.py']),
        ('Build checks', WEB_BUILD_GROUP, WEB_BUILD_COMMAND),
        ('Build checks', 'Floppy media public API', [python, f'{checks}/check_floppy_image_api.py']),
        *rust_tests,
        ('Verification', 'All standard harness tests',
         ['cargo', 'nextest', 'run', '--profile', 'default', '--retries', '0',
          '--no-tests', 'fail', '--config-file', '.config/nextest.toml', '--no-fail-fast', '-p', 'cpu_tests',
          '--test', 'test_benchmark_workloads', '--test', 'test_singlestep_mutations',
          '--test', 'test_singlestep_overrides', '--test', 'test_transactions']),
        ('Verification', 'Full SingleStepTests',
         [sys.executable, 'tools/verify/run_singlestep.py', '--profile', 'verification']),
        *python_inventory(COMMIT_PYTHON_GROUPS),
    ]


def milestone_inventory(results=None):
    sweep = [sys.executable, 'tools/verify/unused_public_workspace.py']
    if results is not None:
        sweep += ['--results-dir', str(results)]
    native = [
        ('Windows native applications', name, native_command(target, case))
        for name, target, case in NATIVE_CASES
    ] if sys.platform == 'win32' else []
    return [
        ('Preflight', 'Workspace unused public Rust functions', sweep),
        *python_inventory(MILESTONE_PYTHON_GROUPS),
        *native,
        ('Build checks', WEB_BUILD_GROUP, WEB_BUILD_COMMAND),
        ('Build checks', BROWSER_OBSERVATION_BUILD, BROWSER_OBSERVATION_COMMAND),
        *(('Browser integration', name, command) for name, command in BROWSER_COMMANDS),
    ]


def selected(sentence, changes=()):
    _, args = parse_args(sentence.split() if isinstance(sentence, str) else sentence)
    return [item for _, commands in select_phases(args, set(changes)) for item in commands]
