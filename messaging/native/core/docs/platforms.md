# Platform services

Use the [interface guide](interface.md) to connect your host to Rust. For each feature you offer, handle its [requests](../src/running.rs). Send the result or failure back with the original ticket. Ticket zero needs no reply. Discard replies from a previous run.

## Host checklist

- **Storage** — Restore named strings and byte blocks on each open. Save changes by name. A null block means delete it. For [chat history](../src/chats/mod.rs), give Rust a writable [SQLite](../src/database.rs) path on disk or persist the blocks it returns when running without a file.
- **Secrets** — Report success for `keep_secret` only after saving the value. For `vault_write`, write the sealed slot first, then the record in the system secret store. Read the record back before reporting success with `vault_saved`.
- **Network** — Open the requested relay WebSocket. Preserve text and binary frames and their order. Report open, receive and close events with the original `link` and `line`, even after a new dial. Respect request timeouts in milliseconds. Replace the wake timer when the deadline changes. It is an absolute time in milliseconds. Cancel the timer if the deadline is absent.
- **Notifications** — Use the thread number to update a notice, open its conversation on a tap and clear it on `friend_notice_gone`. Apply the preview and lock settings before displaying any message text.
- **Sound** — Play [cues](../src/start/audio.rs) at the chosen volume. An empty byte array from `cue_scaled` means play the original WAV. Start or stop the incoming ring or outgoing ringback as `ring_play` requests.

The [Dart host loop](../dart/lib/src/running.dart) shows how to restore state, schedule wakes and answer requests.

## Platform examples

These examples draw on Uplink’s adapters. Choose equivalent services that suit your host.

| System | Storage and secrets | Network, notifications and sound |
| --- | --- | --- |
| Android | App-private files and a wrapping key in Android Keystore | Allow internet access. Use notification channels and MediaPlayer. |
| iOS | App container and Keychain | Use a relay socket and register for push if needed. Ask for notification permission and use AVAudioPlayer for cues. |
| macOS | Private profile directory and login Keychain | Allow outgoing connections in the sandbox. Use Notification Center and AVAudioPlayer. |
| Windows | Local profile and DPAPI under the current user | Use client sockets, in-app banners and PlaySound. |
| Linux | Private profile and Secret Service through libsecret | Use client sockets, in-app banners and media_kit. Handle an unavailable keyring. |
| [Browser](../src/start/browser.rs) | IndexedDB with a non-exportable WebCrypto key. Use Web Locks so one tab owns the device. | Use browser WebSockets, in-page alerts and audio enabled by user interaction. |
