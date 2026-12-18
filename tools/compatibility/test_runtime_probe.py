"""Automatic-adaptation regressions without Windows, PDBs or Explorer."""
import copy
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
import threading
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from capstone import Cs, CS_ARCH_X86, CS_MODE_64
from evidence import EvidenceError, MASKS
from layouts import TRAY_SYMBOLS
from runtime_abi import owner_getter, shared_copy, validate_release
from runtime_probe import (CheckedImage, MAX_CHECK_BYTES, MAX_CHECK_SIZE, MODULE_PATHS, TRAY_PATHS, add_tray, clock_profile,
                           collect_checks, image_checks, probe, runtime_pdb, write_report)


def image(role="taskbar", reads=(), relocations=()):
    value = SimpleNamespace(role=role, reads=list(reads), sha256="a" * 64,
                            pe=SimpleNamespace(DIRECTORY_ENTRY_BASERELOC=[
                                SimpleNamespace(entries=[SimpleNamespace(rva=rva, type=kind)
                                                         for rva, kind in relocations])]))
    path = {"taskbar": "System32/Taskbar.dll", "shell": "System32/twinui.pcshell.dll",
            "tray": TRAY_PATHS[0]}[role]
    value.module = lambda: {"name": path.rsplit("/", 1)[1], "relative_path": path,
                            "sha256": value.sha256, "identity": {"machine": 0x8664}}
    value.recheck = lambda: None
    return value


def symbol(role, rva):
    return {"role": role, "rva": rva, "section_start": 4096, "section_size": 8192,
            "executable": True, "prologue": [0x90] * 16}


def trait(purpose="notification_area_bounds", status="reviewed"):
    return {"status": status, "abi_status": "reviewed", "usage": {"purpose": purpose},
            "abi_candidate": "system_tray_coordinates_x64_v1", "entry": symbol("screen_rect", 0x1300)}


def release_fixture(after_strong_compare="", before_destroy="", before_prologue=""):
    # Branches cover strong references remaining, weak references remaining,
    # and the final deletion of the control block.
    raw = bytearray(bytes.fromhex(
        before_prologue + " 4053 4883ec20 488bd9 83c8ff f00fc14108 83f801 "
        + after_strong_compare + " 752a " + before_destroy
        + " 488b01 488b00 e800000000 83c8ff f00fc1430c 83f801 7511 "
        "488b03 488b4008 488bcb e800000000 4883c420 5b c3"))
    base, guard = 0x1000, 0x2000
    decoder = Cs(CS_ARCH_X86, CS_MODE_64)
    decoder.detail = True
    initial = list(decoder.disasm(raw, base))
    exit_address = next(ins.address for ins in reversed(initial) if ins.mnemonic == "add")
    for ins in initial:
        offset = ins.address - base
        if ins.mnemonic == "call":
            struct.pack_into("<i", raw, offset + 1, guard - ins.address - 5)
        elif ins.mnemonic == "jne":
            raw[offset + 1] = exit_address - ins.address - ins.size
    value = SimpleNamespace(role="taskbar", exact=lambda name: guard, section=lambda *args: None,
                            bytes=lambda rva, count: b"\x90" * count)
    return value, raw, decoder


class RuntimeChecks(unittest.TestCase):
    def test_tray_enumeration_needs_exact_invocation_point_before_other_masks(self):
        tray = CheckedImage.__new__(CheckedImage)
        tray.role = "tray"
        name = TRAY_SYMBOLS[0][1]
        symbols = {(name + "Other", 0x1040): {}}
        masks = tray.symbol_masks(symbols)
        self.assertEqual(next(masks), "*GetInvocationPointRelativeToScreen*")
        with self.assertRaisesRegex(EvidenceError, "invocation point"):
            next(masks)

        masks = tray.symbol_masks(symbols)
        first = next(masks)
        symbols[name, 0x1050] = {}
        self.assertCountEqual([first, *masks], MASKS["tray"])

    def test_automatic_probe_quarantines_invalid_symbols_before_reacquiring(self):
        with TemporaryDirectory() as directory:
            cache = Path(directory)
            value = SimpleNamespace(pdb_name="test.pdb", pdb_key="ABC1",
                                    identity={"pdb_guid": [1] * 16, "pdb_age": 1})
            target = cache / "test.pdb/ABC1/test.pdb"
            target.parent.mkdir(parents=True)
            target.write_bytes(b"damaged symbol cache")
            def download(image, directory, offline):
                self.assertFalse(target.exists())
                self.assertFalse(offline)
                target.write_bytes(b"verified replacement")
                return target, {}
            with patch("runtime_probe.pdb_identity", side_effect=EvidenceError("corrupt")), \
                    patch("runtime_probe.acquire_pdb", side_effect=download):
                runtime_pdb(value, cache, False)
            self.assertEqual(target.read_bytes(), b"verified replacement")
            archived = list(target.parent.glob("*.invalid-*"))
            self.assertEqual(len(archived), 1)
            self.assertEqual(archived[0].read_bytes(), b"damaged symbol cache")

    def test_ranges_merge_and_record_complete_dir64_relocations(self):
        value = image(reads=[(0x1000, bytes(range(16))), (0x1008, bytes(range(8, 24))),
                             (0x1018, b"AB")], relocations=[(0x1008, 10)])
        checks = image_checks(value)
        self.assertEqual(len(checks), 1)
        self.assertEqual(checks[0]["bytes"], list(bytes(range(24)) + b"AB"))
        self.assertEqual(checks[0]["relocations"], [8])

    def test_conflicting_bytes_and_partial_relocations_are_rejected(self):
        for value in (
            image(reads=[(0x1000, b"abc"), (0x1001, b"xx")]),
            image(reads=[(0x1000, b"12345678")], relocations=[(0x1004, 10)]),
            image(reads=[(0x1000, b"12345678")], relocations=[(0x1000, 3)]),
            image(reads=[(0x1000, b"12345678")], relocations=[(0x1000, 10), (0x1000, 10)]),
        ):
            with self.subTest(value=value), self.assertRaises(EvidenceError):
                image_checks(value)

    def test_static_evidence_bounds_are_enforced(self):
        checks = image_checks(image(reads=[(0x1000, b"x" * (MAX_CHECK_SIZE + 1))]))
        self.assertEqual([len(check["bytes"]) for check in checks], [MAX_CHECK_SIZE, 1])
        reads = [(0x1000 + index * (MAX_CHECK_SIZE + 1), b"x" * MAX_CHECK_SIZE)
                 for index in range(MAX_CHECK_BYTES // MAX_CHECK_SIZE + 1)]
        with self.assertRaises(EvidenceError):
            collect_checks([image(reads=reads)])

    def test_large_caller_audit_splits_without_losing_bytes_or_relocations(self):
        raw = b"x" * (MAX_CHECK_SIZE * 2 + 11)
        relocation = 0x1000 + MAX_CHECK_SIZE - 3
        checks = image_checks(image(reads=[(0x1000, raw)], relocations=[(relocation, 10)]))
        self.assertEqual(b"".join(bytes(check["bytes"]) for check in checks), raw)
        self.assertEqual(checks[1]["rva"], relocation)
        self.assertEqual(checks[1]["relocations"], [0])

    def test_tray_selection_uses_reviewed_consumer_and_keeps_clock_profile(self):
        profile = {"clock": "retained"}
        layout = {"entries": [symbol("invocation_point", 0x1000), symbol("icon_bounds", 0x1100)],
                  "screen_rect_traits": [trait(status="unreviewed")]}
        with self.assertRaises(EvidenceError):
            add_tray(profile, image("tray"), layout)
        self.assertEqual(profile, {"clock": "retained"})
        layout["screen_rect_traits"] = [trait("copilot_button_geometry")]
        with self.assertRaises(EvidenceError):
            add_tray(profile, image("tray"), layout)
        layout["screen_rect_traits"] = [trait()]
        add_tray(profile, image("tray"), layout)
        self.assertEqual(profile["tray_geometry"], "notification_area_bounds")
        self.assertEqual([entry["role"] for entry in profile["tray_entries"]],
                         ["invocation_point", "icon_bounds", "screen_rect"])

    def test_duplicate_tray_contract_is_rejected(self):
        layout = {"entries": [], "screen_rect_traits": [trait(), trait()]}
        with self.assertRaises(EvidenceError):
            add_tray({}, image("tray"), layout)

    def test_profile_transcribes_source_evidence_without_build_number(self):
        source = {"recipe_candidate": "xaml_explorer_host_child_xfg_v1", "host_child_offset": 32,
                  "child_source_offset": 16, "child_vtable_rva": 8192,
                  "child_interface": "xaml_explorer_host_child_ec97_v1", "child_vtable_entries": []}
        host = {"schema": 1, "module": {"machine": 0x8664}, "symbols": []}
        result = clock_profile(image(), image("shell"), host, source)
        self.assertEqual(result["source"]["recipe"], source["recipe_candidate"])
        self.assertEqual(result["source"]["child_interface"], source["child_interface"])
        self.assertEqual(result["taskbar"]["name"], "taskbar.dll")
        self.assertEqual(result["taskbar"]["relative_path"], "System32/taskbar.dll")
        self.assertEqual(result["topology"], "adaptive_system_tray_v1")
        self.assertNotIn("tray", result)
        self.assertNotIn("build", result)

    def test_runtime_probe_keeps_clock_when_tray_is_missing_or_ambiguous(self):
        with TemporaryDirectory() as directory:
            root, cache = Path(directory) / "Windows", Path(directory) / "symbols"
            root.mkdir()
            host = {"schema": 1, "module": {"machine": 0x8664}, "symbols": []}
            source = {"recipe_candidate": "xaml_explorer_host_child_v1", "host_child_offset": 32,
                      "child_source_offset": 16, "child_vtable_rva": 8192, "factory_vtable_rva": 9000}
            loaded = lambda role, *args: image(role, [(0x1000, b"abcdef")])
            for ambiguous in (False, True):
                if ambiguous:
                    for path in TRAY_PATHS:
                        module = root / path
                        module.parent.mkdir(parents=True, exist_ok=True)
                        module.write_bytes(b"fixture")
                with patch("runtime_probe.os.name", "nt"), patch("runtime_probe.CheckedImage", side_effect=loaded), \
                        patch("runtime_probe.runtime_pdb", return_value=(Path("fixture.pdb"), {})), \
                        patch("runtime_probe.enumerate_symbols"), \
                        patch("runtime_probe.host_layout", return_value=host), \
                        patch("runtime_probe.source_layout", return_value=source), \
                        patch("runtime_probe.validate_host_abi"), \
                        patch("runtime_probe.tray_layout", side_effect=EvidenceError("unverified tray")):
                    result = probe(root, cache)
                self.assertIsNotNone(result["profile"])
                self.assertEqual(result["capabilities"]["clock"]["status"], "available")
                self.assertEqual(result["capabilities"]["tray"]["status"], "unavailable")
                self.assertEqual({value["role"] for value in result["checks"]}, {"taskbar", "shell"})

    def test_coexisting_modules_use_the_unique_verified_tray_implementation(self):
        with TemporaryDirectory() as directory:
            root = Path(directory) / "Windows"
            for path in TRAY_PATHS:
                module = root / path
                module.parent.mkdir(parents=True, exist_ok=True)
                module.write_bytes(b"fixture")
            layout = {"entries": [symbol("invocation_point", 0x1000), symbol("icon_bounds", 0x1100)],
                      "screen_rect_traits": [trait()]}
            source = {"recipe_candidate": "xaml_explorer_host_child_v1"}
            with patch("runtime_probe.os.name", "nt"), \
                    patch("runtime_probe.CheckedImage", side_effect=lambda role, *args: image(role, [(0x1000, b"proof")])), \
                    patch("runtime_probe.runtime_pdb", return_value=(Path("fixture.pdb"), {})), \
                    patch("runtime_probe.enumerate_symbols"), \
                    patch("runtime_probe.host_layout", return_value={"symbols": []}), \
                    patch("runtime_probe.source_layout", return_value=source), \
                    patch("runtime_probe.validate_host_abi"), \
                    patch("runtime_probe.tray_layout", side_effect=[EvidenceError("obsolete module"), layout]):
                result = probe(root, Path(directory) / "cache")
            self.assertEqual(result["capabilities"]["tray"]["status"], "available")
            self.assertIn("tray", result["profile"])

    def test_failed_final_identity_check_cannot_publish_profile(self):
        with TemporaryDirectory() as directory:
            root = Path(directory) / "Windows"
            root.mkdir()
            def changed(role, *args):
                value = image(role)
                value.recheck = lambda: (_ for _ in ()).throw(EvidenceError("Module changed"))
                return value
            with patch("runtime_probe.os.name", "nt"), patch("runtime_probe.CheckedImage", side_effect=changed), \
                    patch("runtime_probe.runtime_pdb", return_value=(Path("fixture.pdb"), {})), \
                    patch("runtime_probe.enumerate_symbols"), \
                    patch("runtime_probe.host_layout", return_value={"symbols": []}), \
                    patch("runtime_probe.validate_host_abi"), \
                    patch("runtime_probe.source_layout", return_value={"recipe_candidate": "xaml_explorer_host_child_v1"}):
                result = probe(root, Path(directory) / "cache", clock_only=True)
            self.assertIsNone(result["profile"])
            self.assertEqual(result["checks"], [])
            self.assertEqual(result["capabilities"]["clock"]["reason"], "Module changed")

    def test_changed_tray_during_final_verification_preserves_clock_evidence(self):
        with TemporaryDirectory() as directory:
            root = Path(directory) / "Windows"
            module = root / TRAY_PATHS[0]
            module.parent.mkdir(parents=True)
            module.write_bytes(b"fixture")
            def loaded(role, *args):
                value = image(role, [(0x1000, b"verified")])
                if role == "tray":
                    value.recheck = lambda: (_ for _ in ()).throw(EvidenceError("Tray changed"))
                return value
            tray = {"entries": [symbol("invocation_point", 0x1000), symbol("icon_bounds", 0x1100)],
                    "screen_rect_traits": [trait()]}
            with patch("runtime_probe.os.name", "nt"), patch("runtime_probe.CheckedImage", side_effect=loaded), \
                    patch("runtime_probe.runtime_pdb", return_value=(Path("fixture.pdb"), {})), \
                    patch("runtime_probe.enumerate_symbols"), \
                    patch("runtime_probe.host_layout", return_value={"symbols": []}), \
                    patch("runtime_probe.source_layout", return_value={"recipe_candidate": "xaml_explorer_host_child_v1"}), \
                    patch("runtime_probe.tray_layout", return_value=tray), patch("runtime_probe.validate_host_abi"):
                result = probe(root, Path(directory) / "cache")
            self.assertIsNotNone(result["profile"])
            self.assertNotIn("tray", result["profile"])
            self.assertEqual(result["capabilities"]["clock"]["status"], "available")
            self.assertEqual(result["capabilities"]["tray"]["reason"], "Tray changed")
            self.assertEqual({value["role"] for value in result["checks"]}, {"taskbar", "shell"})

    def test_probe_overlaps_symbol_downloads_but_serializes_dbghelp_and_abi(self):
        for clock_only in (False, True):
            with self.subTest(clock_only=clock_only), TemporaryDirectory() as directory:
                root = Path(directory) / "Windows"
                for relative in TRAY_PATHS:
                    module = root / relative
                    module.parent.mkdir(parents=True, exist_ok=True)
                    module.touch()
                requested = list(MODULE_PATHS.values()) + ([] if clock_only else list(TRAY_PATHS))
                barrier = threading.Barrier(len(requested), timeout=5)
                caller = threading.get_ident()
                lock = threading.Lock()
                downloads, enumerated, analyses, active = [], [], [], set()

                def construct(role, _root, relative):
                    value = image(role, [(0x1000, b"verified")])
                    value.relative = relative
                    return value

                def download(value, _cache, offline):
                    self.assertFalse(offline)
                    self.assertNotEqual(threading.get_ident(), caller)
                    with lock:
                        downloads.append(value.relative)
                        active.add(value.relative)
                    # A sequential or under-provisioned implementation cannot
                    # pass this rendezvous, regardless of machine speed.
                    barrier.wait()
                    with lock:
                        active.remove(value.relative)
                    return Path(value.relative + ".pdb"), {}

                def enumerate_one(value, pdb):
                    self.assertEqual(threading.get_ident(), caller)
                    self.assertFalse(active)
                    self.assertEqual(pdb, Path(value.relative + ".pdb"))
                    enumerated.append(value.relative)

                def analyse(stage, result):
                    self.assertEqual(threading.get_ident(), caller)
                    self.assertFalse(active)
                    analyses.append(stage)
                    return result

                with patch("runtime_probe.os.name", "nt"), \
                        patch("runtime_probe.CheckedImage", side_effect=construct), \
                        patch("runtime_probe.runtime_pdb", side_effect=download), \
                        patch("runtime_probe.enumerate_symbols", side_effect=enumerate_one), \
                        patch("runtime_probe.host_layout", side_effect=lambda *_: analyse("host", {"symbols": []})), \
                        patch("runtime_probe.validate_host_abi", side_effect=lambda *_: analyse("host_abi", None)), \
                        patch("runtime_probe.source_layout", side_effect=lambda *_: analyse("source", {"recipe_candidate": "xaml_explorer_host_child_v1"})), \
                        patch("runtime_probe.tray_layout", side_effect=lambda *_: analyse("tray", {"entries": [], "screen_rect_traits": []})):
                    result = probe(root, Path(directory) / "cache", clock_only=clock_only)
                self.assertCountEqual(downloads, requested)
                self.assertEqual(enumerated, requested)
                self.assertEqual(analyses, ["host", "host_abi", "source"] + ([] if clock_only else ["tray", "tray"]))
                self.assertEqual(result["capabilities"]["clock"]["status"], "available")
                if clock_only:
                    self.assertEqual(result["capabilities"]["tray"]["reason"], "Tray analysis was not requested")

    def test_parallel_symbol_failures_preserve_independent_capabilities(self):
        for failed in ({MODULE_PATHS["taskbar"]}, {MODULE_PATHS["shell"]},
                       {TRAY_PATHS[0]}, set(TRAY_PATHS)):
            with self.subTest(failed=failed), TemporaryDirectory() as directory:
                root = Path(directory) / "Windows"
                for relative in TRAY_PATHS:
                    module = root / relative
                    module.parent.mkdir(parents=True, exist_ok=True)
                    module.touch()
                layout = {"entries": [symbol("invocation_point", 0x1000), symbol("icon_bounds", 0x1100)],
                          "screen_rect_traits": [trait()]}
                enumerated = []

                def construct(role, _root, relative):
                    value = image(role, [(0x1000, b"verified")])
                    value.relative = relative
                    value.module = lambda: {"name": Path(relative).name, "relative_path": relative,
                                            "sha256": value.sha256, "identity": {"machine": 0x8664}}
                    return value

                def download(value, *_):
                    if value.relative in failed:
                        raise EvidenceError("download failed for " + value.relative)
                    return Path(value.relative + ".pdb"), {}

                with patch("runtime_probe.os.name", "nt"), \
                        patch("runtime_probe.CheckedImage", side_effect=construct), \
                        patch("runtime_probe.runtime_pdb", side_effect=download), \
                        patch("runtime_probe.enumerate_symbols", side_effect=lambda value, _: enumerated.append(value.relative)), \
                        patch("runtime_probe.host_layout", return_value={"symbols": []}), \
                        patch("runtime_probe.validate_host_abi"), \
                        patch("runtime_probe.source_layout", return_value={"recipe_candidate": "xaml_explorer_host_child_v1"}), \
                        patch("runtime_probe.tray_layout", return_value=layout):
                    result = probe(root, Path(directory) / "cache")
                self.assertFalse(failed.intersection(enumerated))
                if failed.intersection(MODULE_PATHS.values()):
                    self.assertIsNone(result["profile"])
                    self.assertEqual(result["capabilities"]["clock"]["status"], "unavailable")
                    self.assertIn(next(iter(failed)), result["capabilities"]["clock"]["reason"])
                    self.assertEqual(result["capabilities"]["tray"]["status"], "unavailable")
                else:
                    self.assertEqual(result["capabilities"]["clock"]["status"], "available")
                    if len(failed) == 1:
                        self.assertEqual(result["capabilities"]["tray"]["status"], "available")
                        self.assertEqual(result["profile"]["tray"]["relative_path"], TRAY_PATHS[1])
                    else:
                        self.assertNotIn("tray", result["profile"])
                        self.assertEqual(result["capabilities"]["tray"]["status"], "unavailable")
                        for relative in failed:
                            self.assertIn(relative, result["capabilities"]["tray"]["reason"])

    def test_report_output_never_overwrites_a_previous_report(self):
        with TemporaryDirectory() as directory:
            output = Path(directory) / "report.json"
            write_report(output, {"value": 1})
            with self.assertRaises(FileExistsError):
                write_report(output, {"value": 2})
            self.assertEqual(output.read_text().strip(), '{"value":1}')


class HostGetterChecks(unittest.TestCase):
    @staticmethod
    def host(code):
        value = image()
        value.exact = lambda name: 0x1000 if not name.startswith("??_7") else 0x2000
        value.pointer = lambda address: 0x1000 if address == 0x2020 else 0
        value.bytes = lambda address, size: bytes.fromhex(code)[:size]
        return value

    def test_shared_copy_requires_both_zero_stores_and_the_strong_counter(self):
        tail = "488b4208 4885c0 7404 f0ff4008 488b02 488901 488b4208 48894108 488bc1 c3"
        for prefix in ("48832100 4883610800 ", "48c70100000000 48c7410800000000 "):
            code = prefix + tail
            self.assertEqual(shared_copy(self.host(code), []), 0x1000)
            for mutation in (prefix[:-3] + "01 " + tail, code.replace("f0ff4008", "f0ff400c")):
                with self.assertRaises(EvidenceError):
                    shared_copy(self.host(mutation), [])

    def test_inline_getter_requires_identical_adjacent_control_loads(self):
        tail = "4885c0 7404 f0ff4008 488b4130 488902 488b4138 48894208 488bc2 c3"
        for prefix in ("48832200 4883620800 488b4138 ", "488b4138 48c70200000000 48c7420800000000 "):
            code = prefix + tail
            owner_getter(self.host(code), "primary_host", 0x20, [])
            for mutation in (prefix.replace("4138", "4140") + tail,
                             prefix + tail.replace("4138", "4140"),
                             code.replace("4130", "4128"), code.replace("7404", "7403")):
                with self.assertRaises(EvidenceError):
                    owner_getter(self.host(mutation), "primary_host", 0x20, [])


class ReleaseAbiChecks(unittest.TestCase):
    def test_shared_pointer_release_checks_every_ownership_path(self):
        value, raw, decoder = release_fixture()
        validate_release(value, list(decoder.disasm(raw, 0x1000)), [])

    def test_release_rejects_overwritten_comparison_flags(self):
        value, raw, decoder = release_fixture(after_strong_compare="4883c420 4883ec20")
        with self.assertRaises(EvidenceError):
            validate_release(value, list(decoder.disasm(raw, 0x1000)), [])

    def test_release_rejects_restored_control_block_register(self):
        value, raw, decoder = release_fixture(before_destroy="4883c420 5b 53 4883ec20")
        with self.assertRaises(EvidenceError):
            validate_release(value, list(decoder.disasm(raw, 0x1000)), [])

    def test_release_preserves_the_callers_nonvolatile_register(self):
        value, raw, decoder = release_fixture(before_prologue="488bd9")
        with self.assertRaises(EvidenceError):
            validate_release(value, list(decoder.disasm(raw, 0x1000)), [])

    def test_shared_pointer_release_rejects_counter_slot_call_and_branch_mutations(self):
        value, raw, decoder = release_fixture()
        mutations = [
            raw.replace(bytes.fromhex("f00fc14108"), bytes.fromhex("f00fc14110")),
            raw.replace(bytes.fromhex("f00fc1430c"), bytes.fromhex("f00fc14308")),
            raw.replace(bytes.fromhex("488b4008"), bytes.fromhex("488b4010")),
            raw.replace(bytes.fromhex("83c8ff"), bytes.fromhex("83c801"), 1),
        ]
        instructions = list(decoder.disasm(raw, 0x1000))
        wrong_call = copy.copy(raw)
        call = next(ins for ins in instructions if ins.mnemonic == "call")
        struct.pack_into("<i", wrong_call, call.address - 0x1000 + 1, 0x3000 - call.address - 5)
        mutations.append(wrong_call)
        wrong_branch = copy.copy(raw)
        branch = next(ins for ins in instructions if ins.mnemonic == "jne")
        wrong_branch[branch.address - 0x1000 + 1] = 0
        mutations.append(wrong_branch)
        for mutated in mutations:
            with self.subTest(raw=mutated.hex()), self.assertRaises((EvidenceError, ValueError)):
                validate_release(value, list(decoder.disasm(mutated, 0x1000)), [])


if __name__ == "__main__":
    unittest.main()
