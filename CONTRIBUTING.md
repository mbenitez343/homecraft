# Contributing

Bugs, ideas and pull requests are welcome. If it's a big change, open an issue first so we can talk about it before you spend time on it.

I mostly work on this on weekends, so I may take a bit to answer.

## Before a pull request

```sh
cargo fmt
cargo clippy --all-targets
cargo clippy -p homecraft --features webos   # the code that only runs on the TV
cargo test
```

If you change something on screen, look at it with `--screenshot` (see `--help`) and add the picture to the pull request. Try it with a couple of styles, and with OLED mode.

GitHub builds an `.ipk` for every pull request, in the checks, so you can try your change on a TV without the webOS kit. It shows "Test build", and it installs over the normal Homecraft.

I apply the changes by hand, so your pull request may show up as closed instead of merged. Your name stays on the commit.

## Translations

Copy `assets/i18n/en.json`, translate it, and add the language to the list in `crates/ui/src/i18n.rs`. The tests check that nothing is missing. The fonts have Latin, Greek and Cyrillic letters, so other alphabets need a font first.

## Licence

Homecraft is under the [PolyForm Noncommercial License](LICENSE), and contributions come in under the same one.
