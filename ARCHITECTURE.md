# How Homecraft is put together

## Crates

- `crates/core` has no SDL and no network, so all of it can be tested on a computer. It parses repos (`repo`, `url`), works out what a source link points at (`source`), merges everything into one catalogue (`catalog`, `category`, `order`, `version`) and keeps the settings (`config`).
- `crates/ui` has the renderer (`gfx`, `text`), the styles (`theme`), the translations (`i18n`) and the screens (`app`). It knows nothing about the network or the TV.
- `crates/app` is the executable: the window and event loop (`main`), and everything that waits for something (`http`, `repos`, `icons`, `companion`, `backend`). `webos` and `luna` are only built for the TV, with the `webos` feature.

The screens are plain state. Keys, text and the pointer go in, drawing comes out, and whatever has to happen outside (install, open an app, save a setting) comes out as an `Action`. `state` carries those out and gives the UI its new data.

The main thread only handles input and draws. Network, image decoding, installs and opening apps run on worker threads. The exception is saving the settings, which is quick.

## Working with the Homebrew Channel

Homecraft installs through `org.webosbrew.hbchannel.service`, the same service the Homebrew Channel's own screen uses. It downloads the `.ipk`, checks its sha256 and installs it as root. An app without a sha256 is listed but can't be installed.

It also runs two shell commands as root through that service:

- On the first start, while the catalogue is already loading, one that copies the TV's web storage, where the Homebrew Channel keeps its repos. Homecraft reads the repo list from the copy and deletes it. The original is never opened.
- When it updates itself, one that waits for the new version to be in place and opens the app again, because the installer closes it.

Installs and uninstalls go one at a time through a queue (`state/jobs.rs`). Homecraft's own update always goes last. The Homebrew Channel is never updated without asking, and neither of the two can be uninstalled from Homecraft.

## Sources

A link ending in `.json` is a repo in the webosbrew format, or the manifest of a single app. A link to a project on GitHub, Codeberg or another Forgejo or Gitea site means its latest release: its `repo.json` if it has one, then its `*.manifest.json` files, then its `.ipk` files.

- **A source that stops answering keeps its apps.** Every answer is saved with its ETag, and the saved copy is used when the server fails, when the repo is deleted, or when the answer can't be read.
- **The saved copy is shown first**, and the network answer replaces it when it arrives. If one source is slow, the others don't wait for it.
- **GitHub releases are read from the web pages, not the API.** The API allows 60 requests an hour without a token, and that runs out quickly. The API is the fallback if the pages change, and gives the description of projects that only publish an `.ipk`.
- **Stars, downloads and sizes a source leaves out are looked up in the background** (`state/figures.rs`), once the list is on screen. Awesome webOS publishes its counts beside its index, GitHub's search gives the stars of 50 projects per request on a quota of its own, and a missing size is asked of the server that has the `.ipk`.
- **An installed app gets its updates from the source it came from.** Forks often keep the id of the original app, so a newer version somewhere else can be a different app. If its source goes away there are no updates until you pick another one on the app's page. Automatic updates only touch apps whose source is known (`Follows` in `catalog.rs`).
- **Several builds of an app in one source are its variants**, and you pick one. Updates bring the same one. If it isn't known which one is installed, Homecraft asks instead of guessing.
- **Release dates come from each project's releases feed**, because repos don't have them. They are only read when the list is sorted by date.
- **An app without screenshots shows the pictures in its project's README**, leaving out what doesn't look like a screenshot.
- **Homecraft itself only updates from the project it was built for**, `HOMECRAFT_FEED`, whatever other sources offer.
- **One bad entry never breaks a whole repo.** It is skipped with a warning.

The config and the saved copies live in `/media/developer/io.github.mbenitez343.homecraft`, which survives reboots and reinstalls. The config is written to a temporary file and renamed, with the previous one kept as a backup. You can also add sources over SSH by putting a `.json` file in `repos.d/` there, with one link or a list of them.

## Adding a source from the phone

The QR code opens a small page served by the TV (`companion.rs`). The server only runs while the code is on screen, only on the private IPv4 address of your network, and under a random path. Whatever the phone sends has to be confirmed with the remote.

Other apps can suggest a source too, by launching Homecraft with `{"launchMode": "addRepository", "url": "…"}`, as with the Homebrew Channel.

## Rendering

The layout is always 1920×1080 and gets scaled to the window. Rounded rectangles, shadows, text and icons share one shader and one buffer, so a frame is usually one or two draw calls. When nothing moves, nothing is drawn.

Colours come from the current style's palette (`theme.rs`). In OLED mode the background and the cards are pure black with a thin outline, so use `Palette::surface` for anything new, or it won't be visible there.
