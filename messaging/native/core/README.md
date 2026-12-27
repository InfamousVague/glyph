<div align="center">
<a href="https://uplinkmessenger.com/tests/?repo=core">
  <picture>
    <source media="(max-width: 650px)" srcset="https://raw.githubusercontent.com/UplinkMessenger/core/readme-status/core-mobile.svg">
    <img width="100%" src="https://raw.githubusercontent.com/UplinkMessenger/core/readme-status/core.svg" alt="Uplink's core. One core under every screen. Open the latest test results on Linux, Windows and macOS.">
  </picture>
</a>
</div>

<p align="center">
  <strong>Everything <a href="https://github.com/UplinkMessenger/Uplink">Uplink</a> knows and does, in one Rust library.</strong><br>
  <a href="docs/interface.md"><b>Build an interface</b></a> &nbsp; · &nbsp;
  <a href="docs/how-it-works.md"><b>How it works</b></a> &nbsp; · &nbsp;
  <a href="docs/areas.md"><b>Find a feature</b></a> &nbsp; · &nbsp;
  <a href="docs/platforms.md"><b>Platforms</b></a> &nbsp; · &nbsp;
  <a href="docs/plugins.md"><b>Make a plugin</b></a>
</p>

Chats, calls, files, accounts, encryption and the network live here. Uplink's screens are Flutter, but nothing in the core knows what draws it, so a command line or a native app can use it too.

## Build it

Install [Rust](https://rustup.rs), then:

```sh
make          # write the Dart bindings and run the tests
make dart     # test it from Dart
make check    # formatting and clippy
```

[MIT License](LICENSE) · [Third-party notices](NOTICE.md)
