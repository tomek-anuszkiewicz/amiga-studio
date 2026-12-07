"""Check toolchain selection and release reports for setup tools."""

from hashlib import sha256
from io import StringIO
from pathlib import Path
import sys
from unittest.mock import call, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from dependency_updates import common, python_packages, setup_tools
from dependency_updates.common import Area, CommandFailed, ProbeError, Report
from dependency_update_fixtures import UpdateFixture, rendered

class SetupToolTests(UpdateFixture):
    def test_graphify_pin_review_uses_the_pin_when_installation_is_newer(self):
        self.write("tools/graphify/refresh.py", 'GRAPHIFY_VERSION = "0.9.74"\n')
        _, _, Version = python_packages.packaging_api()
        area = Area("Setup")
        with (patch.object(setup_tools.metadata, "version", return_value="0.9.76"),
              patch.object(setup_tools, "pip_index", return_value=[Version("0.9.75")])):
            setup_tools.check_graphify(area, self.probe)
        result = rendered(area)
        self.assertIn("Requires changing project requirements\n    Graphify 0.9.74 -> 0.9.75 (project pin)", result)
        self.assertIn("Installation or lockfile differences\n    Graphify 0.9.76", result)
        self.assertEqual(area.counts, {"pin review": 1, "drift": 1})

    def test_graphify_reports_missing_only_after_checking_the_uv_environment(self):
        self.write("tools/graphify/refresh.py", 'GRAPHIFY_VERSION = "0.9.74"\n')
        _, _, Version = python_packages.packaging_api()
        for directory in (ProbeError("uv is unavailable"), str(self.root / "uv-tools")):
            with self.subTest(directory=directory):
                area = Area("Setup")
                with (patch.object(setup_tools.metadata, "version", side_effect=setup_tools.metadata.PackageNotFoundError),
                      patch.object(self.probe, "run", side_effect=[directory]) as run,
                      patch.object(setup_tools, "pip_index", return_value=[Version("0.9.75")]) as index):
                    setup_tools.check_graphify(area, self.probe)
                run.assert_called_once_with(["uv", "tool", "dir"])
                index.assert_called_once_with(self.probe, "graphifyy", Version)
                result = rendered(area)
                missing = "Graphify not installed in either environment"
                if isinstance(directory, ProbeError):
                    self.assertIn("Could not check\n    Graphify environment (uv is unavailable)", result)
                    self.assertNotIn(missing, result)
                    self.assertEqual(area.counts, {"inconclusive": 1, "pin review": 1})
                else:
                    self.assertIn(f"Missing optional tools or packages\n    {missing}", result)
                    self.assertEqual(area.counts, {"optional missing": 1, "pin review": 1})
                self.assertIn("Graphify 0.9.74 -> 0.9.75 (project pin)", result)

    def test_rust_channels_compare_stable_versions_and_nightly_dates(self):
        area = Area("Rust")
        stable = "stable-x86_64-pc-windows-msvc"
        nightly = "nightly-x86_64-pc-windows-msvc"
        stable_source = "https://static.rust-lang.org/dist/channel-rust-stable.toml"
        nightly_source = "https://static.rust-lang.org/dist/channel-rust-nightly.toml"
        host = "x86_64-pc-windows-msvc"
        local = [f"rustc 1.99.0 (abc123 2026-10-01)\nhost: {host}",
                 f"rustc 1.102.0-nightly (aabbcc 2026-11-13)\nhost: {host}"]
        remote = ['[pkg.rust]\nversion = "1.100.0 (def456 2026-11-09)"\n',
                  '[pkg.rust]\nversion = "1.102.0-nightly (ddeeff 2026-11-15)"\n']
        with (patch.object(self.probe, "run", side_effect=local) as run,
              patch.object(self.probe, "http", side_effect=remote) as http,
              patch.object(setup_tools, "rust_components")):
            setup_tools.check_rust_toolchain(area, self.probe, stable, native=True, browser=False)
            setup_tools.check_rust_toolchain(area, self.probe, nightly, native=False, browser=True)
        self.assertEqual([call.args[0] for call in run.call_args_list], [
            ["rustup", "run", stable, "rustc", "--version", "--verbose"],
            ["rustup", "run", nightly, "rustc", "--version", "--verbose"],
        ])
        self.assertEqual([call.args for call in http.call_args_list], [
            (stable_source, "text/plain"), (nightly_source, "text/plain"),
        ])
        self.assertEqual(area.counts, {"update": 2})
        self.assertEqual([(row.item, row.observed, row.candidate) for row in area.findings], [
            ("Rust Stable", "1.99.0", "1.100.0"),
            ("Rust Nightly", "1.102.0-nightly (2026-11-13)", "1.102.0-nightly (2026-11-15)"),
        ])
        self.assertEqual(rendered(area).count("Rust Stable 1.99.0"), 1)

    def rust_role_report(self, native, browser, versions, components, targets):
        area = Area("Rust toolchains and Cargo tools")

        def run(command, *, env=None):
            if command == ["rustup", "show", "active-toolchain"]:
                self.assertIn(env, (None, {"RUSTUP_TOOLCHAIN": "nightly"}))
                selection = browser if env else native
                if isinstance(selection, ProbeError):
                    raise selection
                return selection
            if command[:2] == ["rustup", "run"]:
                selected = command[2]
                self.assertIn(selected, versions)
                if command[3] == "rustc":
                    self.assertEqual(command[4:], ["--version", "--verbose"])
                    return f"rustc {versions[selected]}\nhost: x86_64-pc-windows-msvc"
                return ""
            if command[:1] == ["rustup"] and command[1] in {"component", "target"}:
                self.assertEqual(command[2:-1], ["list", "--installed", "--toolchain"])
                installed = components if command[1] == "component" else targets
                return "\n".join(installed[command[-1]])
            self.fail(f"unexpected command {command!r}")

        def release(url, accept):
            self.assertEqual(accept, "text/plain")
            version = {
                "https://static.rust-lang.org/dist/channel-rust-stable.toml": "1.100.0",
                "https://static.rust-lang.org/dist/channel-rust-nightly.toml": "1.102.0-nightly (ddeeff 2026-11-15)",
            }[url]
            return f'[pkg.rust]\nversion = "{version}"\n'

        with (patch.object(self.probe, "run", side_effect=run) as commands,
              patch.object(self.probe, "http", side_effect=release) as requests,
              patch.object(setup_tools, "check_rustup"),
              patch.object(setup_tools, "check_tool_release", return_value=setup_tools.NEXTEST_BASELINE)):
            setup_tools.check_rust(area, self.probe, self.tracked)
        releases = [call.args[0] for call in requests.call_args_list]
        selection_environments = [call.kwargs.get("env") for call in commands.call_args_list
                                  if call.args[0] == ["rustup", "show", "active-toolchain"]]
        self.assertEqual(selection_environments, [None, {"RUSTUP_TOOLCHAIN": "nightly"}])
        return area, [call.args[0] for call in commands.call_args_list], releases

    def test_rust_probes_only_the_selected_native_and_browser_toolchains(self):
        host = "x86_64-pc-windows-msvc"
        stable = f"stable-{host}"
        nightly = f"nightly-{host}"
        other_stable = "stable-i686-pc-windows-msvc"
        dated = f"nightly-2026-11-11-{host}"
        versions = {
            stable: "1.100.0",
            nightly: "1.102.0-nightly (aabbcc 2026-11-13)",
            other_stable: "1.99.0",
            dated: "1.102.0-nightly (d0d0d0 2026-11-10)",
        }
        area, commands, releases = self.rust_role_report(
            f"{stable} (default)", f"{nightly} (overridden by environment variable RUSTUP_TOOLCHAIN)",
            {**versions, "stable": versions[other_stable], "nightly": versions[dated]},
            {stable: ["cargo", "clippy", "rustfmt", "llvm-tools-preview"], nightly: ["cargo", "rust-src"],
             "stable": [], "nightly": []},
            {stable: [host], nightly: ["wasm32-unknown-unknown"], "stable": [], "nightly": []},
        )

        self.assertCountEqual([tuple(command) for command in commands], [
            ("rustup", "show", "active-toolchain"),
            ("rustup", "show", "active-toolchain"),
            ("rustup", "run", stable, "rustc", "--version", "--verbose"),
            ("rustup", "component", "list", "--installed", "--toolchain", stable),
            ("rustup", "target", "list", "--installed", "--toolchain", stable),
            ("rustup", "run", stable, "cargo", "--version"),
            ("rustup", "run", stable, "cargo", "clippy", "--version"),
            ("rustup", "run", stable, "rustfmt", "--version"),
            ("rustup", "run", nightly, "rustc", "--version", "--verbose"),
            ("rustup", "component", "list", "--installed", "--toolchain", nightly),
            ("rustup", "target", "list", "--installed", "--toolchain", nightly),
            ("rustup", "run", nightly, "cargo", "--version"),
        ])
        self.assertEqual(releases, [
            "https://static.rust-lang.org/dist/channel-rust-stable.toml",
            "https://static.rust-lang.org/dist/channel-rust-nightly.toml",
        ])
        self.assertEqual([(row.item, row.status) for row in area.findings], [("Rust Nightly", "update")])
        report = rendered(area)
        self.assertNotIn("1.100.0", report)
        self.assertIn("Rust Nightly 1.102.0-nightly (2026-11-13) -> 1.102.0-nightly (2026-11-15)", report)

    def test_rust_checks_combined_requirements_once_for_a_shared_nightly(self):
        nightly = "nightly-x86_64-pc-windows-msvc"
        area, commands, releases = self.rust_role_report(
            f"{nightly} (default)", f"{nightly} (overridden by environment variable RUSTUP_TOOLCHAIN)",
            {nightly: "1.102.0-nightly (aabbcc 2026-11-13)"}, {nightly: ["rustfmt"]}, {nightly: []},
        )
        self.assertEqual(releases, ["https://static.rust-lang.org/dist/channel-rust-nightly.toml"])
        self.assertEqual(commands.count(["rustup", "run", nightly, "rustc", "--version", "--verbose"]), 1)
        self.assertEqual(commands.count(["rustup", "run", nightly, "rustfmt", "--version"]), 1)
        self.assertEqual(commands.count(["rustup", "component", "list", "--installed", "--toolchain", nightly]), 1)
        self.assertEqual(commands.count(["rustup", "target", "list", "--installed", "--toolchain", nightly]), 1)
        self.assertCountEqual([(row.status, row.item) for row in area.findings], [
            ("update", "Rust Nightly"),
            ("missing", "Rust Nightly cargo"),
            ("missing", "Rust Nightly clippy"),
            ("missing", "Rust Nightly llvm-tools-preview"),
            ("missing", "Rust Nightly rust-src"),
            ("missing", "Rust Nightly target wasm32-unknown-unknown"),
            ("missing", "Rust Nightly target x86_64-pc-windows-msvc"),
        ])
        self.assertEqual(rendered(area).count("Rust Nightly cargo not installed"), 1)

    def test_rust_compares_browser_nightly_independently_of_a_pinned_or_custom_native_toolchain(self):
        nightly = "nightly-x86_64-pc-windows-msvc"
        host = "x86_64-pc-windows-msvc"
        for native, compiler in ((f"1.98.0-{host}", "1.98.0"), ("linked build", "1.98.0-dev+branch.1")):
            with self.subTest(native=native):
                area, commands, releases = self.rust_role_report(
                    f"{native} (default)", nightly,
                    {native: compiler, nightly: "1.102.0-nightly (aabbcc 2026-11-13)"},
                    {native: ["cargo", "clippy", "rustfmt", "llvm-tools-preview"], nightly: ["cargo", "rust-src"]},
                    {native: [host], nightly: ["wasm32-unknown-unknown"]},
                )
                self.assertEqual(releases, ["https://static.rust-lang.org/dist/channel-rust-nightly.toml"])
                self.assertIn(["rustup", "run", native, "cargo", "--version"], commands)
                self.assertIn(["rustup", "target", "list", "--installed", "--toolchain", native], commands)
                self.assertCountEqual([(row.status, row.item, row.observed) for row in area.findings], [
                    ("inconclusive", f"Rust native toolchain {native}", compiler),
                    ("update", "Rust Nightly", "1.102.0-nightly (2026-11-13)"),
                ])
                self.assertIn("this selection has no rolling Stable or Nightly release comparison", rendered(area))

    def test_rust_keeps_the_other_toolchain_result_after_an_unavailable_selection(self):
        stable = "stable-x86_64-pc-windows-msvc"
        nightly = "nightly-x86_64-pc-windows-msvc"
        absent = CommandFailed(
            1, f"error: override toolchain '{nightly}' is not installed: "
               "the RUSTUP_TOOLCHAIN environment variable specifies an uninstalled toolchain\n",
        )
        no_active = CommandFailed(1, "error: no active toolchain\r\n")
        for native, browser, successful, channel, unavailable, status, observed in (
            (stable, absent, stable, "stable", "browser Nightly", "missing", "not installed"),
            (no_active, nightly, nightly, "nightly", "native", "missing", "no active toolchain configured"),
            (CommandFailed(1, "private fixture diagnostic"), nightly, nightly, "nightly", "native", "inconclusive", None),
            (f"{stable}\n{nightly}", nightly, nightly, "nightly", "native", "inconclusive", None),
        ):
            with self.subTest(native=native, browser=browser):
                area, commands, releases = self.rust_role_report(
                    native, browser,
                    {successful: "1.99.0" if channel == "stable" else "1.102.0-nightly (aabbcc 2026-11-13)"},
                    {successful: ["cargo", "clippy", "rustfmt", "llvm-tools-preview", "rust-src"]},
                    {successful: ["x86_64-pc-windows-msvc", "wasm32-unknown-unknown"]},
                )
                self.assertEqual(releases, [f"https://static.rust-lang.org/dist/channel-rust-{channel}.toml"])
                self.assertEqual(commands.count(["rustup", "show", "active-toolchain"]), 2)
                self.assertCountEqual([(row.status, row.item) for row in area.findings], [
                    (status, f"Rust {unavailable} toolchain"), ("update", f"Rust {channel.title()}"),
                ])
                if observed:
                    self.assertIn(observed, rendered(area))
                self.assertNotIn("private fixture diagnostic", rendered(area))

    def test_rust_stable_counts_current_only_after_a_comparable_release_response(self):
        stable = "stable-x86_64-pc-windows-msvc"
        release = '[pkg.rust]\nversion = "1.100.0"\n'
        for label, installed, response, status in (
            ("equal", "rustc 1.100.0", release, "current"),
            ("local newer", "rustc 1.101.0", release, "current"),
            ("prerelease", "rustc 1.100.0", '[pkg.rust]\nversion = "1.102.0-nightly"\n', "inconclusive"),
            ("malformed", "rustc 1.100.0", "not valid TOML", "inconclusive"),
            ("offline", "rustc 1.100.0", ProbeError("fixture source unavailable"), "inconclusive"),
            ("deadline", "rustc 1.100.0", common.HttpDeadline(7), "inconclusive"),
        ):
            with (self.subTest(label=label),
                  patch.object(self.probe, "run", return_value=f"{installed}\nhost: x86_64-pc-windows-msvc"),
                  patch.object(self.probe, "http", side_effect=[response]),
                  patch.object(setup_tools, "rust_components") as components):
                area = Area("Rust")
                setup_tools.check_rust_toolchain(area, self.probe, stable, native=True, browser=False)
                self.assertEqual(area.counts, {status: 1})
                if status == "inconclusive":
                    self.assertIn("Could not check\n    Rust Stable 1.100.0", rendered(area))
                components.assert_called_once_with(
                    area, self.probe, stable, "Rust Stable", "x86_64-pc-windows-msvc",
                    True, False, setup_tools.NATIVE_RUST_SETUP,
                )

    def test_nextest_compares_the_installation_with_historical_and_upstream_versions_independently(self):
        nextest_command = ["cargo", "nextest", "--version"]
        release_tags = {
            "https://github.com/trunk-rs/trunk/releases/latest": "v1.0.0",
            "https://github.com/taiki-e/cargo-llvm-cov/releases/latest": "v1.0.0",
            "https://github.com/nextest-rs/nextest/releases/latest": "cargo-nextest-0.9.170",
        }
        for installed, status, candidate in (("0.9.152", "update", "0.9.170"),
                                             ("0.9.170", "baseline difference", None)):
            with self.subTest(installed=installed):
                area = Area("Rust toolchains and Cargo tools")

                def run(command, **_options):
                    if command == ["trunk", "--version"] or command == ["cargo", "llvm-cov", "--version"]:
                        return "1.0.0"
                    self.assertEqual(command, nextest_command)
                    return f"cargo-nextest {installed}"

                def release_redirect(url):
                    return f"{url.removesuffix('latest')}tag/{release_tags[url]}"

                with (patch.object(self.probe, "run", side_effect=run) as commands,
                      patch.object(self.probe, "http_redirect", side_effect=release_redirect) as requests,
                      patch.object(setup_tools, "rust_selection", return_value=None),
                      patch.object(setup_tools, "check_rustup")):
                    setup_tools.check_rust(area, self.probe, self.tracked)
                self.assertEqual([call.args[0] for call in commands.call_args_list].count(nextest_command), 1)
                self.assertCountEqual([call.args[0] for call in requests.call_args_list], release_tags)
                self.assertEqual(area.counts["inconclusive"], 0)
                rows = [row for row in area.findings if row.item.startswith("cargo-nextest")]
                self.assertEqual([(row.status, row.observed, row.candidate) for row in rows],
                                 [(status, installed, candidate)])
                if candidate is None:
                    self.assertIn("Historical version differences\n    cargo-nextest 0.9.170 (historical version 0.9.152)",
                                  rendered(area))
                else:
                    self.assertIn("Updates available\n    cargo-nextest 0.9.152 -> 0.9.170", rendered(area))

    def test_windows_checks_availability_and_compares_separate_pwsh_release(self):
        area = Area("Setup")
        release = "https://github.com/PowerShell/PowerShell/releases/tag/v7.6.0"
        legacy = self.root / "Windows PowerShell/powershell.exe"
        with (patch.object(sys, "platform", "win32"),
              patch.object(setup_tools.shutil, "which", return_value=str(legacy)) as find,
              patch.object(self.probe, "run", return_value="PowerShell 7.5.0") as run,
              patch.object(self.probe, "http_redirect", return_value=release) as redirect):
            setup_tools.check_powershell(area, self.probe)
        find.assert_called_once_with("powershell")
        run.assert_called_once_with(["pwsh", "-NoProfile", "-NonInteractive", "--version"])
        redirect.assert_called_once_with("https://github.com/PowerShell/PowerShell/releases/latest")
        self.assertEqual(area.counts, {"current": 1, "update": 1})
        self.assertIn("PowerShell (pwsh) 7.5.0 -> 7.6.0", rendered(area))
        self.assertNotIn("Windows PowerShell", rendered(area))

    def test_github_release_accepts_uv_and_assembler_tags(self):
        for repository, tag, version in (("astral-sh/uv", "0.13.12", (0, 13, 12)),
                                         ("Attackwave/m68k", "v2.11.0", (2, 11, 0))):
            with self.subTest(repository=repository):
                releases = f"https://github.com/{repository}/releases"
                with patch.object(self.probe, "http_redirect", return_value=f"{releases}/tag/{tag}") as redirect:
                    self.assertEqual(setup_tools.github_release(self.probe, repository), (version, f"{releases}/latest"))
                redirect.assert_called_once_with(f"{releases}/latest")

    def test_assembler_checks_the_fixed_path_hash_before_reading_version(self):
        manifest_path = "tools/bootstrap/assembler-manifest.json"
        target = "x86_64-pc-windows-msvc"
        pinned_binary = b"pinned executable"
        self.write_json(manifest_path, {
            "release": "v2.11.0",
            "platforms": {target: {
                "executable_name": "archive-tool.exe",
                "executable_sha256": sha256(pinned_binary).hexdigest(),
            }},
        })
        executable = self.root / "tools/m68k-asm" / target / "m68k-asm.exe"
        executable.parent.mkdir(parents=True)
        for binary, output, installation_status, observed, pin_observed in (
            (pinned_binary, "m68k-asm 2.11.0", "current", None, "2.11.0"),
            (b"different executable", None, "drift", "installed executable hash differs", "2.11.0 (project pin)"),
            (pinned_binary, "m68k-asm 2.12.0", "drift", "2.12.0", "2.11.0 (project pin)"),
            (pinned_binary, "m68k-asm 2.11.0-rc.1", "inconclusive", None, "2.11.0 (project pin)"),
        ):
            with (self.subTest(installation_status=installation_status, output=output),
                  patch.object(sys, "platform", "win32"),
                  patch.object(setup_tools.platform, "machine", return_value="AMD64"),
                  patch.object(self.probe, "run", return_value=output) as run,
                  patch.object(setup_tools, "github_release", return_value=((2, 13, 0), "fixture release"))):
                executable.write_bytes(binary)
                area = Area("Setup")
                setup_tools.check_assembler(area, self.probe)
                if output is None:
                    run.assert_not_called()
                else:
                    run.assert_called_once_with([str(executable), "--version"])
                self.assertEqual(area.counts, {installation_status: 1, "pin review": 1})
                pin_finding = area.findings[-1]
                self.assertEqual((pin_finding.observed, pin_finding.declared, pin_finding.candidate),
                                 (pin_observed, "v2.11.0", "2.13.0"))
                if installation_status != "current":
                    installation_finding = area.findings[0]
                    self.assertEqual((installation_finding.observed, installation_finding.declared),
                                     (observed, "v2.11.0"))

    def test_github_release_reports_unavailable_or_unexpected_results_as_inconclusive(self):
        releases = "https://github.com/trunk-rs/trunk/releases"
        unusable_locations = (
            releases.replace("https://", "http://") + "/tag/v1.2.3",
            releases.replace("github.com", "github.com.example") + "/tag/v1.2.3",
            releases.replace("trunk-rs/trunk", "trunk-rs/other") + "/tag/v1.2.3",
            releases + "/download/v1.2.3",
            releases + "/tag/v1.2.3-rc.1",
            releases + "/tag/v1.2.3?label=unexpected",
            "v1.2.3",
        )
        for response in (*unusable_locations, ProbeError("source returned HTTP 403")):
            with self.subTest(response=response):
                area = Area("Rust tools")
                with (patch.object(self.probe, "run", return_value="trunk 1.0.0"),
                      patch.object(self.probe, "http_redirect", side_effect=[response]) as redirect):
                    setup_tools.check_tool_release(area, self.probe, "Trunk", ["trunk", "--version"],
                                                   "trunk-rs/trunk", "tools/web.py")
                redirect.assert_called_once_with(f"{releases}/latest")
                self.assertEqual(area.counts, {"inconclusive": 1})
                finding, = area.findings
                self.assertEqual((finding.observed, finding.candidate, finding.source),
                                 ("1.0.0", None, f"{releases}/latest"))
                expected_detail = (str(response) if isinstance(response, ProbeError) else
                                   "GitHub did not identify a stable release for this repository")
                self.assertEqual(finding.detail, expected_detail)
                self.assertIn("Could not check\n    Trunk 1.0.0", rendered(area))

    def test_windows_powershell_probe_reports_missing_pwsh_separately(self):
        legacy = self.root / "Windows PowerShell/powershell.exe"
        for legacy_path in (str(legacy), None):
            with (self.subTest(legacy_path=legacy_path), patch.object(sys, "platform", "win32"),
                  patch.object(setup_tools.shutil, "which", return_value=legacy_path) as find,
                  patch.object(self.probe, "run", side_effect=ProbeError("pwsh is unavailable")) as run,
                  patch.object(self.probe, "http_redirect") as redirect):
                area = Area("Other project tools")
                setup_tools.check_powershell(area, self.probe)
                find.assert_called_once_with("powershell")
                run.assert_called_once_with(["pwsh", "-NoProfile", "-NonInteractive", "--version"])
                redirect.assert_not_called()
                out = StringIO()
                report = Report(out)
                report.write_area(area)
                report.finish()
                result = out.getvalue()
                self.assertIn("PowerShell (pwsh) (pwsh is unavailable)", result)
                self.assertIn("Partial report.", result)
                if legacy_path:
                    self.assertEqual(area.counts, {"current": 1, "inconclusive": 1})
                    self.assertNotIn("Windows PowerShell", result)
                else:
                    self.assertEqual(area.counts, {"inconclusive": 2})
                    self.assertIn("Windows PowerShell (powershell is unavailable)", result)

    def test_windows_git_version_check_is_skipped(self):
        area = Area("Other project tools")
        with (patch.object(sys, "platform", "win32"),
              patch.object(self.probe, "run") as run, patch.object(self.probe, "http") as http):
            setup_tools.check_git(area, self.probe)
        run.assert_not_called()
        http.assert_not_called()
        self.assertEqual(area.findings, [])

    def test_current_rust_channel_versions_are_hidden_with_or_without_an_update(self):
        stable = "stable-x86_64-pc-windows-msvc"
        nightly = "nightly-x86_64-pc-windows-msvc"
        local_nightly = "1.102.0-nightly (aabbcc 2026-11-13)"
        for remote_nightly in (local_nightly, "1.102.0-nightly (ddeeff 2026-11-15)"):
            with self.subTest(remote_nightly=remote_nightly):
                area = Area("Rust toolchains and Cargo tools")
                host = "x86_64-pc-windows-msvc"
                local = [f"rustc 1.100.0\nhost: {host}", f"rustc {local_nightly}\nhost: {host}"]
                remote = ['[pkg.rust]\nversion = "1.100.0"\n', f'[pkg.rust]\nversion = "{remote_nightly}"\n']
                with (patch.object(self.probe, "run", side_effect=local),
                      patch.object(self.probe, "http", side_effect=remote),
                      patch.object(setup_tools, "rust_components")):
                    setup_tools.check_rust_toolchain(area, self.probe, stable, native=True, browser=False)
                    setup_tools.check_rust_toolchain(area, self.probe, nightly, native=False, browser=True)
                out = StringIO()
                report = Report(out)
                report.start_area(area.name)
                report.write_area(area)
                report.finish()
                result = out.getvalue()
                self.assertIn("Checking Rust toolchains and Cargo tools", result)
                self.assertNotIn("Rust Stable", result)
                self.assertNotIn("Installed:", result)
                self.assertNotIn("Coverage", result)
                if remote_nightly == local_nightly:
                    self.assertNotIn("Rust Nightly", result)
                    self.assertIn("\n  No updates found.\n", result)
                    self.assertTrue(result.endswith("\nNo updates found.\n"))
                else:
                    self.assertIn("Rust Nightly 1.102.0-nightly (2026-11-13) -> "
                                  "1.102.0-nightly (2026-11-15)", result)
                    self.assertIn("Report complete.", result)
