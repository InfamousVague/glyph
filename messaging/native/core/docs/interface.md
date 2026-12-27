# Build an interface on Uplink

The core handles the conversations. Your host draws them and gives Rust access to the device. Pick the [features you need](areas.md) and check [what your platform supplies](platforms.md).

## Try one conversation

Install Rust through rustup and Dart 3.11 or later. From the core repository, run the [test](../dart/test/local_chat_test.dart). Dart builds the native library. The test runs the [program](../dart/example/local_chat.dart) with a small WebSocket relay on a free local port.

```sh
cd dart
dart pub get
dart test test/local_chat_test.dart
```

To try the same program with [Uplink Relay](https://github.com/UplinkMessenger/relay), open a second terminal in the relay repository.

```sh
dart pub get
dart run bin/relay.dart --host 127.0.0.1 --port 8787
```

In the core's `dart` directory, run the program.

```sh
dart run example/local_chat.dart ws://127.0.0.1:8787/hub
```

It prints **Sam: Hello, Jo!**. Stop the relay with Ctrl+C.

Jo and Sam are temporary accounts in the same process. Each starts with the other's public key as a known friend. Both sign in to the relay. Jo sends a message. Sam waits to read it before replying. Jo prints the incoming chat row. This example skips friend discovery, keeps everything in memory and opens one link per person.

## Start a host

1. Use the [Dart package](../dart/) from the same revision as the library. Call `await open()` first. A [browser](how-it-works.md#in-a-browser) fetches the library at this point.
2. Implement [`Host`](../dart/lib/src/core.g.dart) for the parts you use. Create a `Core(host)` for each active account. The example uses one-shot setup. For a long-lived app, register each part with [`Core.add(CorePart(...))`](../dart/lib/src/running.dart).
3. Fill `kept` with saved strings, including empty entries for new names. Use `under` for prefixes. Write updates from `keep` in order. Load byte blocks through `blocks` and handle changes with `keepBlock`. Restore secrets from the system store separately.
4. In `begin`, start that part with its current inputs. The Dart host calls it again after a failed turn, so keep it safe to repeat. Set the account with `signedIn`. For relay sign-in, supply keys and a device ID, start the link and wait for `LinkPhase.up`.
5. Cancel subscriptions you no longer use. Save pending network state with `netSave()`, finish storage writes, close your sockets and await `core.end()` before reusing its files.

## Ask and listen

A short call like `publicKey` returns at once. Work such as `routeKeys` can finish later. A **turn** changes a running core. Turns run in order. Completing `friendSend` means the core handled the command. Watch the chat for a reply.

A **watch** such as `rail()` sends its current value and then a new value when it changes. A **feed** starts with a full list, then sends changes. For `chats()`, keep a map keyed by thread number.

```dart
final rows = <int, ChatLine>{};
final subscription = core.chats().listen((page) {
  if (page.whole) rows.clear();
  for (final id in page.gone) {
    rows.remove(id);
  }
  for (final row in page.chats) {
    rows[row.id] = row;
  }
});
```

## Answer the core

A turn can ask the host for work. For example, `linkDial` asks you to open a socket. Report the result with `linkOpened` or `linkFailed`. Forward received frames to `linkHeard` in order. Keep the link and line numbers so events from an old socket stay separate. Report a closed socket with `linkClosed`.

Other questions need a return value. For `linkSign`, return the signature from the key for that link. The Dart host sends the answer back on the original ticket. Throw an exception if the service is unavailable. Never report a write as saved before it succeeds. A timeout counts as no answer, usually after one minute.

## Use another language

- Build the library with `cargo build --lib`. Generate the calls and questions from the same source as the [Dart generator](../src/bindings.rs). Numbers depend on table order. Check `uplink_contract()` against your generated value before making a call.
- Follow the [wire format](../src/wire.rs) and the [C entry points](../src/door.rs). Allocate input with `uplink_room`. Passing it to `uplink_call` transfers ownership. Check for a null result, read the output with `uplink_len` and release it with `uplink_free`. Use a worker for slow calls. `uplink_ask` posts to a Dart VM port.
- Read the [outcome and ticket](../src/calls.rs) in the first eight bytes. For a running core, prefix each request with its 32-bit ID and the current time in Unix milliseconds as a signed 64-bit integer. Include a 32-bit subscription ID for a watch or feed. Serialize turns per core.
- Start with `_begin` and restore each part through `_know`. After each successful turn's return value, read the [parcel](../src/running.rs). Save strings and blocks, deliver updates and handle questions. Replace the wake timer with the parcel's absolute deadline, or cancel it if absent. Send `_wake` when due.
- Return `_said` with the original ticket and encoded answer, or no bytes on failure. Ticket zero needs no reply. Ignore late replies from a previous run. Use `_unwatch` to cancel a subscription and `_end` to close.
- A refusal can mean a full disk. An unreadable request calls for checking the binding and library versions. After a failed turn, reopen from saved state and subscribe again. The [Dart loop](../dart/lib/src/running.dart) shows the order.
