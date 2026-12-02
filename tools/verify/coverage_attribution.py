"""Attribute LLVM raw counters to the current linked coverage objects."""

from collections import defaultdict
from filecmp import cmp
from pathlib import Path
import re
import struct


OBJECT_HEADER = re.compile(rb"(.+):\tfile format (.+)")
SECTION_HEADER = re.compile(rb"Contents of section (?:[^,]+,)?([^:]+):")
SECTION_ROW = re.compile(rb" +[0-9a-fA-F]+ ((?:[0-9a-fA-F]{2,8} ?)+?)  ")
COFF_SECTIONS = ".lprfn", ".lcovmap"
OTHER_SECTIONS = "__llvm_prf_names", "__llvm_covmap"
PROFILE_MAGIC = {b"\x81rforpl\xff": 8, b"\x81Rforpl\xff": 4}


def quote_response_path(path):
    # Forward slashes preserve Windows separators under LLVM's response-file quoting rules.
    name = path.as_posix().replace("\\", "\\\\").replace('"', '\\"')
    return f'"{name}"'


def object_profiles(lines, objects, sections):
    """Read the selected sections as emitted by llvm-objdump -s."""
    names_section, coverage_section = (section.encode("ascii") for section in sections)
    remaining = iter(objects)
    object_path = None
    names = None
    has_mapping = False
    section = None
    for line in lines:
        line = line.rstrip(b"\r\n")
        header = OBJECT_HEADER.fullmatch(line)
        if header:
            if object_path is not None:
                yield object_path, names, has_mapping
            object_path = next(remaining, None)
            if object_path is None or Path(header[1].decode("utf-8")).resolve() != object_path:
                raise ValueError(f"Unexpected LLVM object inventory entry: {line!r}")
            names = None
            has_mapping = False
            section = None
            continue
        header = SECTION_HEADER.fullmatch(line)
        if header:
            section = header[1]
            if object_path is None or section not in (names_section, coverage_section):
                raise ValueError(f"Unexpected LLVM object section: {line!r}")
            if section == names_section:
                if names is not None:
                    raise ValueError(f"Duplicate LLVM profile name section: {object_path}")
                names = bytearray()
            else:
                has_mapping = True
            continue
        if line.startswith(b" ") and section == names_section:
            row = SECTION_ROW.match(line)
            if not row:
                raise ValueError(f"Invalid LLVM profile name section: {object_path}")
            names.extend(bytes.fromhex(row[1].decode("ascii")))
        elif line and section != coverage_section:
            raise ValueError(f"Unexpected output from LLVM object inspection: {line!r}")
    if object_path is not None:
        yield object_path, names, has_mapping
    if next(remaining, None) is not None:
        raise ValueError("LLVM object inspection did not return every requested object")


def raw_profile_names(path):
    # LLVM InstrProfData.inc defines the versioned raw headers and record layouts.
    # The reader here needs only the exact byte range that the runtime copied
    # from the linked names section. LLVM handles validation of the records.
    with path.open("rb") as profile:
        magic = profile.read(8)
        endian = "<" if magic in PROFILE_MAGIC else ">"
        pointer_size = PROFILE_MAGIC.get(magic if endian == "<" else magic[::-1])
        version_bytes = profile.read(8)
        if pointer_size is None or len(version_bytes) != 8:
            raise ValueError(f"Invalid LLVM raw coverage profile: {path}")
        version, = struct.unpack(endian + "Q", version_bytes)
        if version not in (10, 11):
            raise ValueError(f"Unsupported LLVM raw coverage profile version {version}: {path}")

        # Version 11 adds uniform counters between the bitmap and the names.
        has_uniform = version == 11
        header_words = 19 if has_uniform else 16
        record_size = 32 + pointer_size * (5 if has_uniform else 4)
        record_size = (record_size + 7) & ~7
        header = profile.read((header_words - 2) * 8)
        if len(header) != (header_words - 2) * 8:
            raise ValueError(f"Truncated LLVM raw coverage profile header: {path}")
        fields = struct.unpack(endian + f"{header_words - 2}Q", header)
        binary_ids, records, before_counters, counters, after_counters, bitmap, after_bitmap = fields[:7]
        uniform, after_uniform = fields[7:9] if has_uniform else (0, 0)
        names_size = fields[10 if has_uniform else 7]
        vtables, vtable_names = fields[-3:-1]
        names_offset = (header_words * 8 + binary_ids + records * record_size
                        + before_counters + counters * 8 + after_counters
                        + bitmap + after_bitmap + uniform * 8 + after_uniform)
        # This invocation requests Rust coverage, with no value or vtable
        # profiling. Check that the input contains one module, including its
        # end padding, before assigning the entire file to that module.
        expected_size = names_offset + ((names_size + 7) & ~7)
        if vtables or vtable_names or expected_size != path.stat().st_size:
            raise ValueError(f"Unsupported LLVM raw coverage profile layout: {path}")
        if not names_size and (records or counters or bitmap or uniform):
            raise ValueError(f"LLVM raw coverage profile has counters without linked names: {path}")
        profile.seek(names_offset)
        names = profile.read(names_size)
        if len(names) != names_size:
            raise ValueError(f"Truncated LLVM raw coverage profile names: {path}")
        return names


def match_profiles(metadata, raw_profiles, *, coff):
    names_to_objects = defaultdict(list)
    grouped = {}
    for object_path, raw_names, has_mapping in metadata:
        if coff and raw_names is not None:
            # Compiler-rt starts after the COFF begin sentinel and stops at
            # the end sentinel, so the two bytes are absent from its profile.
            if len(raw_names) < 2 or raw_names[0] or raw_names[-1]:
                raise ValueError(f"Invalid COFF LLVM profile name delimiters: {object_path}")
            raw_names = raw_names[1:-1]
        if raw_names is not None:
            names_to_objects[bytes(raw_names)].append(object_path)
        if has_mapping:
            grouped[object_path] = []

    assigned = {}
    for profile in raw_profiles:
        names = raw_profile_names(profile)
        if names in assigned:
            grouped[assigned[names]].append(profile)
            continue
        candidates = names_to_objects.get(names, [])
        if not candidates:
            raise ValueError(f"No current LLVM coverage object matches raw profile: {profile}")
        if not names:
            if any(path in grouped for path in candidates):
                raise ValueError(f"Empty LLVM profile has a candidate with coverage mappings: {profile}")
            # Multiple marker-only objects can produce the same header-only
            # profile. Preserve their profiles as a group for LLVM validation.
            emitter = None
            grouped[emitter] = []
        else:
            emitter = candidates[0]
            if any(not cmp(emitter, candidate, shallow=False) for candidate in candidates[1:]):
                paths = ", ".join(str(candidate) for candidate in candidates)
                raise ValueError(f"Ambiguous LLVM coverage object for raw profile {profile}: {paths}")
            if emitter not in grouped:
                raise ValueError(f"LLVM profile emitter has no coverage mappings: {emitter}")
        assigned[names] = emitter
        grouped[emitter].append(profile)
    if not any(profiles for path, profiles in grouped.items() if path is not None):
        raise ValueError("The current Nextest invocation produced no measured LLVM source data")
    return grouped


def attribute_profiles(objdump, root, inputs, objects, raw_profiles, *, run_llvm):
    coff = all(path.suffix.lower() in {".exe", ".dll"} for path in objects)
    sections = COFF_SECTIONS if coff else OTHER_SECTIONS
    response = inputs / "profile-objects.rsp"
    with response.open("x", encoding="utf-8", newline="\n") as output:
        for path in objects:
            output.write(quote_response_path(path) + "\n")
    sections_log = inputs / "llvm-objdump.stdout.log"
    with sections_log.open("xb") as output:
        run_llvm([objdump, "--full-contents", *(f"--section={section}" for section in sections), f"@{response}"],
                 root, inputs / "llvm-objdump.stderr.log", stdout=output)
    with sections_log.open("rb") as lines:
        return match_profiles(object_profiles(lines, objects, sections), raw_profiles, coff=coff)
