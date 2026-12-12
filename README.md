# Homecraft

A homebrew catalogue for rooted LG webOS TVs. I made it because I wanted something quicker and nicer to use with the remote than the Homebrew Channel's list.

![Homecraft](screenshots/home.png)

Apps are grouped by category on the left. You can sort them A–Z or with your installed ones first, and pin the ones you use most so they stay at the top. Each app's page shows its screenshots and what's new in its latest version.

When there are updates they show up at the top, with their notes, and you can update one app or all of them at once. If you want, Homecraft can update them by itself, though it never touches the Homebrew Channel. Homecraft updates itself too.

You can add repos from the app, or scan a QR code and paste the link from your phone, which is a lot easier than typing with the remote. A GitHub project link also works as a repo. The first time you open it, it brings in the repos you already have in the Homebrew Channel.

There are four styles to pick from in Settings (Classic, Liquid Glass, Material and Mono), and each one has an OLED mode.

It doesn't replace the Homebrew Channel, it runs on top of it. You need a rooted TV with the Homebrew Channel installed.

## Install it

1. In the Homebrew Channel settings, add this repo:

   ```
   https://raw.githubusercontent.com/mbenitez343/homecraft/main/repo.json
   ```

2. Install Homecraft from the list.

That's it. From then on it finds its own updates.

You can also download the `.ipk` from [Releases](https://github.com/mbenitez343/homecraft/releases) and install it with webOS Dev Manager.

## For app authors

Homecraft reads the same repo format as the Homebrew Channel, so if your repo works there it works here.

If you want your app in the right category, add `"category"` to it in your `repo.json`. It takes one of: `multimedia`, `internet`, `game`, `launcher`, `screensaver`, `amblight`, `utility` or `system`.

You don't need a repo at all if your app is on GitHub. If your latest release has the `.ipk`, people can add your project link and install it from there.

## Bugs and ideas

Open an [issue](https://github.com/mbenitez343/homecraft/issues). The source isn't public yet.

## License

Free for any noncommercial use, under the [PolyForm Noncommercial License 1.0.0](LICENSE). The licences for SDL2, Inter and Luma come inside the app.
