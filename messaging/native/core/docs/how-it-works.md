# How the core works

| Piece | What it does |
| --- | --- |
| [src/door.rs](../src/door.rs) | The only way in: six C functions that carry bytes, the same for every call there is or will be. They hand out room for a request, answer it, and take the room back, wiped |
| [src/calls.rs](../src/calls.rs) | The table of calls. A call is a Rust function written once, inside `calls!` |
| [src/wire.rs](../src/wire.rs) | How numbers, texts, bytes, lists and records are written: little-endian, in order, with nothing between them |
| [src/bindings.rs](../src/bindings.rs) | Writes [core.g.dart](../dart/lib/src/core.g.dart), the Dart function for each call, with its types and its doc |
| [dart](../dart/) | The Dart package that asks it, once for a library and once for a browser. Flutter and Dart build the library through [its hook](../dart/hook/build.dart), for a Mac, Windows, Linux, Android and iPhone |
| [web](../web/) | The same core as WebAssembly, and the worker a browser runs it in |

## Calls

A call in `now` is answered at once, on the thread that asked. It is short and keeps nothing. A call in `aside` goes to a thread of the core's own and answers when it is done, so it may take its time, read files and keep things. In a browser the first kind runs in the page and the second in a worker.

Both sides carry a number made from every name and type in the table, and compare it before the first call. A core of another build is an error the app stops at.

A call can fail in two ways. `CoreRefusal` is the world outside: a full disk, a file that is gone. `CoreFault` is a mistake in the core or in what it was given. It ends that call and not the app, and says only where in the source it happened, never what was being worked on.

## A core that runs

What has to be remembered lives in a [`Core`](../src/running.rs). An app has one, and adds each part to it with what it kept for that part last time. It has no thread, clock, disk or network of its own. Everything that happens to it is a **turn**, an ordinary function given the core: a tap, a message that came, the time it asked to be woken at. Turns are answered one after another, away from the thread that asked, and each hands over what it changed:

- what is to be **kept**, by name. Conversations go to a database of the core's own; a browser, which has none, is handed them in blocks
- what the **watches** now see. A watch is a function of the core that a screen looks at, sent again only where it comes out different. A **feed** is one that says everything once and from then on only what changed, as a list of a thousand conversations does
- **questions** for the app, such as sending something. The answer is another turn, and none within a minute counts as no
- when it wants to be **woken**

So the same turns in the same order always end the same way, and a test can play days of them in a moment. A turn that fails takes with it all that core knew. The app opens it again from what was kept, and its watches go on.

The engines in a running core include: the order of the app's rail ([src/rail.rs](../src/rail.rs)), friends ([src/people](../src/people/)) and conversations with them ([src/chats](../src/chats/)), how what is said in those goes between devices ([src/friends](../src/friends/)), circles with their rooms and keys ([src/circles](../src/circles/)), what the devices of an account keep the same ([src/account/shared.rs](../src/account/shared.rs), [src/sign_ins](../src/sign_ins/)), the chats of spaces ([src/spaces/room](../src/spaces/room/)), the chat that is open, with what waits for later ([src/open_chat](../src/open_chat/)), money, the lock, the vault, agents, and the network ([src/net](../src/net/)): the links to relays, the switchboard that finds the way to someone, where an account and its other devices are, who goes on under new keys, and which relay to use.

## Where things are

| Folder | What it knows |
| --- | --- |
| [src/packets](../src/packets/) | What goes from one device to another: how it is sealed, cut and joined, and what came before |
| [src/relays](../src/relays/) | A connection to a relay, which relays there are, which to use, and how a request to one is signed |
| [src/account](../src/account/) | The account: its words, keys and backup, signing in and its devices, the profile, starting over with new keys, and what its devices keep the same |
| [src/signed](../src/signed/) | What an account signs for others to believe: where it lives, that it moved, whom it vouches for |
| [src/people](../src/people/) | Friends by username: who asked whom, what they say of themselves, who is vouched for and introduced, and whether each username still leads to them |
| [src/chats](../src/chats/) | Conversations with friends |
| [src/clone](../src/clone/) | Copying a Discord server, from the channel picker and first circle page through message pages, attachments, progress, cancellation and reading the v1 archive |
| [src/friends](../src/friends/) | Who is a friend, what goes to them and to groups of them until they have it, and how the account's devices come to hold the same |
| [src/open_chat](../src/open_chat/) | One chat as it is read and written in, of any kind: the rows its messages make, where a message goes and what a failure does, and what waits for later |
| [src/spaces](../src/spaces/) | What is said in a space and who may say it, what a device keeps of it, and in `room` all that happens in its chat |
| [src/circles](../src/circles/) | A circle's signed record, every change to it, and the keys its members share |
| [src/linked](../src/linked/) | The chats of accounts at other apps: what is held, shown and kept of them, and which of them deserve an alert |
| [src/helpers](../src/helpers/) | How the programs that talk to those apps are spoken with, one for each: their lines, signing in and out, what each says and is asked for, and which program is fetched |
| [src/work](../src/work/) | Links in a chat, the selection of work accounts, refreshes and retries, service actions, GitHub previews and Notion boards |
| [src/assistant](../src/assistant/) | The chats with Claude, Codex and a model on the computer: their messages and tasks, what is asked of a model's service, and how a computer works on a task |
| [src/talk](../src/talk/) | Calls: who is in one and connected to whom, what rings, whispers, and the music played to it |
| [src/shared_files](../src/shared_files/) | The running core keeps the lists for spaces and My files, orders uploads and downloads, plans each folder sync pass and runs Drop. The host carries out HTTP and disk requests and keeps the list, transfer queue and folder journal. |
| [src/packs](../src/packs/) | Runs plugin rules in batches, keeps the installed and development copies, and checks reviews, withdrawals and marketplace listings. The device handles storage, networking and wallet signatures |
| [src/recaps](../src/recaps/) | What a model on the device is asked about chats and what it said, the topics a person follows, and their day, their week and the widgets made of it |
| [src/money](../src/money/) | A wallet's payments and what they cost, a wallet connected over WalletConnect, Stardust, the cards that chats show of these, and usernames on the chain |
| [src/locks](../src/locks/) | The app's lock and what opens it, and a person's vault of logins and notes, which friends may be let into |
| [src/agents](../src/agents/) | Whom a person lets write for them, such as a coding assistant, and what they report to those who look after the app |
| [src/search](../src/search/) | What someone looks for: messages among all that a device holds, people, settings and emoji, what a search is narrowed to, and the searches they saved |
| [src/list](../src/list/) | The list of all of a person's chats, whatever they came by: its order, its tabs, what is counted, and which chats are one person's |
| [src/automod](../src/automod/) | What in a text or a name breaks the rules of the space it is said in, however it is hidden |
| [src/sign_ins](../src/sign_ins/) | Sign-in methods and prompts, the pages to open, approval and pairing, which networks are switched on, and how their connections stand |
| [src/crypto](../src/crypto/) | Keys, signatures, hashes and seals, for all of these |
| [src/database.rs](../src/database.rs) | One file on a device, in which each of these has tables of its own. What a turn changes is kept together or not at all |

## Adding to it

1. Write the function inside `calls!` in the module it belongs to, in `now`, `aside`, `turn`, `watch` or `feed`, with a doc comment. New record types go in `wire!`, lists of names in `names!`. What a core asks of the app goes in `questions!` in [src/running.rs](../src/running.rs).
2. Run `make`. It writes `core.g.dart` again and runs the tests, which fail if the file is out of date.
3. Test what it answers in Rust. What an app does with it is tested in the app.

The files in [vectors](../vectors/) are what other implementations made, for the core to be held to. A comment that names a file under `lib/` means the app's.

## Recorded examples

[Recap requests](../src/recaps/requests.rs) prepare the input and lookup name for a summary. Each batch of a long message gives its original length in UTF-16 units, so the app can show the source even where the prompt has shorter spaces.

[Work addresses](../vectors/work_v1.json) are hand-written examples for the Dart and Rust readers. Each row gives an address and its service, kind, identifier, account, part, uncertainty and lookup key, or null. Message rows give the text, limit and ordered keys.

[Work accounts and replies](../vectors/work_reads_v1.json) cover the vault's field order, HTTP status and retry counts, and how a GraphQL answer is read. These examples also await replay.

[Work cards](../vectors/work_cards_v1.json) pair a post from a helper with the item a chat can show before the service answers. A null result keeps the original card.

The [usage recording](../vectors/analytics_v1.json) covers queued events while the device is offline, the saved and sent forms, and the timing of each batch. Its [replay](../src/analytics/tests.rs) uses a clock and replies from the recording.

[Game names, music players, note paragraphs and look codes](../vectors/small_v1.json) have hand-written cases shared with the app. Look codes are recorded as their prefix and decoded bytes.

[Sign-in timing](../vectors/signin_timing_v1.json) gives hand-written deadlines in milliseconds and the manual checks accepted at each time. The app and core use the same cases.

The [stream examples](../vectors/stream_v1.json) cover ranges, seeking and incomplete writes. Their held intervals are half open. The wire sends inclusive first and last byte positions. The device writes the bytes before the little-endian slot numbers and acknowledges both with `stream_stored`.

The hand-written [call media examples](../vectors/call_media_v1.json) cover the gains at each edit of a recording's mix and the frame chosen when two clocks drift.

## In a browser

A page has to fetch the core before it can ask it anything, so an app does three things:

1. Awaits `core.open()` as it starts, before anything that signs, seals or reads a picture. On a computer or a phone this does nothing.
2. Puts `uplink_core.wasm` and `uplink_core.js` beside its page: `node web/build.mjs FOLDER`.
3. Lets the page run WebAssembly, with `'wasm-unsafe-eval'` in its content policy.
