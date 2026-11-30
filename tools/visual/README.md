# Visual tests

`cargo xtask visual` runs every scenario of `scenarios/` in its own Arro window, with a
fresh copy of `project/` and a fresh state folder whose settings come from
`settings.json` (dark theme, no caret blink). Its `shot:NAME` steps draw the window into
pictures, and the run compares each picture with the accepted one of the same name.

    cargo xtask visual --near 3800,700           # compare, write target/visual/report.html
    cargo xtask visual --only menus --accept     # take the new pictures of one scenario

The accepted pictures live under `DIR/baseline` (`--dir DIR`, `target/visual` by
default) and belong to one machine: fonts, scaling and the GPU change the smoothing of
the text. `--near X,Y` opens the windows on the display of that point; `ARRO_VISUAL_NEAR`
sets it for every run. A picture differs when more than `--max-pixels` pixels (50 by
default) moved by more than a small step of a channel.

A scenario starts with `window-size:WIDTHxHEIGHT`, so every picture has one size, closes
what the window opened on its own with `hide-tools` and `close-notification`, and ends
with `quit`. Steps are those of `--script`, see `crates/ui/panels/src/script.rs`.
