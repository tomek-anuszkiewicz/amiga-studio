"""Build or serve the shared-memory browser application."""

import os
from pathlib import Path
import subprocess
import sys


REPO_ROOT = Path(__file__).resolve().parents[1]
USAGE = """Usage: python tools/web.py <build|serve>

  build  Compile the optimized GUI and worker into .agent/tmp/web-dist.
  serve  Compile optimized code, watch sources and serve with isolation headers.

Requires Trunk and Rust nightly with rust-src and wasm32-unknown-unknown.
"""
WEB_ENVIRONMENT = {
    "RUSTUP_TOOLCHAIN": "nightly",
    "CARGO_UNSTABLE_BUILD_STD": "std,panic_abort",
    "CARGO_BUILD_WARNINGS": "deny",
    "NO_COLOR": "true",
    "RUSTFLAGS": (
        "-C target-feature=+atomics,+bulk-memory,+mutable-globals "
        "-C link-arg=--shared-memory -C link-arg=--max-memory=4294967296 "
        "-C link-arg=--import-memory -C link-arg=--export=__wasm_init_tls "
        "-C link-arg=--export=__tls_size -C link-arg=--export=__tls_align "
        "-C link-arg=--export=__tls_base"
    ),
}


def main(arguments):
    if not arguments:
        print(USAGE, end="")
        return 0
    action, *extra = arguments
    if action not in ("build", "serve"):
        print(f"Unknown action: {action}", file=sys.stderr)
    elif extra:
        print("Expected exactly one action.", file=sys.stderr)
    else:
        try:
            result = subprocess.run(
                ["trunk", action, "--release", "--locked", "--no-sri"],
                cwd=REPO_ROOT,
                env={**os.environ, **WEB_ENVIRONMENT},
            )
        except KeyboardInterrupt:
            return 130
        except OSError as error:
            print(f"Could not start Trunk: {error}", file=sys.stderr)
            return 1
        # Convert subprocess signal results to the shell's exit status convention.
        return result.returncode if result.returncode >= 0 else 128 - result.returncode
    print(USAGE, end="")
    return 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
