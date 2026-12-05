# Developer tools

Run commands from the repository root.

Use the Cargo example to build and measure the
[Mixed Load FPS benchmark](../tests/fps/mixed_load_fps/README.md). It prints the measurements
for each series and accepts the benchmark's command-line options.

```text
cargo run --locked --release -p machine_loop --example mixed_load_fps -- bench
cargo run --locked --release -p machine_loop --example mixed_load_fps -- bench --help
```

Use Verify to compare measured FPS with a compatible reference. The
[FPS guide](../tests/fps/README.md) lists Mixed Load FPS and floppy cases,
platform selectors and report paths.

```text
python tools/verify/verify.py test fps mixed_load_fps all
python tools/verify/verify.py test fps floppy_fps all --platform browser
```

- [Verify](verify/README.md) runs repository tests, checks and benchmarks.
- [Workflow capture](telemetry/README.md) registers selected Codex executions
  for telemetry and copies selected session logs and timing reports to the
  task archive.
- [Artifact preservation](artifacts/README.md#preserve-task-outputs) copies
  selected task outputs and verifies the copies without a telemetry registration.
- [Dependency Updates](check_updates.py) reports available dependency and tool
  updates.
- [Browser launcher](web.py) builds and serves the browser application.
- [Bootstrap](bootstrap/bootstrap.ps1) provisions selected reference sources,
  code graphs, hardware documentation, RAG service and the assembler.
- [Worktree tool](worktree.ps1) provisions task checkouts.

The dependency report reads image metadata from the local Docker daemon and
Docker Hub. For the Receiver, it compares the saved revision of the running code
and configuration and the configured image pin with the checkout. For the
Collector, it compares the configured pin with the saved capture settings and
shows when a new installation would use a different pin. If either capture
container uses a tag or an unrecognized reference, the report checks its image
ID against the expected registry manifest. For Qdrant, the report checks the
running image and local tags against the registry. It gives one result when a
running container and a tag have the same reference and image ID.

For Book Review, the report compares the files copied into the running
container, its installed direct dependencies and its final Python base layers
with the checkout. For a base pinned by digest, the report uses matching
local image layers when available. It uses Docker Buildx for a rolling tag or a
pin absent locally. The Docker section shows `No updates found.` when all checks
succeed without findings. It lists each service with confirmed differences or
missing required packages once under `Update required`. `Could not check` lists each unfinished comparison and its reason, even when
the same service has a confirmed difference. The report lists absent and stopped
optional services separately. The report leaves services and images in place.
