"""A fake media player on the session bus, for tests of what shows and does what a player's controls say.

`python3 mpris.py NAME DESKTOP_ENTRY TITLE LENGTH LOG [ART_URL ...]` takes the bus name `org.mpris.MediaPlayer2.NAME` and
serves the two MPRIS interfaces over plain D-Bus (the standard library only: the test box has no D-Bus binding). It is paused at the start of a track
of LENGTH seconds, plays and pauses when asked, moves by `Seek` and `SetPosition`, and appends one line to LOG for each call it
heard (`Play`, `Pause`, `Next`, `Previous`, `Seek 10.0`, `SetPosition 30.0`), so a test reads what a button did. With ART_URLs
the track names the first as its cover, and each `Next` moves to the next.
"""

from __future__ import annotations

import os
import socket
import struct
import sys
import time

IFACE_ROOT = "org.mpris.MediaPlayer2"
IFACE_PLAYER = "org.mpris.MediaPlayer2.Player"
OBJECT = "/org/mpris/MediaPlayer2"
PROPERTIES = "org.freedesktop.DBus.Properties"


class Writer:
    """A message body: values are aligned as D-Bus aligns them, from the start of the body."""

    def __init__(self) -> None:
        self.data = bytearray()

    def align(self, size: int) -> None:
        self.data.extend(b"\0" * (-len(self.data) % size))

    def u32(self, value: int) -> None:
        self.align(4)
        self.data += struct.pack("<I", value)

    def i64(self, value: int) -> None:
        self.align(8)
        self.data += struct.pack("<q", value)

    def double(self, value: float) -> None:
        self.align(8)
        self.data += struct.pack("<d", value)

    def string(self, value: str) -> None:
        raw = value.encode()
        self.u32(len(raw))
        self.data += raw + b"\0"

    def signature(self, value: str) -> None:
        self.data.append(len(value))
        self.data += value.encode() + b"\0"

    def value(self, signature: str, value) -> None:
        """One value of `signature`: s, o, b, x, d, u, as, a{sv} (a dict of (signature, value)) or v ((signature, value))."""
        match signature:
            case "s" | "o":
                self.string(value)
            case "b":
                self.u32(1 if value else 0)
            case "x":
                self.i64(value)
            case "d":
                self.double(value)
            case "u":
                self.u32(value)
            case "v":
                inner, content = value
                self.signature(inner)
                self.value(inner, content)
            case "as":
                self.array(4, lambda w: [w.string(item) for item in value])
            case "a{sv}":

                def entries(w: Writer) -> None:
                    for key, item in value.items():
                        w.align(8)
                        w.string(key)
                        w.value("v", item)

                self.array(8, entries)
            case _:
                raise ValueError(f"cannot write {signature}")

    def array(self, alignment: int, items) -> None:
        self.align(4)
        length_at = len(self.data)
        self.data += b"\0\0\0\0"
        self.align(alignment)
        start = len(self.data)
        items(self)
        struct.pack_into("<I", self.data, length_at, len(self.data) - start)


class Reader:
    def __init__(self, data: bytes) -> None:
        self.data = data
        self.at = 0

    def align(self, size: int) -> None:
        self.at += -self.at % size

    def u32(self) -> int:
        self.align(4)
        (value,) = struct.unpack_from("<I", self.data, self.at)
        self.at += 4
        return value

    def i64(self) -> int:
        self.align(8)
        (value,) = struct.unpack_from("<q", self.data, self.at)
        self.at += 8
        return value

    def string(self) -> str:
        length = self.u32()
        value = self.data[self.at : self.at + length].decode()
        self.at += length + 1
        return value

    def signature(self) -> str:
        length = self.data[self.at]
        value = self.data[self.at + 1 : self.at + 1 + length].decode()
        self.at += length + 2
        return value

    def double(self) -> float:
        self.align(8)
        (value,) = struct.unpack_from("<d", self.data, self.at)
        self.at += 8
        return value

    def variant(self):
        signature = self.signature()
        return signature, {
            "s": self.string,
            "o": self.string,
            "x": self.i64,
            "d": self.double,
            "b": lambda: bool(self.u32()),
            "u": self.u32,
        }[signature]()


class Bus:
    def __init__(self, address: str) -> None:
        path = address.split("path=", 1)[1].split(",")[0]
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.connect(path)
        self.sock.sendall(b"\0AUTH EXTERNAL " + str(os.getuid()).encode().hex().encode() + b"\r\nBEGIN\r\n")
        self.buffer = b""
        # The server answers OK on its own line before the first message.
        while b"\r\n" not in self.buffer:
            self.buffer += self.sock.recv(4096)
        self.buffer = self.buffer.split(b"\r\n", 1)[1]
        self.serial = 0

    def send(self, kind: int, fields: dict[int, tuple[str, object]], body: Writer | None = None) -> int:
        self.serial += 1
        body_bytes = bytes(body.data) if body else b""
        # The fixed part of the header is 12 bytes, so the fields' array starts at the offset D-Bus aligns it from.
        message = Writer()
        message.data += struct.pack("<BBBBII", ord("l"), kind, 0, 1, len(body_bytes), self.serial)

        def put(w: Writer) -> None:
            for code, (signature, value) in fields.items():
                w.align(8)
                w.data.append(code)
                w.signature(signature)
                if signature == "g":
                    w.signature(value)
                else:
                    w.value(signature, value)

        message.array(8, put)
        message.align(8)
        self.sock.sendall(bytes(message.data) + body_bytes)
        return self.serial

    def read(self) -> tuple[int, dict[int, object], Reader, int]:
        while len(self.buffer) < 16:
            self.buffer += self._more()
        _, kind, _, _, body_length, serial, fields_length = struct.unpack("<BBBBIII", self.buffer[:16])
        total_header = 16 + fields_length
        total_header += -total_header % 8
        while len(self.buffer) < total_header + body_length:
            self.buffer += self._more()
        message, self.buffer = self.buffer[: total_header + body_length], self.buffer[total_header + body_length :]
        fields: dict[int, object] = {}
        reader = Reader(message[:total_header])
        reader.at = 16
        end = 16 + fields_length
        while reader.at < end:
            reader.align(8)
            code = message[reader.at]
            reader.at += 1
            signature = reader.signature()
            fields[code] = (
                reader.signature() if signature == "g" else reader.u32() if signature == "u" else reader.string()
            )
        return kind, fields, Reader(message[total_header:]), serial

    def _more(self) -> bytes:
        data = self.sock.recv(65536)
        if not data:
            raise SystemExit(0)
        return data


class Player:
    def __init__(self, name: str, entry: str, title: str, length: float, log: str, arts: tuple[str, ...] = ()) -> None:
        self.name, self.entry, self.title, self.length, self.log = name, entry, title, length, log
        # The covers the track names (`mpris:artUrl`), the first at the start and the next after each `Next`.
        self.arts = arts
        self.art = 0
        self.status = "Paused"
        self.moved = 0.0
        self.since = time.monotonic()

    def position(self) -> float:
        elapsed = time.monotonic() - self.since if self.status == "Playing" else 0.0
        return min(self.length, max(0.0, self.moved + elapsed))

    def set_position(self, seconds: float) -> None:
        self.moved = min(self.length, max(0.0, seconds))
        self.since = time.monotonic()

    def say(self, line: str) -> None:
        with open(self.log, "a") as out:
            out.write(line + "\n")

    def properties(self, interface: str) -> dict[str, tuple[str, object]]:
        if interface == IFACE_ROOT:
            return {
                "CanQuit": ("b", False),
                "CanRaise": ("b", False),
                "HasTrackList": ("b", False),
                "Identity": ("s", self.name.capitalize()),
                "DesktopEntry": ("s", self.entry),
                "SupportedUriSchemes": ("as", []),
                "SupportedMimeTypes": ("as", []),
            }
        return {
            "PlaybackStatus": ("s", self.status),
            "LoopStatus": ("s", "None"),
            "Rate": ("d", 1.0),
            "Shuffle": ("b", False),
            "Metadata": (
                "a{sv}",
                {
                    "mpris:trackid": ("o", "/track/1"),
                    "mpris:length": ("x", int(self.length * 1_000_000)),
                    "xesam:title": ("s", self.title),
                    "xesam:artist": ("as", ["An artist"]),
                    "xesam:album": ("s", "An album"),
                    **({"mpris:artUrl": ("s", self.arts[self.art])} if self.arts else {}),
                },
            ),
            "Volume": ("d", 1.0),
            "Position": ("x", int(self.position() * 1_000_000)),
            "MinimumRate": ("d", 1.0),
            "MaximumRate": ("d", 1.0),
            "CanGoNext": ("b", True),
            "CanGoPrevious": ("b", True),
            "CanPlay": ("b", True),
            "CanPause": ("b", True),
            "CanSeek": ("b", True),
            "CanControl": ("b", True),
        }


def run(name: str, entry: str, title: str, length: float, log: str, arts: tuple[str, ...] = ()) -> None:
    bus = Bus(os.environ["DBUS_SESSION_BUS_ADDRESS"])
    player = Player(name, entry, title, length, log, arts)

    def reply(fields: dict[int, object], serial: int, signature: str = "", body: Writer | None = None) -> None:
        answer: dict[int, tuple[str, object]] = {5: ("u", serial)}
        if 7 in fields:
            answer[6] = ("s", fields[7])
        if signature:
            answer[8] = ("g", signature)
        bus.send(2, answer, body)

    def announce() -> None:
        body = Writer()
        body.string(IFACE_PLAYER)
        body.value("a{sv}", {"PlaybackStatus": ("s", player.status)})
        body.value("as", [])
        bus.send(
            4,
            {1: ("o", OBJECT), 2: ("s", PROPERTIES), 3: ("s", "PropertiesChanged"), 8: ("g", "sa{sv}as")},
            body,
        )

    hello = bus.send(
        1,
        {
            1: ("o", "/org/freedesktop/DBus"),
            2: ("s", "org.freedesktop.DBus"),
            3: ("s", "Hello"),
            6: ("s", "org.freedesktop.DBus"),
        },
    )
    request = Writer()
    request.string(f"org.mpris.MediaPlayer2.{name}")
    request.u32(0)
    bus.send(
        1,
        {
            1: ("o", "/org/freedesktop/DBus"),
            2: ("s", "org.freedesktop.DBus"),
            3: ("s", "RequestName"),
            6: ("s", "org.freedesktop.DBus"),
            8: ("g", "su"),
        },
        request,
    )
    del hello
    while True:
        kind, fields, body, serial = bus.read()
        if kind != 1:
            continue
        interface, member = fields.get(2, ""), fields.get(3, "")
        if interface == PROPERTIES and member == "GetAll":
            out = Writer()
            out.value("a{sv}", player.properties(body.string()))
            reply(fields, serial, "a{sv}", out)
        elif interface == PROPERTIES and member == "Get":
            wanted, key = body.string(), body.string()
            signature, value = player.properties(wanted)[key]
            out = Writer()
            out.value("v", (signature, value))
            reply(fields, serial, "v", out)
        elif interface == PROPERTIES and member == "Set":
            reply(fields, serial)
        elif interface == IFACE_PLAYER:
            heard = {
                "Play": lambda: setattr(player, "status", "Playing"),
                "Pause": lambda: setattr(player, "status", "Paused"),
                "PlayPause": lambda: setattr(player, "status", "Paused" if player.status == "Playing" else "Playing"),
                "Next": lambda: setattr(player, "art", (player.art + 1) % max(1, len(player.arts))),
                "Previous": lambda: None,
            }
            if member in heard:
                moved = player.position()
                heard[member]()
                player.set_position(moved)
                player.say(member)
                announce()
            elif member == "Seek":
                offset = body.i64() / 1_000_000
                player.set_position(player.position() + offset)
                player.say(f"Seek {offset}")
            elif member == "SetPosition":
                body.string()
                seconds = body.i64() / 1_000_000
                player.set_position(seconds)
                player.say(f"SetPosition {seconds}")
            reply(fields, serial)
        else:
            reply(fields, serial)


if __name__ == "__main__":
    run(sys.argv[1], sys.argv[2], sys.argv[3], float(sys.argv[4]), sys.argv[5], tuple(sys.argv[6:]))
