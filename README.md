# Homecraft

A homebrew catalogue for rooted LG webOS TVs. I made it because I wanted something quicker and nicer to use with the remote than the Homebrew Channel's list.

![Homecraft](screenshots/home.png)

Apps are grouped by category on the left. You can sort them by name, size, date, downloads or stars, or with your installed ones first, and pin the ones you use most so they stay at the top. New has the ones released or updated in the last three days. Each app's page shows its screenshots and what's new in its latest version.

When there are updates they show up at the top, with their notes, and you can update one app or all of them at once. If you want, Homecraft can update them by itself, though it never touches the Homebrew Channel. Homecraft updates itself too.

You can add repos from the app, or scan a QR code and paste the link from your phone, which is a lot easier than typing with the remote. A GitHub project link also works as a repo. The first time you open it, it brings in the repos you already have in the Homebrew Channel.

It comes with these sources, and you can turn off any of them in Settings:

| Source | What it has | |
|---|---|---|
| [webosbrew](https://repo.webosbrew.org) | The official Homebrew Channel repo | On |
| [awesome-webos](https://github.com/tolgakurtuluss/awesome-webos) | A community catalogue with many more apps | On |
| [Luma](https://github.com/ecklf/lg-luma) | The Luma launcher | On |
| [Glasshouse](https://github.com/rorygallagher2024/glasshouse) | The Glasshouse dashboard and launchers | On |
| [webosbrew non-free](https://repo.webosbrew.org) | The apps webosbrew keeps apart because their code isn't public | Off |

There are four styles to pick from in Settings (Classic, Liquid Glass, Material and Mono), and each one has an OLED mode. It speaks English, Spanish, German, French, Italian, Portuguese (Brazil), Dutch, Polish, Turkish and Russian.

It doesn't replace the Homebrew Channel, it runs on top of it. You need a rooted TV with the Homebrew Channel installed.

## Before you install it

- **Use it at your own risk.** I've only tested it on my own TV, a 75QNED86T6A with webOS 10.
- **The apps aren't mine and I don't review them.** They come from the sources above and the ones you add, and some of them get root on your TV. Only add sources you trust.
- **What it does as root:** it installs and uninstalls through the Homebrew Channel. The first time you open it, it also makes a copy of the TV's web storage to find the repos you already have, and deletes it right after.
- **What it connects to:** the sources that are on, and the sites their icons and screenshots are on. It doesn't collect anything about you.

Homecraft is not affiliated with LG, webOS, webosbrew or the Homebrew Channel.

## Install it

1. In the Homebrew Channel settings, add this repo:

   ```
   https://raw.githubusercontent.com/mbenitez343/homecraft/main/repo.json
   ```

2. Install Homecraft from the list.

That's it. From then on it finds its own updates.

You can also download the `.ipk` from [Releases](https://github.com/mbenitez343/homecraft/releases) and install it with webOS Dev Manager.

Since 0.3.11 GitHub builds that `.ipk` from the code here. If you want to check it, run `gh attestation verify <file> --repo mbenitez343/homecraft`.

## For app authors

Homecraft reads the same repo format as the Homebrew Channel, so if your repo works there it works here.

If you want your app in the right category, add `"category"` to it in your `repo.json`. It takes one of: `homemedia`, `streaming`, `multimedia`, `internet`, `game`, `launcher`, `screensaver`, `amblight`, `utility` or `system`.

You don't need a repo at all if your app is on GitHub. People can add your project link and install it from your latest release. It needs a `repo.json`, the app's `.manifest.json`, or an `.ipk` named the usual way, like `com.example.app_1.2.3_all.ipk`.

## Try it on your computer

It's written in Rust, with SDL2 and OpenGL ES. The same screens run in a window on your computer, so you don't need a TV to work on it. You need [Rust](https://rustup.rs), SDL2 and pkg-config: `brew install sdl2 pkgconf` on macOS, `sudo apt install libsdl2-dev pkg-config` on Debian and Ubuntu. If the linker can't find SDL2 on macOS, run `export LIBRARY_PATH="$(brew --prefix)/lib"` first.

```sh
cargo run -p homecraft             # with a few repos recorded in the project
cargo run -p homecraft -- --live   # with the real repos
cargo test
```

The arrows, Enter and Escape work as the remote, and typing searches. Installs are simulated here, nothing touches a TV. `--help` has the rest of the options, including how to take screenshots with a script.

## Build it for the TV

It works on macOS and Linux. The first script downloads the webOS NDK and SDL-webOS into `.build/` and checks their hashes.

```sh
rustup target add armv7-unknown-linux-gnueabi
sh tools/setup-webos.sh
sh tools/build-webos.sh
python3 tools/package-ipk.py       # leaves the .ipk in dist/
```

The last one needs Python 3.9 and [Pillow](https://pypi.org/project/pillow/).

A build like this one shows "Test build" and doesn't look for its own updates. If you want it to, set `HOMECRAFT_FEED` to your repo or GitHub project when you run `build-webos.sh`.

[ARCHITECTURE.md](ARCHITECTURE.md) explains how the code is organised and why some things are done the way they are.

## Bugs and ideas

Open an [issue](https://github.com/mbenitez343/homecraft/issues). I mostly work on this on weekends, so I may take a bit to answer. If you want to help, look at [CONTRIBUTING.md](CONTRIBUTING.md), and for security problems at [SECURITY.md](SECURITY.md).

## Thanks

- [Luma](https://github.com/ecklf/lg-luma), which showed me how fast a native app can be on these TVs. The Luna calls and the phone page started from its code.
- [webosbrew](https://github.com/webosbrew), for the Homebrew Channel. Without it none of this would be possible.
- [mariotaku](https://github.com/mariotaku), for the webOS toolchain and SDL-webOS, which Homecraft is built with, and for Dev Manager.
- [awesome-webos](https://github.com/tolgakurtuluss/awesome-webos), for keeping a catalogue with so many of the apps you see in Homecraft.
- Everyone who makes apps for these TVs, and the people on r/webos who told me what they were missing.

## License

Free for any noncommercial use, under the [PolyForm Noncommercial License 1.0.0](LICENSE). The code that comes from Luma is [MIT](licenses/luma-MIT.txt), the fonts are under the SIL Open Font License (in `assets/fonts`), and the libraries it includes are in [THIRD-PARTY.txt](licenses/THIRD-PARTY.txt). The recorded answers in `fixtures` and the app categories in `data` come from the projects they name, and the licence above doesn't cover them.
