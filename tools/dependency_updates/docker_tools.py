"""Compare selected service images using local Docker and official registry metadata."""

import ast
from collections import defaultdict
from dataclasses import replace
import json
import os
from pathlib import Path
import re
import shutil
import sys

from .app_contents import BOOK_DOCKERFILE, RAG_DOCKERFILE, check_application_contents
from .common import Area, CommandFailed, DATA_ERRORS, ProbeError, report_text


QDRANT = "qdrant/qdrant"
RAG_SETUP = ".agents/references/developer-setup.md#domain-hardware-rag-setup-rag"
DIGEST = re.compile(r"sha256:[a-f0-9]{64}")
REVISION = re.compile(r"[a-f0-9]{64}")
CONTAINER_ID = re.compile(r"[a-f0-9]{12,64}")
COMPOSE_PROJECT = re.compile(r"[a-z0-9][a-z0-9_-]*")
CAPTURE_SETTINGS = ".agent/tools/workflow-capture/compose-settings.json"
CAPTURE_COMPOSE = "tools/telemetry/compose.yaml"
CAPTURE_PROVISION = "tools/telemetry/compose_service.py"
CAPTURE_REGISTER = "tools/telemetry/register.py"
BOOK_COMPOSE = "tools/bootstrap/book-to-markdown/compose.yaml"
RAG_COMPOSE = "docker-compose.yml"
PYTHON_IMAGE = "library/python"
COLLECTOR_IMAGE = "otel/opentelemetry-collector-contrib"
SERVICE_NAMES = {"receiver": "Receiver", "collector": "Collector", "book-review": "Book Review", "rag": "RAG Qdrant"}
SERVICE_FORMAT = "[{{json .ID}},{{json .State}},{{json .Image}}," + ",".join(
    '{{json (.Label "' + label + '")}}' for label in (
        "com.docker.compose.service", "com.docker.compose.project", "com.docker.compose.oneoff",
        "amiga.capture.project", "com.docker.compose.project.working_dir", "com.docker.compose.project.config_files",
    )
) + "]"
IMAGE_FORMAT = '[{{json .Id}},{{json .Os}},{{json .Architecture}},{{json (index . "Variant")}},{{json .RootFS.Layers}}]'
CONTAINER_IMAGE_FORMAT = '[{{json .Image}},{{json .Config.Image}}]'


def canonical_qdrant(value):
    name = re.sub(r"^(?:(?:index\.)?docker\.io/)?", "", value, count=1)
    if re.fullmatch(r"qdrant/qdrant(?::[\w][\w.-]{0,127}|@sha256:[a-f0-9]{64})?", name):
        return name if name != QDRANT else f"{name}:latest"
    return None


def qdrant_targets(probe):
    seen = defaultdict(lambda: defaultdict(set))
    containers = probe.run(["docker", "ps", "--format", "{{json .}}"])
    for line in containers.splitlines():
        container = json.loads(line)
        image = canonical_qdrant(container["Image"])
        if image:
            container_id = container["ID"]
            if not CONTAINER_ID.fullmatch(container_id):
                raise ProbeError("Docker returned an invalid container identifier")
            image_id = probe.run(["docker", "container", "inspect", "--format", "{{.Image}}", container_id])
            seen[image_id][image].add("running container")
    images = probe.run(["docker", "image", "ls", "--format", "{{json .}}", QDRANT])
    for line in images.splitlines():
        row = json.loads(line)
        image = canonical_qdrant(f'{row["Repository"]}:{row["Tag"]}')
        if image:
            image_id = probe.run(["docker", "image", "inspect", "--format", "{{.Id}}", image])
            seen[image_id][image].add("local tag")
    return seen


def registry_json(probe, command):
    try:
        return json.loads(probe.run(command, timeout=16))
    except CommandFailed as error:
        if re.search(r"\b(?:toomanyrequests|429\s+too many requests|(?:http|status(?: code)?):?\s+429)\b",
                     error.stderr, re.IGNORECASE):
            raise ProbeError("Docker Hub rate limit reached") from None
        raise ProbeError("could not read registry image metadata") from None


def upstream_image_id(probe, ref, info):
    def manifest(reference):
        return registry_json(probe, ["docker", "manifest", "inspect", reference])

    remote = manifest(ref)
    if "manifests" in remote:
        candidates = [
            row["digest"] for row in remote["manifests"] if row.get("platform", {}).get("os") == info["Os"]
            and row["platform"].get("architecture") == info["Architecture"]
            and (not info.get("Variant") or row["platform"].get("variant") == info["Variant"])
        ]
        if len(candidates) != 1 or not DIGEST.fullmatch(candidates[0]):
            raise ProbeError("the official image tag does not identify one matching platform image")
        repository = ref.split("@", 1)[0].split(":", 1)[0]
        remote = manifest(f"{repository}@{candidates[0]}")
    latest = remote["config"]["digest"]
    if not DIGEST.fullmatch(latest):
        raise ProbeError("the official image manifest did not provide a valid configuration digest")
    return latest


def check_qdrant(area, probe):
    source = "Docker Hub qdrant/qdrant image manifests"
    targets = qdrant_targets(probe)
    if not any("running container" in locations for refs in targets.values() for locations in refs.values()):
        area.record("optional missing", "Qdrant", observed="no running container using an official Qdrant image",
                    source=RAG_SETUP, detail="shared RAG service")
    cache = {}
    for image_id, refs in sorted(targets.items()):
        if not DIGEST.fullmatch(image_id):
            area.incomplete("Qdrant image", source, "Docker returned an invalid local image identifier")
            continue
        try:
            info = json.loads(probe.run(["docker", "image", "inspect", "--format", "{{json .}}", image_id]))
            if info["Id"] != image_id:
                raise ProbeError("Docker returned a different local image identifier")
        except DATA_ERRORS as error:
            area.incomplete("Qdrant image", source,
                            error if isinstance(error, ProbeError) else "invalid Docker image metadata",
                            observed=image_id)
            continue
        for ref, locations in sorted(refs.items()):
            label = ref.removeprefix("qdrant/qdrant")
            if label.startswith("@sha256:"):
                label = "@" + label[8:20]
            running = "running container" in locations
            local = "running container and local tag" if len(locations) == 2 else next(iter(locations))
            item = f"Qdrant{label} ({local})"
            try:
                key = ref, info["Os"], info["Architecture"], info.get("Variant")
                if key not in cache:
                    try:
                        cache[key] = upstream_image_id(probe, ref, info)
                    except DATA_ERRORS as error:
                        cache[key] = (error if isinstance(error, ProbeError)
                                      else ProbeError("invalid Qdrant registry manifest"))
                latest = cache[key]
                if isinstance(latest, ProbeError):
                    raise latest
                if latest == image_id:
                    area.record("current", item)
                else:
                    action = ("review the selected database image before recreating the service"
                              if running else "review the registry image before refreshing the local tag")
                    area.record("drift" if "@" in ref else "update", item, observed=image_id, declared=ref,
                                candidate=latest, source=source, detail=action)
            except DATA_ERRORS as error:
                area.incomplete(item, source,
                                error if isinstance(error, ProbeError) else "invalid image platform data",
                                observed=image_id, declared=ref)


def selected_services(probe):
    rows = probe.run(["docker", "ps", "--all", "--format", SERVICE_FORMAT])
    services = defaultdict(list)
    for line in rows.splitlines():
        container, state, image, service, project, oneoff, capture_id, workdir, files = json.loads(line)
        if service in SERVICE_NAMES and oneoff == "False" and COMPOSE_PROJECT.fullmatch(project):
            services[service].append((container, state, image, project, capture_id, workdir, files))
    return services


def trusted_path(root, tracked, path):
    resolved = (root / path).resolve()
    if path not in tracked or not resolved.is_relative_to(root):
        raise ProbeError("the deployment source is unavailable in the expected tracked checkout")
    return resolved


def trusted_text(root, tracked, path):
    return trusted_path(root, tracked, path).read_text(encoding="utf-8")


def image_reference(value, repository):
    tag = r"[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}"
    digest = DIGEST.pattern
    names = [repository, repository.removeprefix("library/")]
    name = "(?:" + "|".join(re.escape(part) for part in dict.fromkeys(names)) + ")"
    match = re.fullmatch(rf"(?:(?:index\.)?docker\.io/)?{name}(?::({tag}))?(?:@({digest}))?", value)
    if not match or not any(match.groups()):
        raise ProbeError("the deployment does not declare a supported official image reference")
    tag, digest = match.groups()
    return f"docker.io/{repository}" + (f"@{digest}" if digest else f":{tag}")


def container_image(probe, container):
    if not CONTAINER_ID.fullmatch(container):
        raise ProbeError("Docker returned an invalid container identifier")
    image, reference = json.loads(probe.run(["docker", "container", "inspect", "--format", CONTAINER_IMAGE_FORMAT, container]))
    if not DIGEST.fullmatch(image):
        raise ProbeError("Docker returned an invalid running image identifier")
    return image, reference


def image_info(probe, reference):
    image_id, os_name, architecture, variant, layers = json.loads(
        probe.run(["docker", "image", "inspect", "--format", IMAGE_FORMAT, reference])
    )
    if not DIGEST.fullmatch(image_id) or (DIGEST.fullmatch(reference) and image_id != reference):
        raise ProbeError("Docker returned a different running image identifier")
    return {"Id": image_id, "Os": os_name, "Architecture": architecture, "Variant": variant, "Layers": layers}


def source_pin(area, probe, service, track, image, configured, settings):
    item = SERVICE_NAMES[service]
    if service == "receiver":
        source = CAPTURE_COMPOSE
        text = trusted_text(probe.root, track, source)
        match = re.search(r"(?m)^  receiver:[ \t]*\n    image:[ \t]+(\S+)[ \t]*$", text)
        if not match:
            raise ProbeError("the tracked capture Compose file does not declare a Receiver image")
        repository, pin_source = PYTHON_IMAGE, "checkout"
        desired = image_reference(match[1], repository)
        detail = "running image differs from the checkout pin. Review the capture upgrade"
    else:
        source = CAPTURE_SETTINGS
        repository, pin_source = COLLECTOR_IMAGE, "saved installation"
        desired = image_reference(settings["collector_image"], repository)
        detail = "running image differs from the installed configuration. Review the capture installation"

    try:
        actual = image_reference(configured, repository) if isinstance(configured, str) else ""
    except ProbeError:
        actual = ""
    if "@" in actual and "@" in desired:
        if actual == desired:
            area.record("current", f"{item} configured image")
            area.notes.append(f"{item} container is configured with the {pin_source} image pin.")
        else:
            area.record("drift", f"{item} configured image", observed=actual.split("@", 1)[1],
                        candidate=desired.split("@", 1)[1], source=source,
                        detail=f"the running container was configured with a different image pin than the {pin_source}")
    else:
        check_registry_image(area, probe, item, image, desired, source, detail)

    if service == "collector":
        source = CAPTURE_PROVISION
        tree = ast.parse(trusted_text(probe.root, track, source))
        value = next((node.value for node in tree.body if isinstance(node, ast.Assign)
                      and any(isinstance(target, ast.Name) and target.id == "COLLECTOR_IMAGE"
                              for target in node.targets)), None)
        if not isinstance(value, ast.Constant) or not isinstance(value.value, str):
            raise ProbeError("the capture provisioner does not declare a Collector image")
        default = image_reference(value.value, COLLECTOR_IMAGE)
        if default != desired:
            area.record("drift", "Collector provisioning default", observed=desired.split("@")[-1],
                        candidate=default.split("@")[-1], source=source,
                        detail="the current installation retains its saved pin. The checkout default applies to new installations")


def check_registry_image(area, probe, item, image, reference, source, detail):
    try:
        info = image_info(probe, image)
        expected = upstream_image_id(probe, reference, info)
    except DATA_ERRORS as error:
        area.incomplete(item, source, error if isinstance(error, ProbeError) else "invalid Docker image metadata",
                        observed=image, declared=reference)
        return
    if image == expected:
        area.record("current", item)
    else:
        area.record("drift" if "@" in reference else "update", item, observed=image, candidate=expected,
                    source=source, declared=reference, detail=detail)


def check_receiver_revision(area, probe, tracked, settings):
    item = "Receiver code and configuration"
    try:
        script = trusted_path(probe.root, tracked, CAPTURE_REGISTER)
        report = json.loads(probe.run([sys.executable, str(script), "status", "--project", str(probe.root)]))
        saved = report["saved_config_id"]
        published = report["published_config_id"]
        if not all(isinstance(value, str) and REVISION.fullmatch(value) for value in (saved, published)):
            raise ProbeError("the capture status did not return valid revisions")
        if (report.get("ready") is not True or report["services"]["receiver"] != "running"
                or report["compose_project"] != settings["compose_project"]
                or report["project_id"] != settings["project_id"]
                or report["config_id"] != saved or saved != settings["config_id"]):
            raise ProbeError("the capture status does not identify the selected running Receiver revision")
    except DATA_ERRORS as error:
        area.incomplete(item, CAPTURE_REGISTER, error if isinstance(error, ProbeError)
                        else "invalid capture installation status")
        return
    if saved == published:
        area.record("current", item)
    else:
        area.record("drift", item, observed=f"sha256:{saved}", candidate=f"sha256:{published}",
                    source=CAPTURE_REGISTER,
                    detail="the running capture installation uses an older or different revision. Review the capture upgrade")


def rag_checkout(probe):
    executable = shutil.which("rag_qdrant")
    if executable:
        binary = Path(executable).absolute()
        if binary.parent.name == "bin" and binary.parent.parent.name == "rag-qdrant":
            root = binary.parent.parent.parent.resolve()
            paths = probe.run(["git", "-c", "core.fsmonitor=false", "ls-files", "-z"], cwd=root)
            tracked = set(paths.split("\0"))
            if {RAG_COMPOSE, RAG_DOCKERFILE} <= tracked:
                return root, tracked
    raise ProbeError("put the shared RAG checkout's rag-qdrant/bin on PATH to identify its Dockerfile")


def valid_layers(layers):
    return isinstance(layers, list) and layers and all(isinstance(layer, str) and DIGEST.fullmatch(layer) for layer in layers)


def base_layers(probe, reference, info):
    variant = info.get("Variant")
    if "@" in reference:
        try:
            local = image_info(probe, reference)
        except DATA_ERRORS:
            pass
        else:
            if (local["Os"] == info["Os"] and local["Architecture"] == info["Architecture"]
                    and (local["Variant"] or "") == (variant or "") and valid_layers(local["Layers"])):
                return local["Layers"]
    metadata = registry_json(probe, ["docker", "buildx", "imagetools", "inspect", "--format", "{{json .Image}}", reference])
    platform = f'{info["Os"]}/{info["Architecture"]}'
    if "rootfs" not in metadata:
        keys = [key for key in metadata if key == platform or key.startswith(f"{platform}/")]
        if variant:
            keys = [key for key in keys if key == f"{platform}/{variant}"]
        if len(keys) != 1:
            raise ProbeError("the Python base image does not identify one matching platform")
        metadata = metadata[keys[0]]
    if (metadata["os"] != info["Os"] or metadata["architecture"] != info["Architecture"]
            or (variant and metadata.get("variant") != variant)):
        raise ProbeError("the registry returned a different Python base image platform")
    layers = metadata["rootfs"]["diff_ids"]
    if not valid_layers(layers):
        raise ProbeError("the registry did not provide valid Python base layers")
    return layers


def check_python_base(area, probe, item, image, root, tracked, dockerfile):
    item = f"{item} Python base"
    base = None
    try:
        bases = re.findall(r"(?im)^[ \t]*FROM[ \t]+(\S+)", trusted_text(root, tracked, dockerfile))
        if not bases:
            raise ProbeError("the Dockerfile does not declare a supported final base image")
        base = image_reference(bases[-1], PYTHON_IMAGE)
        info = image_info(probe, image)
        layers = info["Layers"]
        if not valid_layers(layers):
            raise ProbeError("Docker did not return valid layers for the running image")
        desired = base_layers(probe, base, info)
    except DATA_ERRORS as error:
        area.incomplete(item, dockerfile, error if isinstance(error, ProbeError) else "invalid Docker base metadata",
                        declared=base)
        return
    if layers[:len(desired)] == desired:
        area.record("current", item)
    else:
        area.record("drift" if "@" in base else "update", item, observed=image,
                    source=dockerfile, declared=base,
                    detail="running image layers differ from the Dockerfile base. Test a rebuild before deployment")


def check_selected_service(area, probe, tracked, service, rows):
    item = SERVICE_NAMES[service]
    source = {
        "receiver": CAPTURE_COMPOSE, "collector": CAPTURE_SETTINGS,
        "book-review": BOOK_COMPOSE, "rag": RAG_SETUP,
    }[service]
    try:
        if not rows:
            area.record("optional missing", item, observed="no installed Compose service", source=source)
            return
        if service in {"receiver", "collector"}:
            settings_path = probe.root / CAPTURE_SETTINGS
            if not settings_path.resolve().is_relative_to(probe.root):
                raise ProbeError("the capture settings path is outside this checkout")
            settings = probe.json(CAPTURE_SETTINGS)
            rows = [row for row in rows if row[3:5] == (settings["compose_project"], settings["project_id"])]
        else:
            root, tracked = rag_checkout(probe) if service == "rag" else (probe.root, tracked)
            compose = RAG_COMPOSE if service == "rag" else BOOK_COMPOSE
            trusted_text(root, tracked, compose)
            # Compare labels with known paths without using them as filesystem inputs.
            expected = root / compose
            rows = [row for row in rows if Path(row[5]) == expected.parent
                    and Path(row[6].split(",", 1)[0]) == expected]
        running = [row for row in rows if row[1] == "running"]
        if not rows or len(running) > 1:
            raise ProbeError("Docker does not identify one service from the expected installation")
        if not running:
            area.record("optional missing", item, observed="service is stopped", source=source)
            return
        container, _, _, project, *_ = running[0]
        image_id, configured = container_image(probe, container)
        if service in {"receiver", "collector"}:
            if service == "receiver":
                check_receiver_revision(area, probe, tracked, settings)
            source_pin(area, probe, service, tracked, image_id, configured, settings)
        else:
            reference = f"{project}-{service}"
            if configured not in {reference, f"{reference}:latest"}:
                raise ProbeError("the container was not configured with the expected Compose image name")
            dockerfile = RAG_DOCKERFILE if service == "rag" else BOOK_DOCKERFILE
            try:
                check_application_contents(area, probe, container, service, root, tracked)
            except DATA_ERRORS as error:
                area.incomplete(f"{item} application contents", dockerfile,
                                error if isinstance(error, ProbeError) else "invalid application metadata")
            check_python_base(area, probe, item, image_id, root, tracked, dockerfile)
    except (*DATA_ERRORS, SyntaxError) as error:
        area.incomplete(item, source, error if isinstance(error, ProbeError)
                        else "invalid or unavailable Docker deployment metadata")


def summarize_docker(findings, style):
    if not findings:
        return ["  No updates found."]

    updates = {}
    incomplete = defaultdict(set)
    optional = defaultdict(set)
    for finding in findings:
        service = report_text(finding.context or finding.item)
        if finding.status == "inconclusive":
            incomplete[service].add(report_text(finding.detail))
        elif finding.status == "optional missing":
            optional[service].add(report_text(finding.observed))
        else:
            updates[service] = ()

    lines = []
    for group, heading, color in (
        (updates, "Update required", "33"),
        (incomplete, "Could not check", "31"),
        (optional, "Optional services unavailable", "33"),
    ):
        if group:
            lines.append(f"  {style(heading, color)}")
        for service, reasons in group.items():
            reason = ", ".join(sorted(reasons))
            detail = f" ({reason})" if reason else ""
            lines.append(f"    {service}{detail}")
    return lines


def check_docker_service(area, name, check, *args):
    service = Area(name, progress=area.progress)
    try:
        check(service, *args)
    finally:
        area.counts.update(service.counts)
        area.findings.extend(replace(finding, context=name) for finding in service.findings)
        area.notes.extend(service.notes)


def check_docker(area, probe, tracked):
    area.summarize = summarize_docker
    if shutil.which("docker") is None:
        area.record("optional missing", "Docker", observed="not on PATH", source=RAG_SETUP,
                    detail="selected Compose services")
        return
    try:
        endpoint = os.environ.get("DOCKER_HOST") if not os.environ.get("DOCKER_CONTEXT") else None
        if not endpoint:
            endpoint = probe.run(["docker", "context", "inspect", "--format", "{{.Endpoints.docker.Host}}"])
        if not endpoint.startswith(("npipe:////./pipe/", "unix:///")):
            raise ProbeError("the selected Docker context does not identify a local daemon")
        services = selected_services(probe)
    except DATA_ERRORS as error:
        area.incomplete("Docker daemon", RAG_SETUP,
                        error if isinstance(error, ProbeError) else "Docker did not return usable daemon metadata")
        return
    for service, name in SERVICE_NAMES.items():
        check_docker_service(area, name, check_selected_service, probe, tracked, service, services[service])
    try:
        check_docker_service(area, "Qdrant", check_qdrant, probe)
    except DATA_ERRORS as error:
        area.incomplete("Qdrant Docker image", RAG_SETUP,
                        error if isinstance(error, ProbeError) else "invalid Docker container or image metadata",
                        context="Qdrant")
