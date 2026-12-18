"""Build local, module-bound compatibility evidence for runtime validation."""
from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import sys
import uuid

from evidence import EvidenceError, Image, MASKS, acquire_pdb, enumerate_symbols, pdb_identity, require, within
from layouts import TRAY_SYMBOLS, host_layout, source_layout, tray_layout
from runtime_abi import validate_host_abi

SCHEMA = "litetray.adaptive.v1"
HELPER_VERSION = 1
MAX_CHECKS = 512
MAX_CHECK_SIZE = 65536
MAX_CHECK_BYTES = 16 * 1024 * 1024
MAX_REPORT_BYTES = 64 * 1024 * 1024
MODULE_PATHS = {
    "taskbar": "System32/taskbar.dll",
    "shell": "System32/twinui.pcshell.dll",
}
TRAY_PATHS = (
    "SystemApps/MicrosoftWindows.Client.Core_cw5n1h2txyewy/SystemTray.dll",
    "SystemApps/MicrosoftWindows.Client.Core_cw5n1h2txyewy/Taskbar.View.dll",
)
ENTRY_KEYS = ("role", "rva", "section_start", "section_size", "executable", "prologue")
SOURCE_KEYS = (
    "child_interface", "host_child_offset", "child_source_offset", "child_vtable_rva",
    "factory_vtable_rva", "child_vtable_entries",
)
SOURCE_FILES = ("runtime_probe.py", "runtime_abi.py", "evidence.py", "layouts.py")


def helper_identity():
    if getattr(sys, "frozen", False):
        path = Path(sys._MEIPASS) / "compatibility-helper.json"
        return json.loads(path.read_text(encoding="utf-8"))
    digest = hashlib.sha256()
    for name in SOURCE_FILES:
        digest.update(name.encode("ascii") + b"\0")
        digest.update(Path(__file__).with_name(name).read_bytes())
    return {"version": HELPER_VERSION, "source_sha256": digest.hexdigest()}


class CheckedImage(Image):
    def __init__(self, role, root, relative):
        super().__init__(role, root, relative)
        self.reads = []

    def symbol_masks(self, symbols):
        masks = super().symbol_masks(symbols)
        if self.role == "tray":
            # Both supported tray layouts require this exact method. Avoid a
            # full symbol scan of a second module with no tray implementation.
            required = TRAY_SYMBOLS[0][1]
            first = "*GetInvocationPointRelativeToScreen*"
            yield first
            require(any(name == required for name, _ in symbols),
                    "Missing required tray invocation point")
            masks = (mask for mask in masks if mask != first)
        yield from masks

    def bytes(self, rva, count, executable=True):
        data = super().bytes(rva, count, executable)
        self.reads.append((rva, data))
        return data


def image_checks(image):
    """Preserve every inspected byte, including vtables and complete bodies."""
    regions = []
    for rva, data in sorted(image.reads, key=lambda read: (read[0], len(read[1]))):
        require(data, "Empty static evidence range")
        if regions and rva <= regions[-1][0] + len(regions[-1][1]):
            start, previous = regions[-1]
            offset = rva - start
            overlap = min(len(data), len(previous) - offset)
            require(previous[offset:offset + overlap] == data[:overlap],
                    "Conflicting static evidence bytes")
            previous.extend(data[overlap:])
        else:
            regions.append((rva, bytearray(data)))
    relocations = []
    for block in getattr(image.pe, "DIRECTORY_ENTRY_BASERELOC", []):
        for entry in block.entries:
            if entry.type:
                relocations.append((entry.rva, entry.type))
    checks = []
    chunks = []
    for start, data in regions:
        offset = 0
        while offset < len(data):
            end = min(offset + MAX_CHECK_SIZE, len(data))
            for address, kind in relocations:
                width = 8 if kind == 10 else 4
                if start + offset < address < start + end < address + width:
                    end = address - start
            require(end > offset, "Static evidence cannot split a relocation")
            chunks.append((start + offset, data[offset:end]))
            offset = end
    for start, data in chunks:
        offsets = []
        for address, kind in relocations:
            width = 8 if kind == 10 else 4
            if address < start + len(data) and start < address + width:
                require(kind == 10 and start <= address and address + 8 <= start + len(data),
                        "Static evidence partially covers an unsupported relocation")
                offsets.append(address - start)
        require(len(offsets) == len(set(offsets)), "Duplicate evidence relocation")
        checks.append({"role": image.role, "rva": start, "bytes": list(data),
                       "relocations": sorted(offsets)})
    return checks


def collect_checks(images):
    checks = [check for image in images for check in image_checks(image)]
    require(0 < len(checks) <= MAX_CHECKS, "Static evidence range count exceeds limit")
    require(sum(len(check["bytes"]) for check in checks) <= MAX_CHECK_BYTES,
            "Static evidence exceeds total size limit")
    return checks


def entry(value):
    return {key: value[key] for key in ENTRY_KEYS}


def profile_module(image):
    value = image.module()
    paths = (MODULE_PATHS[image.role],) if image.role in MODULE_PATHS else TRAY_PATHS
    selected = [path for path in paths if path.casefold() == value["relative_path"].casefold()]
    require(len(selected) == 1 and selected[0].rsplit("/", 1)[1].casefold() == value["name"].casefold(),
            "Module path does not match its runtime role")
    return {**value, "name": selected[0].rsplit("/", 1)[1], "relative_path": selected[0]}


def clock_profile(taskbar, shell, host, source):
    digest = hashlib.sha256((taskbar.sha256 + shell.sha256).encode("ascii")).hexdigest()
    source_value = {"recipe": source["recipe_candidate"]}
    source_value.update({key: source[key] for key in SOURCE_KEYS if key in source})
    return {
        "schema": 1, "id": "adaptive-" + digest[:32],
        "system_label": "Local symbol and instruction analysis",
        "taskbar": profile_module(taskbar), "shell": profile_module(shell),
        "host": {**host, "symbols": [entry(value) for value in host["symbols"]]},
        "source": source_value, "topology": "adaptive_system_tray_v1",
    }


def add_tray(profile, image, layout):
    """Choose a proved consumer contract supported by the existing adapter."""
    selected = None
    for purpose, abi in (
        ("notification_area_bounds", "system_tray_coordinates_x64_v1"),
        ("drag_drop_hit_testing", "system_tray_drag_drop_borrowed_coordinates_x64_v1"),
    ):
        candidates = [trait for trait in layout["screen_rect_traits"]
                      if trait["status"] == "reviewed" and trait["abi_status"] == "reviewed"
                      and trait["usage"]["purpose"] == purpose and trait["abi_candidate"] == abi]
        require(len(candidates) <= 1, "Ambiguous tray geometry consumer contract")
        if candidates:
            selected = candidates[0]
            break
    require(selected is not None, "No supported tray geometry consumer passed static checks")
    common = [value for value in layout["entries"] if value["role"] != "screen_rect"]
    require([value["role"] for value in common] == ["invocation_point", "icon_bounds"],
            "Tray coordinate roles are incomplete or ambiguous")
    profile.update({"tray": profile_module(image), "tray_abi": selected["abi_candidate"],
                    "tray_geometry": selected["usage"]["purpose"],
                    "tray_entries": [entry(value) for value in common + [selected["entry"]]]})


def runtime_pdb(image, cache, offline):
    target = within(cache.resolve(), f"{image.pdb_name}/{image.pdb_key}/{image.pdb_name}")
    if target.is_file() and not offline:
        try:
            proof = pdb_identity(target)
            require(proof["guid"] == image.identity["pdb_guid"]
                    and proof["dbi_age"] == image.identity["pdb_age"], "Cached PDB identity mismatch")
        except (EvidenceError, ValueError):
            target.rename(target.with_name(target.name + ".invalid-" + uuid.uuid4().hex))
    return acquire_pdb(image, cache, offline)


def prepare_image(role, root, relative, cache, offline):
    image = CheckedImage(role, root, relative)
    pdb, _proof = runtime_pdb(image, cache, offline)
    return image, pdb


def load_image(prepared):
    image, pdb = prepared.result()
    enumerate_symbols(image, pdb)
    return image


def probe(root, cache, offline=False, clock_only=False):
    require(os.name == "nt" and sys.maxsize > 2**32,
            "Compatibility analysis requires native 64-bit Windows")
    root = root.resolve(strict=True)
    cache = cache.resolve()
    require(root.is_dir() and not cache.is_relative_to(root),
            "Symbol cache must be outside the Windows input directory")
    # The automatic validator also binds each ordinary CFG call to its exact
    # dispatcher. Existing developer-tool enumeration remains unchanged.
    MASKS["taskbar"] = tuple(dict.fromkeys(MASKS["taskbar"] + (
        "_guard_dispatch_icall", "__guard_dispatch_icall_fptr", "*_Destroy*",
    )))
    report = {
        "schema": SCHEMA, "helper": helper_identity(), "profile": None, "checks": [],
        "warnings": [], "capabilities": {
            "clock": {"status": "unavailable", "reason": "Host/source analysis incomplete"},
            "tray": {"status": "unavailable", "reason": "Tray analysis incomplete"},
        },
    }
    candidates = [] if clock_only else [path for path in TRAY_PATHS if (root / path).is_file()]
    # Each future retains its own image/PDB failure. DbgHelp and ABI analysis
    # run below on this thread after bounded concurrent file/network work.
    with ThreadPoolExecutor(max_workers=4) as workers:
        prepared = {
            relative: workers.submit(prepare_image, role, root, relative, cache, offline)
            for role, relative in list(MODULE_PATHS.items()) + [("tray", path) for path in candidates]
        }
    images, logs = {}, []
    try:
        for role, relative in MODULE_PATHS.items():
            images[role] = load_image(prepared[relative])
        host = host_layout(images["taskbar"], logs)
        validate_host_abi(images["taskbar"], host, logs)
        source = source_layout(images["taskbar"], images["shell"], logs)
        profile = clock_profile(images["taskbar"], images["shell"], host, source)
        report["capabilities"]["clock"] = {"status": "available"}
    except (EvidenceError, OSError, ValueError) as error:
        report["capabilities"]["clock"]["reason"] = str(error)
        report["capabilities"]["tray"]["reason"] = "Host/source evidence unavailable"
        return report

    if clock_only:
        report["capabilities"]["tray"]["reason"] = "Tray analysis was not requested"
    else:
        try:
            accepted, failures = [], []
            for path in candidates:
                try:
                    tray = load_image(prepared[path])
                    layout = tray_layout(tray, logs)
                    candidate = dict(profile)
                    add_tray(candidate, tray, layout)
                    accepted.append((candidate, tray))
                except (EvidenceError, OSError, ValueError) as error:
                    failures.append(Path(path).name + ": " + str(error))
            require(len(accepted) == 1,
                    "Expected one verified tray implementation, found " + str(len(accepted))
                    + (". " + " / ".join(failures) if failures else ""))
            profile, tray = accepted[0]
            images["tray"] = tray
            report["capabilities"]["tray"] = {"status": "available"}
        except (EvidenceError, OSError, ValueError) as error:
            report["capabilities"]["tray"]["reason"] = str(error)
            report["warnings"].append("Tray capability unavailable: " + str(error))

    try:
        clocks = [images["taskbar"], images["shell"]]
        for image in clocks:
            image.recheck()
        report["checks"] = collect_checks(clocks)
    except (EvidenceError, OSError, ValueError) as error:
        report["checks"] = []
        report["capabilities"] = {
            "clock": {"status": "unavailable", "reason": str(error)},
            "tray": {"status": "unavailable", "reason": str(error)},
        }
        return report
    if "tray" in images:
        try:
            images["tray"].recheck()
            report["checks"] = collect_checks(images.values())
        except (EvidenceError, OSError, ValueError) as error:
            for key in ("tray", "tray_abi", "tray_geometry", "tray_entries"):
                profile.pop(key, None)
            report["capabilities"]["tray"] = {"status": "unavailable", "reason": str(error)}
            report["warnings"].append("Tray final verification failed: " + str(error))
    report["profile"] = profile
    return report


def write_report(path, report):
    data = (json.dumps(report, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8")
    require(len(data) <= MAX_REPORT_BYTES, "Compatibility report exceeds size limit")
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("xb") as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--system-root", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True, help="New JSON report path")
    parser.add_argument("--symbol-cache", type=Path, required=True)
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--clock-only", action="store_true")
    args = parser.parse_args()
    try:
        output = args.output.resolve()
        require(not output.exists(), "Output report already exists")
        require(not output.is_relative_to(args.system_root.resolve()),
                "Output must be outside the Windows input directory")
        report = probe(args.system_root, args.symbol_cache, args.offline, args.clock_only)
        write_report(output, report)
        print(json.dumps({"schema": SCHEMA, "output": str(output),
                          "capabilities": report["capabilities"]}, ensure_ascii=False), flush=True)
        return 0 if report["profile"] else 2
    except (EvidenceError, OSError, ValueError) as error:
        print(json.dumps({"schema": SCHEMA, "error": str(error)}, ensure_ascii=False), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
