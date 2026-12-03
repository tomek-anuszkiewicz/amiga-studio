# Developer tools

Run commands from the repository root.

Use the standalone native diagnostic to build and measure the Mixed Scene
benchmark. It prints the series measurements and accepts the benchmark's
command-line options.

```text
python tools/run_mixed_scene.py
python tools/run_mixed_scene.py --help
```

Use Verify to compare measured FPS with the project's reference. Run all four
cases or select the two uncapped engine cases or the two foreground Game cases.

```text
python tools/verify/verify.py test fps
python tools/verify/verify.py test fps engine
python tools/verify/verify.py test fps game
```

[Mixed Scene workload and measurement guide](../tests/mixed_scene/README.md)

- [Verify](verify/README.md) runs repository tests, checks and benchmarks.
- [Workflow capture](telemetry/README.md) records selected task executions and
  preserves their evidence.
- [Dependency Updates](check_updates.py) reports available dependency and tool
  updates.
- [Browser launcher](web.py) builds and serves the browser application.
- [Worktree tool](worktree.ps1) provisions task checkouts.

The dependency report reads image metadata from the local Docker daemon and
Docker Hub. It compares the running Receiver's saved code and configuration
revision and its configured image pin with the checkout. It compares the
Collector's configured pin with the saved capture settings and shows when a new
installation would use a different pin. If either capture container uses a tag
or an unrecognized reference, the report checks its image ID against the
expected registry manifest. Qdrant compares its running image and local tags
with the registry. When a running container and a tag report the same reference
and image ID, they share one result.

For Book Review and RAG Qdrant, the report compares the files copied into the
running containers, their installed direct dependencies and their final Python
base layers with the checkout. The RAG check locates its checkout through
`rag_qdrant` on PATH. For a base pinned by digest, the report uses matching
local image layers when available. It uses Docker Buildx for a rolling tag or a
pin absent locally. The Docker section shows `No updates found.` when all checks
succeed without findings. It lists each service with confirmed differences or
missing required packages once under `Update required`. A comparison that cannot
finish appears under `Could not check` with its reason, including for services
with confirmed differences. Absent and stopped optional services have their own
list. The report leaves services and images in place.
