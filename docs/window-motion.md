# Window motion

A window opens by growing in and closes by shrinking and fading out. It travels into its dock icon when it is minimised and out of
it when it comes back. Each of these can be turned round: ask for the opposite while it plays and the
window goes on from where it is on screen, with no jump and no restart.

| What happens                | What you see                                             | Time   |
| --------------------------- | -------------------------------------------------------- | ------ |
| A window opens              | It grows from 90 % to its size and fades in              | 280 ms |
| A window closes             | It shrinks to 94 % and fades out                         | 180 ms |
| A dialog opens or closes    | It opens to its height from a line, or folds back to one | 100 ms |
| A window is minimised       | It shrinks toward its dock icon and fades out            | 400 ms |
| A window is restored        | It grows out of its dock icon                            | 400 ms |
| A window maximises or tiles | It grows or shrinks to its new size                      | 250 ms |
| A workspace is switched     | The windows slide by one screen width                    | 250 ms |

The closing of a window plays whoever asked for it: the close button of the title bar, a key, or the program itself. A program that
asks a question first ("Save changes?") leaves its window as it was until it goes.

## Turn the motion off

Reduced motion (`reduced-motion true` in the `appearance` section of `config.kdl`) makes all of these motions instant.

Open and close are played by the `window-motion` plugin. `gnoblin/bingux.kdl` loads it and switches Gnoblin's bundled
`window-fades` off, since two would fade a window twice:

```kdl
window-fades false
window-motion {
    path "/usr/lib/bingux/plugins/libbingux_shell_window_motion.so"
}
```

The plugin takes no setting. Without it, windows open and close at once. The maximise and minimise times and curves are the
`maximize-*` and `minimize-*` settings of the `window-state` block. The design and the numbers behind it are in
`design/surfaces/window-motion.md`.
