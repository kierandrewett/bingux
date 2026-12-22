"""A stand-in for the status daemon's metrics feed (`$XDG_RUNTIME_DIR/bingux/metrics-v1.sock`).

It serves one JSON record a second to whoever connects, with the keyboard layouts and the hardware lists the shell reads from
the same feed. `values` can be changed while it runs; the next record carries the change.
"""

from __future__ import annotations

import json
import socket
import threading
import time
from pathlib import Path

LAYOUTS = [
    {"type": "xkb", "id": "us", "shortName": "US", "displayName": "English (US)"},
    {"type": "xkb", "id": "gb", "shortName": "UK", "displayName": "English (UK)"},
    {"type": "xkb", "id": "de", "shortName": "DE", "displayName": "German"},
]

GIB = 1 << 30


def processes() -> list[dict]:
    return [
        {
            "pid": 100 + n,
            "name": name,
            "executable": f"/usr/bin/{name}",
            "cpuPercent": cpu,
            "memoryBytes": mem * (1 << 20),
            "threads": 3,
            "startTime": 1000 + n,
            "state": "R" if cpu > 10 else "S",
        }
        for n, (name, cpu, mem) in enumerate(
            [
                ("gnoblin", 12.5, 310),
                ("foot", 3.0, 42),
                ("firefox", 25.0, 1200),
                ("pipewire", 1.0, 18),
                ("bash", 0.0, 6),
            ]
        )
    ]


class MetricsFeed(threading.Thread):
    def __init__(self, path: Path):
        super().__init__(daemon=True)
        self.path = path
        self.stop_event = threading.Event()
        self.sample = 0
        self.started = time.time()
        self.values: dict = {
            "cpu": 100.0,
            "used": 5 * GIB // 10,
            "total": 8 * GIB,
            "receive": 0,
            "send": 0,
            "current": 0,
            "layouts": True,
        }
        self.listener: socket.socket | None = None

    def record(self) -> bytes:
        v = self.values
        self.sample += 1
        body = {
            "protocolVersion": 1,
            "type": "metrics",
            "cpuPercent": v["cpu"],
            "memoryTotalBytes": v["total"],
            "memoryUsedBytes": v["used"],
            "networkReceiveBytesPerSecond": v["receive"],
            "networkTransmitBytesPerSecond": v["send"],
            "desktopStateAvailable": bool(v["layouts"]),
            "inputSources": LAYOUTS if v["layouts"] else [],
            "currentInputSource": LAYOUTS[v["current"]] if v["layouts"] else None,
            "screenSharing": False,
            "microphoneInUse": False,
            "locationInUse": False,
            "extra": {
                "sampledAtMs": self.sample,
                "logicalCpus": 4,
                "cpuCores": [{"id": n, "usage": min(100.0, v["cpu"])} for n in range(4)],
                "load1": 0.5,
                "load5": 0.4,
                "load15": 0.3,
                "swapUsedBytes": 0,
                "swapTotalBytes": 2 * GIB,
                "diskReadBytesPerSecond": 0,
                "diskWriteBytesPerSecond": 0,
                "hardware": {
                    "cpuModel": "Test CPU",
                    "kernel": "Linux test",
                    "cpuMhz": 3000,
                    "uptimeSeconds": 3600,
                    "processCount": 5,
                    "runningProcesses": 1,
                    "threads": 15,
                    "gpus": [],
                    "storage": [{"path": "/", "totalBytes": 100 * GIB, "availableBytes": 60 * GIB}],
                    "processes": processes(),
                    "processesSampledAtMs": self.sample,
                },
            },
        }
        return json.dumps(body, separators=(",", ":")).encode() + b"\n"

    def run(self) -> None:
        self.path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        self.path.unlink(missing_ok=True)
        listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        listener.bind(str(self.path))
        listener.listen(4)
        listener.settimeout(0.2)
        self.listener = listener
        with listener:
            while not self.stop_event.is_set():
                try:
                    connection, _ = listener.accept()
                except TimeoutError:
                    continue
                connection.settimeout(None)
                threading.Thread(target=self.feed, args=(connection,), daemon=True).start()
        self.path.unlink(missing_ok=True)

    def feed(self, connection: socket.socket) -> None:
        with connection:
            while not self.stop_event.is_set():
                try:
                    connection.sendall(self.record())
                except OSError:
                    return
                self.stop_event.wait(1)

    def close(self) -> None:
        self.stop_event.set()
        self.join(timeout=3)
