"""Translate Verify's Cargo build and libtest selectors for Nextest."""

from coverage_run import NEXTEST_CONFIG


RUN_PREFIX = ["cargo", "nextest", "run"]
LIST_PREFIX = ["cargo", "nextest", "list"]
BUILD_INVENTORY = [*LIST_PREFIX, "--list-type", "binaries-only", *NEXTEST_CONFIG]
RUN_OPTIONS = ["--profile", "default", "--retries", "0"]
TARGET_FLAGS = {"--lib", "--bins", "--examples", "--tests", "--benches", "--all-targets"}
TARGET_VALUES = {"--bin", "--example", "--test", "--bench"}
BUILD_FLAGS = TARGET_FLAGS | {
    "--all", "--workspace", "--all-features", "--no-default-features", "--release", "-r",
    "--locked", "--offline", "--frozen", "--ignore-rust-version", "--future-incompat-report",
}
BUILD_VALUES = TARGET_VALUES | {
    "--package", "-p", "--exclude", "--features", "-F", "--profile", "--target",
    "--target-dir", "--manifest-path", "--jobs", "-j", "--color", "--config", "-Z",
}
BUILD_NAMES = {"--profile": "--cargo-profile", "--jobs": "--build-jobs", "-j": "--build-jobs",
               "--quiet": "--cargo-quiet", "-q": "--cargo-quiet",
               "--verbose": "--cargo-verbose", "-v": "--cargo-verbose"}
TEST_FLAGS = {"--exact", "--ignored", "--include-ignored", "--nocapture", "--no-capture"}


def nextest_build_args(arguments):
    """Return equivalent Nextest build arguments and whether Cargo includes doctests."""
    options = []
    doctests = True
    args = iter(arguments)
    for argument in args:
        name, equal, value = argument.partition("=")
        doctests &= name not in TARGET_FLAGS and name not in TARGET_VALUES
        if name == "-vv":
            options.extend(("--cargo-verbose", "--cargo-verbose"))
        elif name in BUILD_VALUES:
            if not equal and (value := next(args, None)) is None:
                return None, False
            options += [BUILD_NAMES.get(name, name), value]
        elif not equal and (name in BUILD_FLAGS or name in BUILD_NAMES):
            options.append(BUILD_NAMES.get(name, name))
        elif name[:2] in {"-p", "-j", "-F", "-Z"} and not equal:
            options += [BUILD_NAMES.get(name[:2], name[:2]), name[2:]]
        else:
            return None, False
    return options, doctests


def nextest_test_args(arguments):
    options = []
    args = iter(arguments)
    for argument in args:
        name, equal, pattern = argument.partition("=")
        if name == "--skip":
            if not equal:
                pattern = next(args, None)
            if pattern is None or pattern.startswith("-"):
                # Nextest can interpret a flag-shaped skip pattern as an option.
                return None
            options.extend(("--skip", pattern))
        elif argument.startswith("-") and argument not in TEST_FLAGS:
            return None
        else:
            options.append(argument)
    return options


def libtest_flags(arguments):
    """Find supported libtest flags while leaving skip patterns as values."""
    flags = set()
    args = iter(arguments)
    for argument in args:
        if argument == "--skip":
            next(args, None)
        elif argument in TEST_FLAGS:
            flags.add(argument)
    return flags


def nextest_run(build_args, test_args=(), *, require_tests=False):
    empty = "fail" if require_tests else "pass"
    command = [*RUN_PREFIX, *RUN_OPTIONS, "--no-tests", empty, *NEXTEST_CONFIG, *build_args]
    return [*command, "--", *test_args] if test_args else command


def exact_inventory_command(command):
    """Build the matching list command for the Verify-owned focused run."""
    prefix = [*RUN_PREFIX, *RUN_OPTIONS, "--no-tests", "fail", *NEXTEST_CONFIG]
    if command[:len(prefix)] != prefix or "--" not in command:
        return None
    if "--exact" not in libtest_flags(command[command.index("--") + 1:]):
        return None
    return [*LIST_PREFIX, "--message-format", "json", "--profile", "default",
            *NEXTEST_CONFIG, *command[len(prefix):]]


def doctest_command(selectors, test_args=()):
    command = ["cargo", "test", "--doc", *selectors]
    return [*command, "--", *test_args] if test_args else command
