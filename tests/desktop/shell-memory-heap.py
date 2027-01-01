#!/usr/bin/env python3
"""Reads a jemalloc heap profile of the compositor (`shell-memory-all.py --jemalloc DIR`) by plugin and by call site.

    tests/desktop/shell-memory-heap.py DIR/jeprof.PID.0.f.heap [--top 40] [--json FILE]

Every plugin is a library with its own copy of bingux-ui, Freya and Skia, and the compositor loads them all, so a live allocation
belongs to the plugin library whose code is nearest to the allocator in its stack (the innermost `libbingux_shell_*.so` frame); a stack
with none belongs to the compositor or to a system library. The libraries are read from the paths in the dump's `MAPPED_LIBRARIES`,
so run this where the session ran. Frames are named with `addr2line` (the libraries keep their symbol tables), demangled, and each
stack is put in a component by the first frame from the allocator outwards that names one (`COMPONENTS`).

Sizes are jemalloc's sampled live bytes, scaled back to the estimate of the whole heap the way `jeprof` does.
"""

from __future__ import annotations

import argparse
import json
import math
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

# (component, pattern over the demangled frame name), in the order they are tried from the allocator outwards.
COMPONENTS = (
    (
        "skia paragraph / text layout",
        re.compile(r"skia_textlayout|skparagraph|Paragraph|TextShaper|HarfBuzz|hb_|SkShaper|skunicode|icu|ICU"),
    ),
    (
        "skia fonts / glyphs",
        re.compile(
            r"SkFont|SkTypeface|SkStrike|SkGlyph|FT_|TT_|FreeType|Fontconfig|FcPattern|FcFont|SkScalerContext|SkFontMgr|SkFontScanner|SkRemoteGlyph"
        ),
    ),
    (
        "skia images / codecs",
        re.compile(
            r"SkImage|SkCodec|SkPng|SkJpeg|SkWebp|SkBitmap|SkPixmap|png_|jpeg_|SkMipmap|SkResourceCache|SkBitmapCache"
        ),
    ),
    (
        "skia GPU / surface",
        re.compile(
            r"Gr[A-Z]|SkSurface|skgpu|SkGpu|ganesh|SkDevice|SkBitmapDevice|SkRasterPipeline|SkPictureRecord|SkCanvas"
        ),
    ),
    ("skia other", re.compile(r"\bSk[A-Z]|skia_safe|skia_bindings|sk_sp|SkiaRenderer")),
    ("svg / icons", re.compile(r"svg|Svg|resvg|usvg|icon|Icon")),
    ("image decode", re.compile(r"image::|png::|jpeg|webp|gif|decode")),
    ("freya / torin layout", re.compile(r"freya|torin|accesskit")),
    ("bingux-ui", re.compile(r"bingux_ui")),
    ("bingux shell host", re.compile(r"bingux_shell_host")),
    ("a plugin's own code", re.compile(r"bingux_shell_")),
    ("gnoblin sdk / core", re.compile(r"gnoblin")),
    ("rust std / alloc", re.compile(r"alloc::|std::|core::|hashbrown|RawVec|Vec<|String")),
)
SAMPLE = re.compile(r"heap_v2/(\d+)")
LINE = re.compile(r"^\s*t\*:\s*(\d+):\s*(\d+)")


def parse(path: Path):
    """(sample period, stacks as (frames, count, bytes), mappings as (start, end, offset, path))."""
    lines = path.read_text(errors="replace").splitlines()
    period = int(SAMPLE.search(lines[0])[1])
    stacks, mappings = [], []
    index = 1
    while index < len(lines):
        line = lines[index]
        if line.startswith("@"):
            frames = [int(word, 16) for word in line[1:].split()]
            index += 1
            count = size = 0
            while index < len(lines) and lines[index].startswith(" "):
                match = LINE.match(lines[index])
                if match:
                    count, size = int(match[1]), int(match[2])
                index += 1
            stacks.append((frames, count, size))
            continue
        if line.startswith("MAPPED_LIBRARIES"):
            for mapped in lines[index + 1 :]:
                parts = mapped.split(None, 5)
                if len(parts) == 6 and parts[5].startswith("/"):
                    start, _, end = parts[0].partition("-")
                    mappings.append((int(start, 16), int(end, 16), int(parts[2], 16), parts[5]))
            break
        index += 1
    return period, stacks, mappings


def scaled(period: int, count: int, size: int) -> float:
    """jeprof's estimate of the bytes a sampled (count, bytes) stands for."""
    if count == 0 or size == 0:
        return 0.0
    average = size / count
    return size / (1 - math.exp(-average / period))


class Libraries:
    """Addresses to (library, virtual address in the file), with the LOAD segments read once per library."""

    def __init__(self, mappings):
        self.mappings = sorted(mappings)
        self.segments: dict[str, list[tuple[int, int, int]]] = {}

    def load_segments(self, library: str):
        if library not in self.segments:
            found = []
            out = subprocess.run(["readelf", "-lW", library], capture_output=True, text=True, check=False).stdout
            for line in out.splitlines():
                parts = line.split()
                if parts and parts[0] == "LOAD":
                    found.append((int(parts[1], 16), int(parts[2], 16), int(parts[4], 16)))  # offset, vaddr, filesz
            self.segments[library] = found
        return self.segments[library]

    def find(self, address: int):
        for start, end, offset, library in self.mappings:
            if start <= address < end:
                file_offset = address - start + offset
                for seg_offset, vaddr, size in self.load_segments(library):
                    if seg_offset <= file_offset < seg_offset + size:
                        return library, file_offset - seg_offset + vaddr
                return library, file_offset
        return None


def names(resolved: dict[int, tuple[str, int]]) -> dict[int, str]:
    """Function names for the addresses by one `addr2line` per library."""
    by_library: dict[str, list[tuple[int, int]]] = defaultdict(list)
    for address, (library, vaddr) in resolved.items():
        by_library[library].append((address, vaddr))
    out: dict[int, str] = {}
    for library, items in by_library.items():
        answer = subprocess.run(
            ["addr2line", "-f", "-C", "-e", library, *[hex(vaddr - 1) for _, vaddr in items]],
            capture_output=True,
            text=True,
            check=False,
        ).stdout.splitlines()
        for (address, _), function in zip(items, answer[0::2], strict=False):
            out[address] = function
    return out


def library_name(path: str) -> str:
    return path.rsplit("/", 1)[-1]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("heap", type=Path)
    parser.add_argument("--top", type=int, default=40)
    parser.add_argument("--json", type=Path)
    args = parser.parse_args()

    period, stacks, mappings = parse(args.heap)
    libraries = Libraries(mappings)
    resolved: dict[int, tuple[str, int]] = {}
    for frames, count, size in stacks:
        if count == 0:
            continue
        for frame in frames:
            if frame not in resolved:
                found = libraries.find(frame)
                if found:
                    resolved[frame] = found
    functions = names(resolved)

    by_plugin: dict[str, float] = defaultdict(float)
    by_component: dict[tuple[str, str], float] = defaultdict(float)
    by_site: dict[tuple[str, str, str], float] = defaultdict(float)
    total = 0.0
    for frames, count, size in stacks:
        weight = scaled(period, count, size)
        if not weight:
            continue
        total += weight
        owner = None
        for frame in frames:  # innermost first
            found = resolved.get(frame)
            if found and library_name(found[0]).startswith("libbingux_shell_"):
                owner = library_name(found[0]).removeprefix("libbingux_shell_").removesuffix(".so")
                break
        if owner is None:
            for frame in frames:
                found = resolved.get(frame)
                if found:
                    owner = "(" + library_name(found[0]).split(".so")[0] + ")"
                    break
            owner = owner or "(unresolved)"
        component = "other"
        for frame in frames:
            function = functions.get(frame, "")
            for name, pattern in COMPONENTS:
                if pattern.search(function):
                    component = name
                    break
            else:
                continue
            break
        named = [
            functions.get(frame, "?")
            for frame in frames
            if frame in functions and not library_name(resolved[frame][0]).startswith(("libjemalloc", "libc.so"))
        ]
        site = " < ".join(re.sub(r"<[^<>]*>", "<>", function)[:60] for function in named[:7] if function != "??")
        by_plugin[owner] += weight
        by_component[(owner, component)] += weight
        by_site[(owner, component, site)] += weight

    mib = 1024 * 1024
    print(f"live heap estimate {total / mib:.1f} MiB (sample period {period} bytes, {len(stacks)} stacks)\n")
    print("by owner:")
    for owner, weight in sorted(by_plugin.items(), key=lambda item: -item[1]):
        print(f"  {weight / mib:8.2f} MiB  {owner}")
    print("\nby component (all plugin libraries together):")
    merged: dict[str, float] = defaultdict(float)
    for (owner, component), weight in by_component.items():
        if not owner.startswith("("):
            merged[component] += weight
    for component, weight in sorted(merged.items(), key=lambda item: -item[1]):
        print(f"  {weight / mib:8.2f} MiB  {component}")
    across: dict[tuple[str, str], list[float]] = defaultdict(lambda: [0.0, 0])
    for (owner, component, site), weight in by_site.items():
        if not owner.startswith("("):
            across[(component, site)][0] += weight
            across[(component, site)][1] += 1
    print(f"\ntop {args.top} call sites, the plugins added together (plugins that hold one / MiB in all):")
    for (component, site), (weight, plugins) in sorted(across.items(), key=lambda item: -item[1][0])[: args.top]:
        print(f"  {weight / mib:7.2f} MiB  x{plugins:<2} {component}: {site}")
    print(f"\ntop {args.top} call sites of one plugin:")
    for (owner, component, site), weight in sorted(by_site.items(), key=lambda item: -item[1])[: args.top]:
        print(f"  {weight / mib:7.2f} MiB  [{owner}] {component}: {site}")
    if args.json:
        args.json.write_text(
            json.dumps(
                {
                    "total": total,
                    "by_owner": by_plugin,
                    "by_component": {f"{o}|{c}": w for (o, c), w in by_component.items()},
                    "sites": [
                        [o, c, s, w] for (o, c, s), w in sorted(by_site.items(), key=lambda item: -item[1])[:200]
                    ],
                },
                indent=2,
            )
            + "\n"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
