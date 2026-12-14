"""Provide expected command inventories and synthetic verification results."""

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


class SyntheticBenchmark:
    def evidence_inputs(self, case):
        native_artifact = {"sha256": "a" * 64, "pgo": {
            "mode": "profile-use", "profile_sha256": "b" * 64,
            "settings": {"target": "fixture-native", "compiler": {"release": "fixture"}},
        }}
        if isinstance(case, str) or case.platform == "native":
            return {"artifact": native_artifact}
        artifact = {"sha256": "c" * 64}
        if case.id == "MX-FPS-03":
            artifact["native_support"] = native_artifact
        return {"artifact": artifact}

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
