"""Compare the copied inputs and declared packages of two local Compose builds."""

from collections import defaultdict
from dataclasses import dataclass
from fnmatch import fnmatchcase
from hashlib import sha256
import json
import os
from pathlib import Path, PurePosixPath
import posixpath
import re
import stat

from .common import DATA_ERRORS, ProbeError
from .python_packages import packaging_api


BOOK = "tools/bootstrap/book-to-markdown"
CONVERSION = "tools/bootstrap/conversion"
PDF = "tools/bootstrap/pdf-to-markdown"
RAG = "rag-qdrant"
BOOK_DOCKERFILE = f"{BOOK}/Dockerfile"
RAG_DOCKERFILE = f"{RAG}/Dockerfile"
BOOK_REQUIREMENTS = f"{BOOK}/requirements.txt"
PDF_REQUIREMENTS = f"{PDF}/requirements.txt"
CONVERSION_REQUIREMENTS = f"{CONVERSION}/requirements.txt"
KATEX_MANIFEST = f"/app/{BOOK}/node_modules/katex/package.json"
VERSION = re.compile(r"[A-Za-z0-9][A-Za-z0-9.!+_-]{0,127}")
NPM_PIN = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+")


@dataclass(frozen=True)
class Build:
    name: str
    dockerfile: str
    ignore: str
    install_roots: tuple[str, ...]
    requirement_files: tuple[str, ...]
    scripts: tuple[str, ...]
    trees: tuple[tuple[str, str, bool], ...]
    excluded_names: tuple[str, ...]
    container_root: str
    checkout_prefix: str
    copy_lines: tuple[str, ...]
    ignore_lines: str

    def destination(self, path):
        return f"{self.container_root}/{path.removeprefix(self.checkout_prefix)}"

    def checkout_path(self, destination):
        return self.checkout_prefix + destination.removeprefix(f"{self.container_root}/")


# A Docker ignore exception for a directory applies to its descendants. The
# COPY patterns and any later ignore rules set the remaining restrictions.
BUILDS = {
    "book-review": Build(
        name="Book Review",
        dockerfile=BOOK_DOCKERFILE,
        ignore=f"{BOOK_DOCKERFILE}.dockerignore",
        install_roots=(BOOK_REQUIREMENTS, PDF_REQUIREMENTS),
        requirement_files=(BOOK_REQUIREMENTS, PDF_REQUIREMENTS, CONVERSION_REQUIREMENTS),
        scripts=(f"{BOOK}/book_review.py", f"{BOOK}/container-entrypoint.py"),
        trees=((f"{BOOK}/review", "*", True), (f"{BOOK}/prompts", "*", True),
               (CONVERSION, "*.py", False), (f"{PDF}/common", "*", True)),
        excluded_names=("__pycache__", ".env*", "auth.json"),
        container_root="/app",
        checkout_prefix="",
        copy_lines=(
            "WORKDIR /assets",
            "COPY book-to-markdown/package.json book-to-markdown/package-lock.json ./",
            "WORKDIR /app",
            f"COPY book-to-markdown/requirements.txt {BOOK_REQUIREMENTS}",
            f"COPY conversion/requirements.txt {CONVERSION_REQUIREMENTS}",
            f"COPY pdf-to-markdown/requirements.txt {PDF_REQUIREMENTS}",
            f"COPY book-to-markdown/book_review.py book-to-markdown/container-entrypoint.py {BOOK}/",
            f"COPY book-to-markdown/review/ {BOOK}/review/",
            f"COPY book-to-markdown/prompts/ {BOOK}/prompts/",
            f"COPY conversion/*.py {CONVERSION}/",
            f"COPY pdf-to-markdown/common/ {PDF}/common/",
            f"COPY --from=math /assets/node_modules {BOOK}/node_modules",
        ),
        ignore_lines="""
            **
            !/book-to-markdown/
            !/book-to-markdown/Dockerfile
            !/book-to-markdown/Dockerfile.dockerignore
            !/book-to-markdown/book_review.py
            !/book-to-markdown/container-entrypoint.py
            !/book-to-markdown/package.json
            !/book-to-markdown/package-lock.json
            !/book-to-markdown/requirements.txt
            !/book-to-markdown/review/
            !/book-to-markdown/review/**
            !/book-to-markdown/prompts/
            !/book-to-markdown/prompts/**
            !/conversion/
            !/conversion/*.py
            !/conversion/requirements.txt
            !/pdf-to-markdown/
            !/pdf-to-markdown/requirements.txt
            !/pdf-to-markdown/common/
            !/pdf-to-markdown/common/*.py
            **/__pycache__
            **/.env*
            **/auth.json
        """,
    ),
    "rag": Build(
        name="RAG Qdrant",
        dockerfile=RAG_DOCKERFILE,
        ignore=".dockerignore",
        install_roots=(f"{RAG}/requirements.txt",),
        requirement_files=(f"{RAG}/requirements.txt",),
        scripts=(),
        trees=((f"{RAG}/rag_qdrant", "*", True),),
        excluded_names=(),
        container_root="/opt/rag",
        checkout_prefix=f"{RAG}/",
        copy_lines=("WORKDIR /opt/rag", "COPY rag-qdrant/requirements.txt .",
                    "COPY rag-qdrant/rag_qdrant ./rag_qdrant"),
        ignore_lines="""
            **
            !rag-qdrant/
            !rag-qdrant/Dockerfile
            !rag-qdrant/requirements.txt
            !rag-qdrant/rag_qdrant/
            !rag-qdrant/rag_qdrant/**/*.py
        """,
    ),
}

# Executed with the selected service's isolated Python interpreter. Extra files
# are identified by name; only the expected, regular build inputs are hashed.
CONTAINER_PROBE = r"""
from fnmatch import fnmatchcase
from hashlib import sha256
from importlib.metadata import distributions
import json
import os
from pathlib import Path
import re
import stat
import sys
import sysconfig

query = json.load(sys.stdin)

def excluded(name):
    return any(fnmatchcase(name, pattern) for pattern in query["excluded_names"])

def regular(path):
    if any(parent.is_symlink() for parent in path.parents):
        raise ValueError()
    try:
        mode = path.lstat().st_mode
    except FileNotFoundError:
        return False
    if not stat.S_ISREG(mode):
        raise ValueError()
    return True

def read(path, limit):
    with path.open("rb") as source:
        content = source.read(limit + 1)
    if len(content) > limit:
        raise ValueError()
    return content

def fail_walk(_):
    raise ValueError()

def files():
    result = {}
    expected = set(query["files"]["expected"])
    size = 0

    def add(path):
        nonlocal size
        if len(result) >= 1024:
            raise ValueError()
        if regular(path):
            name = path.as_posix()
            result[name] = None
            if name in expected:
                content = read(path, min(4 * 1024 * 1024, 32 * 1024 * 1024 - size))
                size += len(content)
                result[name] = sha256(content).hexdigest()

    for path in query["files"]["literals"]:
        add(Path(path))
    visited = 0
    for folder, include, recursive in query["files"]["trees"]:
        directory = Path(folder)
        if directory.is_symlink() or any(parent.is_symlink() for parent in directory.parents):
            raise ValueError()
        if not directory.exists():
            continue
        if not directory.is_dir():
            raise ValueError()
        for root, dirs, names in os.walk(directory, onerror=fail_walk):
            visited += 1
            if visited > 1024:
                raise ValueError()
            dirs[:] = [name for name in dirs if recursive and not excluded(name)]
            if any((Path(root) / name).is_symlink() for name in dirs):
                raise ValueError()
            for name in names:
                if fnmatchcase(name, include) and not excluded(name):
                    add(Path(root) / name)
    return result

def python_versions():
    wanted = set(query["python"])
    paths = list(dict.fromkeys(sysconfig.get_path(key) for key in ("purelib", "platlib")))
    result = []
    for distribution in distributions(path=paths):
        name = distribution.metadata["Name"]
        if name is not None:
            name = re.sub(r"[-_.]+", "-", name).lower()
            if name in wanted:
                result.append((name, distribution.version))
    return result

def katex_version():
    path = Path(query["katex"])
    if not regular(path):
        return []
    return [json.loads(read(path, 128 * 1024))["version"]]

result = {}
for name, read_section in (("files", files), ("python", python_versions), ("katex", katex_version)):
    if query[name]:
        try:
            result[name] = read_section()
        except (OSError, ValueError, LookupError, TypeError):
            result[name] = None
print(json.dumps(result))
"""


def read_tracked(root, tracked, path):
    candidate = root / path
    if path not in tracked or candidate.resolve() != candidate:
        raise ProbeError("a required build input is untracked or uses an unsupported symbolic link")
    return candidate.read_bytes()


def instructions(source):
    lines = re.sub(r"\\\s*\n", " ", source).splitlines()
    return [" ".join(line.split()) for line in lines if line.strip() and not line.lstrip().startswith("#")]


def ignore_rules(source):
    return [line.strip() for line in source.splitlines() if line.strip() and not line.startswith("#")]


def excluded(name, patterns):
    return any(fnmatchcase(name, pattern) for pattern in patterns)


def copied_path(path, folder, pattern, recursive, excluded_names):
    relative = path.removeprefix(folder + "/")
    parts = PurePosixPath(relative).parts
    return (relative != path and parts and (recursive or len(parts) == 1) and fnmatchcase(parts[-1], pattern)
            and not any(excluded(part, excluded_names) for part in parts))


def checkout_tree_files(build, root):
    def fail_walk(error):
        raise error

    visited = 0
    for folder, include, recursive in build.trees:
        directory = root / folder
        if directory.resolve() != directory:
            raise ProbeError("a copied build directory uses an unsupported filesystem link")
        try:
            mode = directory.stat().st_mode
        except FileNotFoundError:
            continue
        if not stat.S_ISDIR(mode):
            raise ProbeError("a copied build directory is not a directory")
        for location, dirs, names in os.walk(directory, onerror=fail_walk):
            visited += 1
            if visited > 1024:
                raise ProbeError("the checkout exceeds the copied directory limit")
            location = Path(location)
            dirs[:] = [name for name in dirs if recursive and not excluded(name, build.excluded_names)]
            if any(path.resolve() != path for path in (location / name for name in dirs)):
                raise ProbeError("a copied build directory uses an unsupported filesystem link")
            for name in names:
                if fnmatchcase(name, include) and not excluded(name, build.excluded_names):
                    path = location / name
                    if not stat.S_ISREG(path.lstat().st_mode):
                        raise ProbeError("a copied build input is not a regular file")
                    yield path


def source_inputs(build, root, tracked, dockerfile):
    copies = tuple(line for line in dockerfile if line.split()[0].upper() in {"COPY", "WORKDIR", "ADD"})
    ignore = read_tracked(root, tracked, build.ignore).decode("utf-8")
    if copies != build.copy_lines or ignore_rules(ignore) != ignore_rules(build.ignore_lines):
        raise ProbeError("the Dockerfile or Docker ignore rules changed the supported copy layout")
    if (root / f"{build.dockerfile}.dockerignore").exists() and build.ignore != f"{build.dockerfile}.dockerignore":
        raise ProbeError("a Dockerfile-specific ignore file overrides the supported copy layout")
    literals = build.scripts + build.requirement_files
    expected = {}
    size = 0

    def add(path, content):
        nonlocal size
        size += len(content)
        if len(expected) >= 1024 or len(content) > 4 * 1024 * 1024 or size > 32 * 1024 * 1024:
            raise ProbeError("the checkout exceeds the copied file inventory limits")
        expected[build.destination(path)] = sha256(content).hexdigest()

    for path in literals:
        add(path, read_tracked(root, tracked, path))
    for source in checkout_tree_files(build, root):
        with source.open("rb") as file:
            content = file.read(min(4 * 1024 * 1024, 32 * 1024 * 1024 - size) + 1)
        add(source.relative_to(root).as_posix(), content)
    query = {
        "expected": sorted(expected),
        "literals": [build.destination(path) for path in literals],
        "trees": [(build.destination(path), pattern, recursive) for path, pattern, recursive in build.trees],
    }
    return expected, query


def python_declarations(build, root, tracked, dockerfile):
    Requirement, normalize, Version = packaging_api()
    declarations = defaultdict(list)

    def declare(line):
        try:
            requirement = Requirement(line)
        except ValueError:
            raise ProbeError("a Python requirement uses unsupported syntax") from None
        if requirement.marker or requirement.url or requirement.extras:
            raise ProbeError("a Python requirement uses a marker, direct reference or extra")
        declarations[normalize(requirement.name)].append(requirement.specifier)

    def read(path, stack=()):
        if path not in build.requirement_files or path in stack:
            raise ProbeError("a Python requirements include is outside the copied files or is cyclic")
        raw = read_tracked(root, tracked, path).decode("utf-8-sig")
        for line in re.sub(r"\\\r?\n", "", raw).splitlines():
            line = re.split(r"(^|\s+)#", line, maxsplit=1)[0].strip()
            if not line:
                continue
            include = re.fullmatch(r"(?:-r|--requirement)(?:\s+|=)([A-Za-z0-9_./-]+)", line)
            if include and not include[1].startswith("/"):
                read(posixpath.normpath(posixpath.join(posixpath.dirname(path), include[1])), (*stack, path))
            else:
                declare(line)

    installs = [command for line in dockerfile if line.startswith("RUN ")
                for command in line[4:].split(" && ") if re.match(r"(?:python -m )?pip install\b", command)]
    if build.name == "Book Review":
        pin = re.fullmatch(r"python -m pip install --no-cache-dir (pip==\S+)", installs[0]) if installs else None
        if not pin or installs[1:] != [
            "python -m pip install --no-cache-dir" + "".join(f" -r {path}" for path in build.install_roots),
        ]:
            raise ProbeError("the Dockerfile changed the supported Python install commands")
        declare(pin[1])
    elif installs != ["pip install --no-cache-dir -r requirements.txt"]:
        raise ProbeError("the Dockerfile changed the supported Python install command")
    for path in build.install_roots:
        read(path)
    return declarations, Version


def katex_declaration(root, tracked):
    manifest = json.loads(read_tracked(root, tracked, f"{BOOK}/package.json"))
    lock = json.loads(read_tracked(root, tracked, f"{BOOK}/package-lock.json"))["packages"]
    declared = manifest["dependencies"]["katex"]
    locked = lock["node_modules/katex"]["version"]
    if not NPM_PIN.fullmatch(declared) or not NPM_PIN.fullmatch(locked):
        raise ProbeError("the KaTeX declaration or npm lock version is not a supported exact version")
    return declared, lock[""]["dependencies"]["katex"], locked


def compare_sources(area, build, expected, actual):
    if not isinstance(actual, dict):
        raise ProbeError("the container could not inventory the copied files")
    for path, digest in actual.items():
        checkout_path = build.checkout_path(path)
        is_copy = (path == build.destination(checkout_path) and
                   (checkout_path in build.scripts + build.requirement_files or
                    any(copied_path(checkout_path, *tree, build.excluded_names) for tree in build.trees)))
        if (not is_copy or ".." in PurePosixPath(path).parts
                or (path in expected and not re.fullmatch(r"[a-f0-9]{64}", digest or ""))
                or (path not in expected and digest is not None)):
            raise ProbeError("the container returned an invalid copied file inventory")
    item = f"{build.name} copied files"
    differences = [
        ("missing in the container", expected.keys() - actual.keys()),
        ("only in the container", actual.keys() - expected.keys()),
        ("different bytes", {path for path in expected.keys() & actual.keys() if expected[path] != actual[path]}),
    ]
    for kind, paths in differences:
        for path in sorted(paths):
            area.record("drift", item, source=build.dockerfile, detail=f"{kind}: {build.checkout_path(path)}")
    if not any(paths for _, paths in differences):
        area.record("current", item)
        area.notes.append(f"{build.name} has {len(expected)} copied files matching the checkout.")


def compare_python(area, build, declarations, Version, actual):
    if not isinstance(actual, list):
        raise ProbeError("the container could not read installed Python distribution metadata")
    installed = defaultdict(list)
    for name, version in actual:
        if name not in declarations or not VERSION.fullmatch(version):
            raise ProbeError("the container returned invalid Python distribution metadata")
        installed[name].append(Version(version))
    issues = False
    for name, specifiers in sorted(declarations.items()):
        item = f"{build.name} Python package {name}"
        declared = ", ".join(sorted(set(map(str, specifiers))))
        versions = installed[name]
        if not versions:
            area.record("missing", item, source=build.dockerfile, declared=declared,
                        detail=f"requires {declared or 'the declared package'} in the container")
        elif len(versions) != 1:
            area.incomplete(item, build.dockerfile, "the container has multiple installations of this package")
        elif not all(versions[0] in specifier for specifier in specifiers):
            area.record("drift", item, observed=str(versions[0]), declared=declared, source=build.dockerfile,
                        detail=f"declared requirement {declared}")
        else:
            area.record("current", item)
            continue
        issues = True
    if not issues:
        area.notes.append(f"{build.name} has installed versions satisfying {len(declarations)} declared Python packages.")


def compare_katex(area, build, versions, actual):
    item = f"{build.name} KaTeX"
    declared, locked_declaration, locked = versions
    if declared != locked_declaration or declared != locked:
        area.record("drift", item, observed=locked, declared=declared, source=f"{BOOK}/package-lock.json",
                    detail=f"npm lock records {locked_declaration} for manifest pin {declared}")
    if not isinstance(actual, list) or actual and (len(actual) != 1 or not VERSION.fullmatch(actual[0])):
        raise ProbeError("the container could not read the installed KaTeX version")
    if not actual:
        area.record("missing", item, source=f"{BOOK}/package-lock.json", declared=locked,
                    detail=f"npm lock requires {locked} in the container")
    elif actual[0] != locked:
        area.record("drift", item, observed=actual[0], declared=locked, source=f"{BOOK}/package-lock.json",
                    detail=f"npm lock version {locked}")
    elif declared == locked == locked_declaration:
        area.record("current", item)
        area.notes.append(f"{build.name} has KaTeX {locked}, matching its manifest and npm lock.")


def check_application_contents(area, probe, container, service, root, tracked):
    """Check one already selected, running local Compose application."""
    build = BUILDS[service]
    if not isinstance(container, str) or not re.fullmatch(r"[a-f0-9]{12,64}", container):
        raise ProbeError("Docker returned an invalid container identifier")
    query = {"excluded_names": build.excluded_names, "files": None, "python": None, "katex": None}
    comparisons = {}

    def attempt(item, operation):
        try:
            return operation()
        except DATA_ERRORS as error:
            area.incomplete(item, build.dockerfile,
                            error if isinstance(error, ProbeError) else "unreadable or invalid deployment data")

    dockerfile = attempt(f"{build.name} Dockerfile",
                         lambda: instructions(read_tracked(root, tracked, build.dockerfile).decode("utf-8")))
    if dockerfile is not None:
        files = attempt(f"{build.name} copied files", lambda: source_inputs(build, root, tracked, dockerfile))
        if files is not None:
            expected, query["files"] = files
            comparisons["files"] = ("copied files", lambda actual: compare_sources(area, build, expected, actual))
        python = attempt(f"{build.name} Python requirements",
                         lambda: python_declarations(build, root, tracked, dockerfile))
        if python is not None:
            declarations, version_class = python
            query["python"] = sorted(declarations)
            comparisons["python"] = ("Python requirements",
                                     lambda actual: compare_python(area, build, declarations, version_class, actual))
    if service == "book-review":
        katex = attempt(f"{build.name} KaTeX", lambda: katex_declaration(root, tracked))
        if katex is not None:
            query["katex"] = KATEX_MANIFEST
            comparisons["katex"] = ("KaTeX", lambda actual: compare_katex(area, build, katex, actual))
    if not comparisons:
        return

    def observe():
        response = json.loads(probe.run(
            ["docker", "exec", "-i", container, "python", "-I", "-S", "-B", "-c", CONTAINER_PROBE],
            input_text=json.dumps(query)))
        if not isinstance(response, dict):
            raise ProbeError("the container returned an invalid application inventory")
        return response

    observed = attempt(f"{build.name} container contents", observe)
    if observed is not None:
        for key, (label, compare) in comparisons.items():
            attempt(f"{build.name} {label}", lambda: compare(observed[key]))
