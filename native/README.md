# Native components

C and C++ QML plugins, built by the top-level `Makefile` rather than Cargo. Standalone C programs live in `../helpers/`, and the rule for where a program goes is there.

| Directory       | What it is                                                         |
| --------------- | ------------------------------------------------------------------ |
| `effects/`      | QML plugin for the background effect (`ext-background-effect-v1`). |
| `text-layout/`  | QML plugin for document text layout and spacing.                   |
| `wayland-sync/` | QML plugin for launch activation over Wayland.                     |
