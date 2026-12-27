# Making a plugin

Run these commands from this repository. The author command checks a file with the same rules as Uplink. A successful build writes the canonical bytes and reports the SHA-256 that a reviewer can compare with the submitted package.

```sh
cargo run --bin uplink_plugin -- init myplugin myplugin.json --template=tool
cargo run --bin uplink_plugin -- check myplugin.json
cargo run --bin uplink_plugin -- build myplugin.json myplugin.uplinkplugin
```

Choose `tool`, `sounds` or `music` as the template. Add `--submission` to check or build with the Marketplace's requirements and `--app-version=1.2.3` to check against a particular app version. To convert an older file, use `migrate OLD.json NEW.json`. Existing output files are left alone unless you pass `--force`.
