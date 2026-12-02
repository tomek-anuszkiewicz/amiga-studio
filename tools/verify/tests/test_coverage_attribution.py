import struct
import sys
import tempfile
import unittest
from pathlib import Path


sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from coverage_attribution import COFF_SECTIONS, match_profiles, object_profiles, raw_profile_names


class CoverageAttributionTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()

    def object(self, name, contents):
        path = self.root / name
        path.write_bytes(contents)
        return path

    def profile(self, name, names, *, version=11, endian="<"):
        path = self.root / name
        has_function = bool(names)
        synthetic_header = [0xFF6C70726F667281, version, 0,
                            has_function, 0, has_function, 0, 0, 0]
        if version == 11:
            synthetic_header += [0, 0, 0]
        synthetic_header += [len(names), 0, 0, 0, 0, 0, 2]
        record_and_counter = bytes((80 if version == 11 else 72) if has_function else 0)
        padded_names = names + bytes((-len(names)) % 8)
        path.write_bytes(struct.pack(endian + f"{len(synthetic_header)}Q", *synthetic_header)
                         + record_and_counter + padded_names)
        return path

    def test_reads_versioned_raw_name_sections(self):
        for version in (10, 11):
            with self.subTest(version=version):
                profile = self.profile("linked.profraw", b"externally visible", version=version, endian=">")
                self.assertEqual(raw_profile_names(profile), b"externally visible")

    def test_rejects_truncated_raw_names(self):
        profile = self.profile("broken.profraw", b"compiler profiling names")
        profile.write_bytes(profile.read_bytes()[:-3])
        with self.assertRaisesRegex(ValueError, "raw coverage profile layout"):
            raw_profile_names(profile)

    def test_rejects_two_module_profiles_in_one_file(self):
        first = self.profile("two.profraw", b"first")
        second = self.profile("other.profraw", b"other")
        first.write_bytes(first.read_bytes() + second.read_bytes())
        with self.assertRaisesRegex(ValueError, "raw coverage profile layout"):
            raw_profile_names(first)

    def test_rejects_unsupported_magic_and_version(self):
        invalid = self.object("bad.profraw", b"not a profile")
        with self.assertRaisesRegex(ValueError, "Invalid LLVM raw coverage profile"):
            raw_profile_names(invalid)
        unknown = self.profile("unknown.profraw", b"names", version=85)
        with self.assertRaisesRegex(ValueError, "version 85"):
            raw_profile_names(unknown)

    def test_reads_windows_llvm_objdump_headers_and_macho_section_formats(self):
        first = self.root / "zażółć,.exe"
        second = self.root / "unused.exe"
        lines = [
            f"{first}:\tfile format coff-x86-64\r\n".encode(),
            b"Contents of section .lprfn:\r\n",
            b" 14002b000 0022466f 6f2000    .\"Foo .\r\n",
            b"Contents of section .lcovmap:\r\n",
            b" 14002c000 *******   ignored map data\r\n",
            f"{second}:\tfile format coff-x86-64\r\n".encode(),
        ]
        self.assertEqual(list(object_profiles(lines, [first, second], COFF_SECTIONS)),
                         [(first, b'\x00"Foo \x00', True), (second, None, False)])
        lines = [
            f"{first}:\tfile format mach-o arm64\n".encode(),
            b"Contents of section __DATA,__llvm_prf_names:\n",
            b" 14002b000 22466f6f 20    \"Foo \n",
            b"Contents of section __LLVM_COV,__llvm_covmap:\n",
        ]
        self.assertEqual(list(object_profiles(lines, [first], ("__llvm_prf_names", "__llvm_covmap"))),
                         [(first, b'"Foo ', True)])

    def test_rejects_unexpected_or_missing_object_output(self):
        first = self.root / "first.exe"
        second = self.root / "second.exe"
        lines = [f"{first}:\tfile format coff-x86-64\n".encode()]
        with self.assertRaisesRegex(ValueError, "Unexpected LLVM object inventory entry"):
            list(object_profiles(lines, [second], COFF_SECTIONS))
        with self.assertRaisesRegex(ValueError, "did not return every requested object"):
            list(object_profiles(lines, [first, second], COFF_SECTIONS))

    def test_routes_test_and_child_by_linked_names_and_keeps_zero_baseline(self):
        test = self.object("test.exe", b"test binary")
        child = self.object("child.exe", b"child binary")
        dll = self.object("library.dll", b"unused library binary")
        test_profile = self.profile("4-5_0.profraw", b"test names")
        child_profile = self.profile("6-5_0.profraw", b"child names")

        modules = [(test, b"\x00test names\x00", True), (child, b"\x00child names\x00", True),
                   (dll, b"\x00library names\x00", True)]
        self.assertEqual(match_profiles(modules, [child_profile, test_profile], coff=True),
                         {test: [test_profile], child: [child_profile], dll: []})

    def test_rejects_profile_without_matching_linked_names(self):
        current = self.object("test.exe", b"current")
        stale = self.profile("old.profraw", b"different names")
        with self.assertRaisesRegex(ValueError, "No current LLVM coverage object"):
            match_profiles([(current, b"current names", True)], [stale], coff=False)

    def test_rejects_different_objects_with_the_same_linked_names(self):
        first = self.object("first.exe", b"first contents")
        second = self.object("second.exe", b"different contents")
        profile = self.profile("3-4_0.profraw", b"same names")
        with self.assertRaisesRegex(ValueError, "Ambiguous LLVM coverage object"):
            match_profiles([(first, b"same names", True), (second, b"same names", True)], [profile], coff=False)

    def test_attributes_byte_identical_aliases_once(self):
        original = self.object("original.exe", b"identical contents")
        alias = self.object("alias.exe", b"identical contents")
        profile = self.profile("3-4_0.profraw", b"same names")
        modules = [(original, b"same names", True), (alias, b"same names", True)]
        self.assertEqual(match_profiles(modules, [profile], coff=False), {original: [profile], alias: []})

    def test_keeps_empty_profile_for_llvm_validation(self):
        actual = self.object("actual.exe", b"measured")
        empty_one = self.object("empty1.exe", b"no coverage mapping")
        empty_two = self.object("empty2.exe", b"also no coverage mapping")
        measured = self.profile("measured.profraw", b"measured names")
        empty = self.profile("empty.profraw", b"")
        modules = [(actual, b"\x00measured names\x00", True), (empty_one, b"\x00\x00", False),
                   (empty_two, b"\x00\x00", False)]
        self.assertEqual(match_profiles(modules, [empty, measured], coff=True), {actual: [measured], None: [empty]})
        with self.assertRaisesRegex(ValueError, "no measured LLVM source data"):
            match_profiles(modules, [empty], coff=True)

    def test_rejects_header_only_profile_when_candidate_has_coverage_mapping(self):
        object_path = self.object("claimed.exe", b"coverage mapping")
        empty = self.profile("empty.profraw", b"")
        with self.assertRaisesRegex(ValueError, "candidate with coverage mappings"):
            match_profiles([(object_path, b"\x00\x00", True)], [empty], coff=True)
