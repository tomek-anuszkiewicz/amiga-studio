"""Check registry comparisons for the selected local Docker services."""

from io import StringIO
import json
import os
from pathlib import Path
import sys
from unittest.mock import call, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from dependency_updates import docker_tools
from dependency_updates.common import Area, CommandFailed, ProbeError, Report
from dependency_update_fixtures import UpdateFixture, rendered

class DockerUpdateTests(UpdateFixture):
    def test_qdrant_compares_the_running_image_separately_from_the_local_tag(self):
        active = "sha256:" + "a" * 64
        local = "sha256:" + "b" * 64
        linux_amd64 = "sha256:" + "c" * 64
        linux_arm64 = "sha256:" + "d" * 64
        config = {"Os": "linux", "Architecture": "amd64"}
        commands = {
            ("ps", "--format", "{{json .}}"): {"ID": "e" * 12, "Image": "qdrant/qdrant:latest"},
            ("container", "inspect", "--format", "{{.Image}}", "e" * 12): active,
            ("image", "ls", "--format", "{{json .}}", "qdrant/qdrant"): {
                "Repository": "qdrant/qdrant", "Tag": "latest",
            },
            ("image", "inspect", "--format", "{{.Id}}", "qdrant/qdrant:latest"): local,
            ("image", "inspect", "--format", "{{json .}}", active): {**config, "Id": active},
            ("image", "inspect", "--format", "{{json .}}", local): {**config, "Id": local},
            ("manifest", "inspect", "qdrant/qdrant:latest"): {"manifests": [
                {"platform": {"os": "linux", "architecture": "arm64"}, "digest": linux_arm64},
                {"platform": {"os": "linux", "architecture": "amd64"}, "digest": linux_amd64},
            ]},
            ("manifest", "inspect", f"qdrant/qdrant@{linux_amd64}"): {"config": {"digest": local}},
        }

        def run(command, **_options):
            self.assertEqual(command[0], "docker")
            response = commands[tuple(command[1:])]
            return response if isinstance(response, str) else json.dumps(response)

        area = Area("Qdrant")
        with patch.object(self.probe, "run", side_effect=run) as invocations:
            docker_tools.check_qdrant(area, self.probe)
        self.assertEqual(area.counts, {"current": 1, "update": 1})
        self.assertIn("(running container)", area.findings[0].item)
        self.assertEqual((area.findings[0].observed, area.findings[0].candidate), (active, local))
        self.assertIn("Qdrant:latest (running container) aaaaaaaaaaaa -> bbbbbbbbbbbb", rendered(area))
        self.assertNotIn(active, rendered(area))
        self.assertEqual(sum(call.args[0][1:3] == ["manifest", "inspect"]
                             for call in invocations.call_args_list), 2)

    def test_qdrant_reports_one_rate_limited_check_when_running_image_matches_tag(self):
        image_id = "sha256:" + "a" * 64
        container_id = "b" * 12
        commands = {
            ("ps", "--format", "{{json .}}"): {"ID": container_id, "Image": "qdrant/qdrant:latest"},
            ("container", "inspect", "--format", "{{.Image}}", container_id): image_id,
            ("image", "ls", "--format", "{{json .}}", "qdrant/qdrant"): {"Repository": "qdrant/qdrant", "Tag": "latest"},
            ("image", "inspect", "--format", "{{.Id}}", "qdrant/qdrant:latest"): image_id,
            ("image", "inspect", "--format", "{{json .}}", image_id): {
                "Id": image_id, "Os": "linux", "Architecture": "amd64",
            },
            ("manifest", "inspect", "qdrant/qdrant:latest"): CommandFailed(
                1, "toomanyrequests: You have reached your unauthenticated pull rate limit. private-token",
            ),
        }

        def run(command, **_options):
            self.assertEqual(command[0], "docker")
            response = commands[tuple(command[1:])]
            if isinstance(response, CommandFailed):
                raise response
            return response if isinstance(response, str) else json.dumps(response)

        area = Area("Qdrant")
        with patch.object(self.probe, "run", side_effect=run) as invocations:
            docker_tools.check_qdrant(area, self.probe)
        invocations.assert_any_call(["docker", "manifest", "inspect", "qdrant/qdrant:latest"], timeout=16)
        self.assertEqual(area.counts, {"inconclusive": 1})
        result = rendered(area)
        self.assertIn("Qdrant:latest (running container and local tag) aaaaaaaaaaaa (Docker Hub rate limit reached)",
                      result)
        self.assertNotIn("private-token", result)

    def test_docker_rejects_a_remote_endpoint_before_inspecting_services(self):
        area = Area("Docker services")
        with (patch.dict(os.environ, {"DOCKER_HOST": "ssh://example.invalid"}, clear=True),
              patch.object(docker_tools.shutil, "which", return_value="docker"),
              patch.object(self.probe, "run") as run,
              patch.object(self.probe, "http") as http):
            docker_tools.check_docker(area, self.probe, self.tracked)
        run.assert_not_called()
        http.assert_not_called()
        self.assertIn("Docker daemon (the selected Docker context does not identify a local daemon)", rendered(area))

    def test_docker_reports_absent_and_stopped_optional_services(self):
        compose = self.write(docker_tools.BOOK_COMPOSE, "services: {}\n")
        rows = {service: [] for service in docker_tools.SERVICE_NAMES}
        rows["book-review"] = [("a" * 12, "exited", "amiga-book-review", "amiga", "",
                                str(compose.parent), str(compose))]
        area = Area("Docker services")
        with (patch.dict(os.environ, {"DOCKER_HOST": "unix:///var/run/docker.sock"}, clear=True),
              patch.object(docker_tools.shutil, "which", return_value="docker"),
              patch.object(docker_tools, "selected_services", return_value=rows),
              patch.object(self.probe, "run", return_value="")):
            docker_tools.check_docker(area, self.probe, self.tracked)

        self.assertEqual(area.counts, {"optional missing": 4})
        self.assertEqual(rendered(area),
                         "  Optional services unavailable\n"
                         "    Receiver (no installed Compose service)\n"
                         "    Collector (no installed Compose service)\n"
                         "    Book Review (service is stopped)\n"
                         "    Qdrant (no running container using an official Qdrant image)\n")

    def test_docker_ignores_external_rag_application_and_checks_official_qdrant_image(self):
        external = self.root.parent / "external-rag-project"
        app_id, database_id = "a" * 12, "b" * 12
        local, upstream = "sha256:" + "c" * 64, "sha256:" + "d" * 64
        qdrant = "qdrant/qdrant:latest"
        commands = {
            ("docker", "ps", "--all", "--format", docker_tools.SERVICE_FORMAT): json.dumps([
                app_id, "running", "shared-rag", "rag", "shared", "False", "",
                str(external), str(external / "docker-compose.yml"),
            ]),
            ("docker", "ps", "--format", "{{json .}}"): "\n".join(map(json.dumps, [
                {"ID": app_id, "Image": "shared-rag"}, {"ID": database_id, "Image": qdrant},
            ])),
            ("docker", "container", "inspect", "--format", "{{.Image}}", database_id): local,
            ("docker", "image", "ls", "--format", "{{json .}}", "qdrant/qdrant"): json.dumps({
                "Repository": "qdrant/qdrant", "Tag": "latest",
            }),
            ("docker", "image", "inspect", "--format", "{{.Id}}", qdrant): local,
            ("docker", "image", "inspect", "--format", "{{json .}}", local): json.dumps({
                "Id": local, "Os": "linux", "Architecture": "amd64",
            }),
            ("docker", "manifest", "inspect", qdrant): json.dumps({"config": {"digest": upstream}}),
        }
        area = Area("Docker services")
        with (patch.dict(os.environ, {"DOCKER_HOST": "unix:///var/run/docker.sock"}, clear=True),
              patch.object(docker_tools.shutil, "which", side_effect={"docker": "docker"}.get) as which,
              patch.object(docker_tools, "trusted_text") as read,
              patch.object(self.probe, "run", side_effect=lambda command, **_: commands[tuple(command)]) as run,
              patch.object(self.probe, "http") as http):
            docker_tools.check_docker(area, self.probe, self.tracked)

        which.assert_called_once_with("docker")
        read.assert_not_called()
        http.assert_not_called()
        self.assertCountEqual([tuple(request.args[0]) for request in run.call_args_list], commands.keys())
        self.assertEqual(area.counts, {"optional missing": 3, "update": 1})
        updates = [finding for finding in area.findings if finding.status == "update"]
        self.assertEqual(len(updates), 1)
        self.assertEqual((updates[0].context, updates[0].item, updates[0].observed, updates[0].candidate),
                         ("Qdrant", "Qdrant:latest (running container and local tag)", local, upstream))
        self.assertNotIn("RAG Qdrant", rendered(area))

    def test_selected_docker_services_compare_the_running_images_without_mutation(self):
        digest = lambda letter: "sha256:" + letter * 64
        receiver, collector, book = (digest(letter) for letter in "abc")
        receiver_pin, collector_pin, python_pin = (digest(letter) for letter in "ef0")
        base_layer, extra_layer = digest("1"), digest("2")
        installed_revision, published_revision = "3" * 64, "7" * 64
        self.write(docker_tools.CAPTURE_COMPOSE,
                   f"services:\n  receiver:\n    image: docker.io/library/python@{receiver_pin}\n")
        register_script = self.write(docker_tools.CAPTURE_REGISTER, "# trusted status script\n")
        self.write_json(docker_tools.CAPTURE_SETTINGS, {
            "compose_project": "amiga", "project_id": "capture-owner", "token": "private-token",
            "collector_image": f"otel/opentelemetry-collector-contrib@{collector_pin}", "config_id": installed_revision,
        })
        book_compose = self.write(docker_tools.BOOK_COMPOSE, "services: {}\n")
        self.write(docker_tools.BOOK_DOCKERFILE, f"FROM node:22 AS math\nFROM python:3.13@{python_pin}\n")
        commands = {}

        def row(letter, image, service, project, owner="", compose=None):
            return [letter * 12, "running", image, service, project, "False", owner,
                    str(compose.parent) if compose else "", str(compose) if compose else ""]

        rows = [
            row("a", "python", "receiver", "amiga", "capture-owner"),
            row("b", "otel/opentelemetry-collector-contrib", "collector", "amiga", "capture-owner"),
            row("c", book, "book-review", "amiga", compose=book_compose),
            row("e", "nginx:latest", "web", "unrelated"),
            row("f", "foreign-book-review", "book-review", "foreign", compose=Path("elsewhere/compose.yaml")),
            row("0", "python", "receiver", "amiga", "another-installation"),
        ]
        rows[2][-1] += f",{self.root / '.agent/tmp/book-review/8765/amiga/override.json'}"
        commands["docker", "context", "inspect", "--format", "{{.Endpoints.docker.Host}}"] = "unix:///var/run/docker.sock"
        commands["docker", "ps", "--all", "--format", docker_tools.SERVICE_FORMAT] = "\n".join(map(json.dumps, rows))
        commands["docker", "ps", "--format", "{{json .}}"] = ""
        commands["docker", "image", "ls", "--format", "{{json .}}", "qdrant/qdrant"] = ""
        inspect = ("docker", "container", "inspect", "--format", '[{{json .Image}},{{json .Config.Image}}]')
        configured = ("python:3.13", f"private.example/otel/opentelemetry-collector-contrib@{collector_pin}",
                      "amiga-book-review")
        for letter, image, reference in zip("abc", (receiver, collector, book), configured):
            commands[*inspect, letter * 12] = [image, reference]
            commands["docker", "image", "inspect", "--format", docker_tools.IMAGE_FORMAT, image] = [
                image, "linux", "amd64", None, [base_layer, extra_layer],
            ]
        capture_status = {
            "ready": True, "compose_project": "amiga", "project_id": "capture-owner",
            "config_id": installed_revision, "saved_config_id": installed_revision,
            "published_config_id": published_revision, "services": {"receiver": "running"},
        }
        commands[sys.executable, str(register_script), "status", "--project", str(self.root)] = capture_status
        book_base = ("docker", "image", "inspect", "--format", docker_tools.IMAGE_FORMAT,
                     f"docker.io/library/python@{python_pin}")
        commands[book_base] = [digest("8"), "linux", "amd64", None, [base_layer]]
        commands["docker", "manifest", "inspect", f"docker.io/library/python@{receiver_pin}"] = {
            "config": {"digest": digest("4")},
        }
        commands["docker", "manifest", "inspect", f"docker.io/otel/opentelemetry-collector-contrib@{collector_pin}"] = {
            "config": {"digest": collector},
        }
        buildx = ("docker", "buildx", "imagetools", "inspect", "--format", "{{json .Image}}")

        def run(command, **_):
            self.assertIn(tuple(command), commands)
            response = commands[tuple(command)]
            if isinstance(response, CommandFailed):
                raise response
            return response if isinstance(response, str) else json.dumps(response)

        def check_report(book_status="current", book_error=None):
            area = Area("Docker services")

            def application(target, probe, container, root, tracked):
                self.assertEqual((container, root, tracked), ("c" * 12, self.root, self.tracked))
                if book_error:
                    raise ProbeError(book_error)
                if book_status == "missing":
                    target.record("missing", "Book Review Python package fixture", declared="fixture==1.0")
                else:
                    target.record(book_status, "Book Review copied files",
                                  detail="copied application files differ from checkout")

            with (patch.dict(os.environ, {}, clear=True),
                  patch.object(docker_tools.shutil, "which", return_value="docker"),
                  patch.object(docker_tools, "check_application_contents", side_effect=application) as contents,
                  patch.object(self.probe, "run", side_effect=run), patch.object(self.probe, "http") as http):
                docker_tools.check_docker(area, self.probe, self.tracked)
            http.assert_not_called()
            self.assertEqual(contents.call_count, 1)
            return area

        area = check_report()
        self.assertEqual(area.counts, {"current": 3, "drift": 2, "optional missing": 1})
        findings = {finding.item: finding for finding in area.findings}
        self.assertEqual((findings["Receiver"].observed, findings["Receiver"].candidate), (receiver, digest("4")))
        revision = findings["Receiver code and configuration"]
        self.assertEqual((revision.observed, revision.candidate),
                         (f"sha256:{installed_revision}", f"sha256:{published_revision}"))
        result = rendered(area)
        self.assertEqual(result,
                         "  Update required\n"
                         "    Receiver\n"
                         "  Optional services unavailable\n"
                         "    Qdrant (no running container using an official Qdrant image)\n")
        self.assertNotIn("Book Review", result)
        self.assertNotIn("Requires changing project requirements", result)
        self.assertNotIn("Collector container is configured with", result)
        self.assertNotIn("private-token", result)
        self.assertNotIn("private.example", result)
        self.assertNotIn("nginx", result)
        self.assertNotIn("Docker Desktop", result)

        area = check_report(book_error="the running application could not be inspected")
        self.assertEqual(area.counts, {"current": 2, "drift": 2, "inconclusive": 1, "optional missing": 1})
        findings = {finding.item: finding for finding in area.findings}
        self.assertEqual(findings["Book Review application contents"].detail,
                         "the running application could not be inspected")

        # Docker's listing still has unpinned labels. Container inspection supplies the configured pins.
        commands[*inspect, "a" * 12] = [receiver, f"python:3.13@{python_pin}"]
        commands[*inspect, "b" * 12] = [collector, f"otel/opentelemetry-collector-contrib@{collector_pin}"]
        del commands["docker", "manifest", "inspect", f"docker.io/library/python@{receiver_pin}"]
        del commands["docker", "manifest", "inspect", f"docker.io/otel/opentelemetry-collector-contrib@{collector_pin}"]
        del commands["docker", "image", "inspect", "--format", docker_tools.IMAGE_FORMAT, receiver]
        del commands["docker", "image", "inspect", "--format", docker_tools.IMAGE_FORMAT, collector]
        capture_status["published_config_id"] = installed_revision
        commands[book_base] = CommandFailed(1, "No such image")
        commands[*buildx, f"docker.io/library/python@{python_pin}"] = CommandFailed(
            1, "unexpected status from HEAD request to registry-1.docker.io: 429 Too Many Requests private-token",
        )

        area = check_report(book_status="drift")
        self.assertEqual(area.counts, {"current": 2, "drift": 2, "inconclusive": 1, "optional missing": 1})
        findings = {finding.item: finding for finding in area.findings}
        self.assertEqual((findings["Receiver configured image"].observed, findings["Receiver configured image"].candidate),
                         (python_pin, receiver_pin))
        self.assertNotIn("Receiver code and configuration", findings)
        self.assertEqual(findings["Book Review copied files"].detail, "copied application files differ from checkout")
        self.assertEqual(findings["Receiver configured image"].detail,
                         "the running container was configured with a different image pin than the checkout")
        self.assertIn("Collector container is configured with the saved installation image pin.", area.notes)
        self.assertEqual(findings["Book Review Python base"].detail, "Docker Hub rate limit reached")
        output = StringIO()
        report = Report(output)
        report.write_area(area)
        report.finish()
        self.assertEqual(output.getvalue(),
                         "  Update required\n"
                         "    Receiver\n"
                         "    Book Review\n"
                         "  Could not check\n"
                         "    Book Review (Docker Hub rate limit reached)\n"
                         "  Optional services unavailable\n"
                         "    Qdrant (no running container using an official Qdrant image)\n"
                         "\nPartial report. See the checks that could not finish above.\n")
        self.assertNotIn("private-token", output.getvalue())

        area = check_report(book_status="missing")
        self.assertEqual(area.counts["missing"], 1)
        self.assertIn("  Update required\n    Receiver\n    Book Review\n  Could not check\n",
                      rendered(area))

        self.write(docker_tools.BOOK_DOCKERFILE, "FROM node:22 AS math\nFROM python:3.13-slim\n")
        commands[*buildx, "docker.io/library/python:3.13-slim"] = {
            "linux/amd64": {"os": "linux", "architecture": "amd64", "rootfs": {"diff_ids": [digest("5")]}},
            "linux/arm64": {"os": "linux", "architecture": "arm64", "rootfs": {"diff_ids": [base_layer]}},
        }
        area = check_report()
        findings = {finding.item: finding for finding in area.findings}
        self.assertEqual((findings["Book Review Python base"].status, findings["Book Review Python base"].declared),
                         ("update", "docker.io/library/python:3.13-slim"))

    def test_collector_compares_the_running_pin_with_the_saved_pin(self):
        docker = docker_tools
        installation_pin = "sha256:" + "a" * 64
        provisioning_pin = "sha256:" + "b" * 64
        image_id = "sha256:" + "c" * 64
        repository = "otel/opentelemetry-collector-contrib"
        self.write("tools/telemetry/compose_service.py", f'COLLECTOR_IMAGE = "{repository}@{provisioning_pin}"\n')
        self.write_json(docker.CAPTURE_SETTINGS, {
            "compose_project": "amiga", "project_id": "owner",
            "collector_image": f"{repository}@{installation_pin}",
        })
        rows = [("a" * 12, "running", "collector", "amiga", "owner", "", "")]

        def check(running_pin):
            area = Area("Docker services", summarize=docker.summarize_docker)
            with patch.object(docker, "container_image", return_value=(image_id, f"{repository}@{running_pin}")):
                docker.check_docker_service(area, "Collector", docker.check_selected_service, self.probe,
                                            self.tracked, "collector", rows)
            return area

        current = check(installation_pin)
        self.assertEqual(current.counts, {"current": 1})
        self.assertEqual(rendered(current), "  No updates found.\n")

        drift = check(provisioning_pin)
        self.assertEqual(drift.counts, {"drift": 1})
        self.assertEqual(rendered(drift), "  Update required\n    Collector\n")
        finding, = drift.findings
        self.assertEqual((finding.item, finding.observed, finding.candidate),
                         ("Collector configured image", provisioning_pin, installation_pin))

    def test_pinned_python_base_uses_registry_if_local_platform_differs(self):
        digest = lambda letter: "sha256:" + letter * 64
        reference = f"docker.io/library/python@{digest('1')}"
        local = [digest("2"), "linux", "arm64", "v8", [digest("3")]]
        remote = {"os": "linux", "architecture": "amd64", "rootfs": {"diff_ids": [digest("4")]}}
        with patch.object(self.probe, "run", side_effect=map(json.dumps, [local, remote])) as run:
            layers = docker_tools.base_layers(self.probe, reference, {"Os": "linux", "Architecture": "amd64"})
        self.assertEqual(layers, [digest("4")])
        self.assertEqual(run.call_args_list, [
            call(["docker", "image", "inspect", "--format", docker_tools.IMAGE_FORMAT, reference]),
            call(["docker", "buildx", "imagetools", "inspect", "--format", "{{json .Image}}", reference], timeout=16),
        ])

    def test_receiver_revision_rejects_malformed_hashes_and_different_installation(self):
        script = self.write(docker_tools.CAPTURE_REGISTER, "# trusted status script\n")
        revision = "a" * 64
        settings = {"compose_project": "amiga", "project_id": "capture-owner", "config_id": revision}
        report = {
            "ready": True, "compose_project": "amiga", "project_id": "capture-owner", "config_id": revision,
            "saved_config_id": revision, "published_config_id": "b" * 64, "services": {"receiver": "running"},
        }
        for field, invalid in (("saved_config_id", True), ("published_config_id", "private-token"),
                               ("project_id", "another-project"), ("config_id", "c" * 64)):
            with self.subTest(field=field):
                area = Area("Docker services")
                with patch.object(self.probe, "run", return_value=json.dumps({**report, field: invalid})) as run:
                    docker_tools.check_receiver_revision(area, self.probe, self.tracked, settings)
                run.assert_called_once_with([sys.executable, str(script), "status", "--project", str(self.root)])
                self.assertEqual(area.counts, {"inconclusive": 1})
                self.assertNotIn("private-token", rendered(area))

    def test_collector_rejects_untrusted_configured_image_before_registry_lookup(self):
        docker = docker_tools
        self.write_json(docker.CAPTURE_SETTINGS, {
            "compose_project": "amiga", "project_id": "owner",
            "collector_image": "private.example/otel/opentelemetry-collector-contrib:latest",
        })
        area = Area("Docker services")
        rows = [("a" * 12, "running", "collector", "amiga", "owner", "", "")]
        with (patch.object(docker, "container_image", return_value=("sha256:" + "b" * 64, "collector")),
              patch.object(self.probe, "run") as run):
            docker.check_selected_service(area, self.probe, self.tracked, "collector", rows)
        run.assert_not_called()
        self.assertIn("Collector (the deployment does not declare a supported official image reference)", rendered(area))
        self.assertNotIn("private.example", rendered(area))
