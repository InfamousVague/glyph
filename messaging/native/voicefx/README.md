[![Uplink Voice FX · View the latest CI results](https://raw.githubusercontent.com/UplinkMessenger/Uplink/project-status/voicefx.svg)](https://uplinkmessenger.com/tests/?repo=voicefx)

[![Voice FX CI](https://uplinkmessenger.com/ci-badges/voicefx.svg)](https://github.com/UplinkMessenger/voicefx/actions/workflows/test.yml?query=branch%3Amain)

Process microphone audio before it reaches the call. The native library handles noise suppression, gain and limiting.

**[Audio settings](https://uplinkmessenger.com/docs/calls/)  ·  [C headers](include/)  ·  [Integration guide](GUIDE.md)**

Run the microphone and music tests on macOS with the Xcode command line tools.

```sh
sh test/run.sh
sh test/run_pack.sh
```
