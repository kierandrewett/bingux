#!/usr/bin/env python3
"""What the compositor's process holds with every shell plugin loaded: anonymous memory and each library's private dirty pages.

    GNOBLIN_PREFIX=PREFIX BINGUX_SHELL_TARGET=shell/target tests/desktop/shell-memory-all.py \\
        [--renderer software|gles] [--mode 2560x1440] [--scale 1] [--supersample 1] [--settle 15] [--out FILE.json] \\
        [--jemalloc DIR]

`shell-memory.py` adds plugins one at a time and reads `smaps_rollup`; this reads `/proc/PID/smaps` of the compositor once, with
every plugin of `gnoblin/bingux.kdl` running as the installed session runs them, and splits the private dirty pages by mapping:
the anonymous mappings and heap on one side, each `libbingux_shell_*.so` on the other (its `.data`, `.bss` and relocated pages,
which every plugin library copy has for itself). The wallpaper is a 3840x2160 picture, as on a desktop.

With `--jemalloc DIR` the session runs under jemalloc's sampling profiler (`libjemalloc.so.2`, `prof_final` and a dump about every
64 MB allocated), which writes `jeprof.PID.*.heap` files to DIR when the compositor ends: `tests/desktop/shell-memory-heap.py`
reads them by plugin and by call site. The profiler changes the totals; use the profile for where memory goes, and the run
without it for how much.

Numbers are in KiB.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from bxdesktop import Session, Stack  # noqa: E402
from bxdesktop.kdl import SHIPPED, SessionConfig, shipped_plugin  # noqa: E402
from bxdesktop.session import processes_in_namespace  # noqa: E402

PICTURE = "Pictures/wallpaper.png"
LIBRARY = re.compile(r'^(?P<block>\S+) \{\n(?:[^}]*?\n)??\s+path "[^"]*/lib(?P<lib>bingux_shell_\w+)\.so"', re.M)
FIELDS = ("Size", "Rss", "Pss", "Shared_Clean", "Shared_Dirty", "Private_Clean", "Private_Dirty", "Anonymous", "Swap")
HEADER = re.compile(r"^([0-9a-f]+)-([0-9a-f]+) (\S+) ([0-9a-f]+) \S+ (\d+)\s*(.*)$")


def plugin_blocks() -> list[tuple[str, str]]:
    """Each plugin block of `gnoblin/bingux.kdl`, in file order, with the crate that builds its library."""
    found = []
    for match in LIBRARY.finditer(SHIPPED.read_text()):
        found.append((match["block"], "bingux-shell-" + match["lib"].removeprefix("bingux_shell_").replace("_", "-")))
    return found


def wallpaper_png() -> bytes:
    """A 3840x2160 picture with detail (a flat colour would compress to nothing and show nothing of a real one)."""
    import io

    import numpy as np
    from PIL import Image

    rng = np.random.default_rng(7)
    x = np.linspace(0, 255, 3840, dtype=np.float32)[None, :, None]
    y = np.linspace(0, 255, 2160, dtype=np.float32)[:, None, None]
    base = np.concatenate([x + 0 * y, y + 0 * x, (x + y) / 2], axis=2)
    noise = rng.integers(-12, 12, size=(2160, 3840, 3)).astype(np.float32)
    picture = np.clip(base + noise, 0, 255).astype(np.uint8)
    out = io.BytesIO()
    Image.fromarray(picture).save(out, format="PNG", compress_level=1)
    return out.getvalue()


def smaps(pid: int) -> list[dict]:
    """Every mapping of `pid` with its path and the fields of `FIELDS` in KiB."""
    mappings: list[dict] = []
    for line in Path(f"/proc/{pid}/smaps").read_text().splitlines():
        header = HEADER.match(line)
        if header:
            mappings.append(
                {
                    "start": header[1],
                    "end": header[2],
                    "perms": header[3],
                    "path": header[6] or "[anon]",
                    **dict.fromkeys(FIELDS, 0),
                }
            )
            continue
        key, _, rest = line.partition(":")
        if key in FIELDS and mappings:
            mappings[-1][key] = int(rest.split()[0])
    return mappings


def summary(mappings: list[dict]) -> dict:
    """Private dirty pages, rss and pss by what maps them: the anonymous mappings, the heap, each plugin library, the rest."""
    groups: dict[str, dict[str, int]] = {}
    for mapping in mappings:
        path = mapping["path"]
        name = path.rsplit("/", 1)[-1] if path.startswith("/") else path
        if name.startswith("libbingux_shell_"):
            key = name
        elif path in ("[anon]", "[heap]", "[stack]") or path.startswith("[stack"):
            key = "[anon]" if path == "[anon]" else path
        elif path.startswith("/"):
            key = "(other files)"
        else:
            key = path
        group = groups.setdefault(key, {"mappings": 0, **dict.fromkeys(FIELDS, 0)})
        group["mappings"] += 1
        for field in FIELDS:
            group[field] += mapping[field]
    plugins = {key: value for key, value in groups.items() if key.startswith("libbingux_shell_")}
    total = dict.fromkeys(FIELDS, 0)
    for value in groups.values():
        for field in FIELDS:
            total[field] += value[field]
    return {
        "groups": groups,
        "plugin_libraries": {field: sum(value[field] for value in plugins.values()) for field in FIELDS},
        "total": total,
    }


def label(pid: int) -> str:
    try:
        words = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
    except OSError:
        return ""
    return " ".join(word.decode(errors="replace") for word in words[:4]).strip()


def anon_kib(pid: int) -> int:
    try:
        for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
            if line.startswith("Pss_Anon:"):
                return int(line.split()[1])
    except OSError:
        pass
    return 0


def compositor_pid(session: Session) -> int:
    """The process that holds the plugins: the `gnoblin` process with the most anonymous memory."""
    candidates = [pid for pid in processes_in_namespace(session.namespaces.get("pid")) if "gnoblin" in label(pid)]
    return max(candidates, key=anon_kib)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--renderer", default="software", choices=("software", "gles", "vulkan"))
    parser.add_argument("--mode", help="the output's mode, WIDTHxHEIGHT (default: the headless output's own)")
    parser.add_argument("--scale", type=float, default=1.0)
    parser.add_argument("--supersample", type=float, default=1.0)
    parser.add_argument("--settle", type=float, default=15.0, help="seconds the plugins idle before the reading")
    parser.add_argument(
        "--jemalloc", type=Path, help="run under jemalloc's profiler and write the heap dumps to this directory"
    )
    parser.add_argument("--only", help="comma-separated plugin blocks to load (default: every plugin of bingux.kdl)")
    parser.add_argument(
        "--trim",
        action="store_true",
        help="also read the process after glibc's malloc_trim(0): memory the allocator holds unused",
    )
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()

    stack = Stack.discover(desktop="plugins")
    blocks = []
    for block, crate in plugin_blocks():
        if args.only and block not in args.only.split(","):
            continue
        library = stack.shell_plugin(crate)
        if library is None:
            raise SystemExit(f"{crate} is not built (set BINGUX_SHELL_TARGET)")
        blocks.append(shipped_plugin(block, library))
    names = [block.name for block in blocks]

    env: dict[str, str] = {}
    artefacts = Path(tempfile.mkdtemp(prefix="shell-memory-all-"))
    if args.jemalloc:
        args.jemalloc.mkdir(parents=True, exist_ok=True)
        env["LD_PRELOAD"] = "/usr/lib/x86_64-linux-gnu/libjemalloc.so.2"
        env["MALLOC_CONF"] = "prof:true,lg_prof_sample:16,prof_final:true,prof_prefix:/logs/jeprof"
    if args.trim:
        shim = stack.repo / "build" / "shell-memory" / "trim.so"
        shim.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(
            ["cc", "-shared", "-fPIC", "-O1", "-o", str(shim), str(Path(__file__).with_name("shell-memory-trim.c"))],
            check=True,
        )
        env["LD_PRELOAD"] = str(shim)
    home = {
        ".config/bingux/bingux.toml": f'[desktop]\nwallpaper = "{{home}}/{PICTURE}"\n',
        PICTURE: wallpaper_png(),
    }
    config = SessionConfig(renderer=args.renderer, plugins=tuple(blocks))
    result: dict = {
        "renderer": args.renderer,
        "mode": args.mode,
        "scale": args.scale,
        "supersample": args.supersample,
        "plugins": names,
    }
    session = Session(stack, artefacts, name="memory-all", desktop="plugins", config=config, services=(), env=env)
    home_text = session.home
    session.home_files = {
        key: (value.replace("{home}", home_text) if isinstance(value, str) else value) for key, value in home.items()
    }
    with session as desktop:
        output = desktop._objects("output")[0]["id"]
        settings = []
        if args.mode:
            settings.append(f"mode={args.mode}@60.000")
        if args.scale != 1.0:
            settings.append(f"scale={args.scale}")
        if args.supersample != 1.0:
            settings.append(f"supersample={args.supersample}")
        if settings:
            desktop.gnoblinctl("output", "call", str(output), "apply", *settings)
        desktop.wait_until(
            lambda: all(
                next((row for row in desktop._gnoblin_json("plugin", "list") if row["name"] == name), {}).get("state")
                == "running"
                for name in names
            ),
            120,
            "the plugins to run",
        )
        time.sleep(args.settle)
        pid = compositor_pid(desktop)
        result["compositor_pid"] = pid
        result["output"] = desktop._objects("output")[0]
        mappings = smaps(pid)
        result["smaps"] = summary(mappings)
        result["top_anonymous_mappings"] = sorted(
            (m for m in mappings if m["path"] == "[anon]"), key=lambda m: -m["Private_Dirty"]
        )[:12]
        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
            if line.startswith(("VmRSS", "RssAnon", "RssFile", "RssShmem")):
                key, _, rest = line.partition(":")
                result.setdefault("status", {})[key] = int(rest.split()[0])
        big = [m for m in mappings if m["path"] == "[anon]" and m["Private_Dirty"] >= 1024]
        result["anonymous_over_1_mib"] = {"mappings": len(big), "private_dirty": sum(m["Private_Dirty"] for m in big)}
        if args.trim:
            # glibc's malloc_trim(0) through the preloaded handler: what it gives back was free memory the allocator kept.
            os.kill(pid, signal.SIGUSR2)
            time.sleep(3.0)
            trimmed = summary(smaps(pid))
            result["after_trim"] = {
                "anon_private_dirty": trimmed["groups"]["[anon]"]["Private_Dirty"],
                "heap_private_dirty": trimmed["groups"].get("[heap]", {}).get("Private_Dirty", 0),
            }
        if args.jemalloc:
            # The profiler writes its final dump when the compositor ends: end it here and take the dump before the session's root goes.
            os.kill(pid, signal.SIGTERM)
            deadline = time.monotonic() + 60
            while Path(f"/proc/{pid}").exists() and time.monotonic() < deadline:
                time.sleep(0.2)
            time.sleep(1.0)
            for dump in (desktop.root / "logs").glob("jeprof.*"):
                shutil.copy2(dump, args.jemalloc / dump.name)
            result["heap_dumps"] = sorted(path.name for path in args.jemalloc.glob("jeprof.*"))
    text = json.dumps(result, indent=2)
    if args.out:
        args.out.write_text(text + "\n")
    groups = result["smaps"]["groups"]
    print(
        f"plugins: {len(names)}  renderer {args.renderer}  mode {args.mode or 'default'}  scale {args.scale}  supersample {args.supersample}"
    )
    print(
        f"[anon] Private_Dirty {groups['[anon]']['Private_Dirty'] / 1024:.1f} MiB   [heap] {groups.get('[heap]', {}).get('Private_Dirty', 0) / 1024:.1f} MiB"
    )
    libraries = result["smaps"]["plugin_libraries"]
    print(
        f"plugin libraries Private_Dirty {libraries['Private_Dirty'] / 1024:.1f} MiB  Rss {libraries['Rss'] / 1024:.1f} MiB"
    )
    for key, value in sorted(groups.items(), key=lambda item: -item[1]["Private_Dirty"]):
        print(f"  {key:44} {value['Private_Dirty'] / 1024:8.2f} MiB private dirty  {value['Rss'] / 1024:8.2f} MiB rss")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
