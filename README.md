# Homecraft

I wanted something nicer than the Homebrew Channel's app list on my LG TV, so I made this. It's a native app, not a web page, so it's quick with the remote.

![Homecraft](screenshots/home.png)

Apps are sorted into categories on the left. When something has an update it shows up at the top, and you can update everything in one go. Homecraft updates itself the same way.

Adding a repo with the remote is painful, so you can scan a QR code and paste the link from your phone instead. A plain GitHub project link works too, it just takes the latest release. The first time it opens it brings over the repos you already had in the Homebrew Channel.

It doesn't replace the Homebrew Channel, it runs on top of it. You still need a rooted TV with the Homebrew Channel installed, because that's what actually installs things.

## Installing

In the Homebrew Channel settings, add this repo:

```
https://raw.githubusercontent.com/mbenitez343/homecraft/main/repo.json
```

Then install Homecraft from the list. You can also grab the `.ipk` from [Releases](https://github.com/mbenitez343/homecraft/releases) and install it with webOS Dev Manager. After that it keeps itself up to date.

## Bugs and ideas

Open an [issue](https://github.com/mbenitez343/homecraft/issues). The source isn't public yet.

## License

Free for any noncommercial use ([PolyForm Noncommercial 1.0.0](LICENSE)). The licences for SDL2, Inter and Luma come inside the app.
