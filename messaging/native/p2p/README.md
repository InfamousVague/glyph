[![Uplink peer-to-peer networking · View the latest CI results](https://raw.githubusercontent.com/UplinkMessenger/Uplink/project-status/p2p.svg)](https://uplinkmessenger.com/tests/?repo=p2p)

[![P2P CI](https://uplinkmessenger.com/ci-badges/p2p.svg)](https://github.com/UplinkMessenger/p2p/actions/workflows/test.yml?query=branch%3Amain)

Connect two devices directly over QUIC. A link helper can carry traffic when the direct path fails.

**[Routes guide](https://uplinkmessenger.com/docs/routes/)  ·  [Network reference](REFERENCE.md)  ·  [C interface](include/ghost_p2p.h)**

Build the Rust library from the repository root.

```sh
cargo build --release --locked
```

The [test workflow](.github/workflows/test.yml) also brings in fixtures from the Uplink app.
