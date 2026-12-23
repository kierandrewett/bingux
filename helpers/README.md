# Helpers

Small standalone programs written in C, built by the top-level `Makefile` (`make native`) rather than Cargo, and installed next to the shell. A plugin or the shell starts them as a child process; nobody runs them by hand.

| Directory          | Program                  | What it does                                                                                |
| ------------------ | ------------------------ | ------------------------------------------------------------------------------------------- |
| `audio-meter/`     | `bingux-audio-meter`     | Listens to the sound server and prints which streams play and how loud, as one JSON array.  |
| `image-clipboard/` | `bingux-image-clipboard` | Puts an image on the Wayland clipboard (`ext-data-control-v1`) for the screen capture tool. |

## Where a program goes

| Kind of program                                                                      | Directory   |
| ------------------------------------------------------------------------------------ | ----------- |
| A C or C++ library the QML runtime loads (a QML plugin)                              | `native/`   |
| A standalone C program started by the shell                                          | `helpers/`  |
| A Rust program that runs in the background or on behalf of the shell, built by Cargo | `services/` |
| A Rust app with a window                                                             | `apps/`     |
| A command-line tool a person runs                                                    | `tools/`    |

The language and the build decide it. A Rust helper (`bingux-helper`, `bingux-preview-host`) is a Cargo package in `services/`; a C helper has no Cargo manifest and lives here.
