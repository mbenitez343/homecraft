# Security

Homecraft installs apps through a service that runs as root on the TV, so I take this seriously.

If you find a security problem, please don't open a public issue. Use [Report a vulnerability](https://github.com/mbenitez343/homecraft/security/advisories/new) instead, so I can fix it first. Only the latest version gets fixes.

## What you trust when you use it

- **Every source you turn on.** Its apps run on your TV, and through the Homebrew Channel they can get root. Homecraft doesn't review them. The sha256 it checks comes from the same source, so it catches a broken download, not a bad author.
- **This GitHub project**, for Homecraft's own updates. They aren't signed.
- **The Homebrew Channel's service**, which does the installs. It doesn't check that a package contains the app it says it does.

An app that you installed keeps getting its updates from the same source. If that source goes away, Homecraft doesn't take the app from another one unless you choose it.
