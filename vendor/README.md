# vendor

`degenview-eframe` is the crate of that name, 0.37.4, copied unchanged from crates.io but for one fix:
the 10 ms `sleep_if_invisible_or_minimized` is skipped for a viewport the app itself keeps hidden.
DegenView's root window is one, and it shares its thread with every visible window, which stood still
for those 10 ms several times a second.

To see the change: `diff -r ~/.cargo/registry/src/*/degenview-eframe-0.37.4 vendor/degenview-eframe`.
To go back: delete `[patch.crates-io]` and `exclude` from `Cargo.toml`, delete this folder, and run
`cargo update -p degenview-eframe --precise 0.37.4`.
