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
