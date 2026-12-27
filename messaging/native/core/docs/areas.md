# Choosing calls for a screen

Use this map after [starting the core](interface.md). The [Dart bindings](../dart/lib/src/core.g.dart) give the arguments and result types. Most calls below are methods on your running `Core`. Your app implements the `Host` callbacks.

## Open a profile

| Screen | First calls | What the host does |
| --- | --- | --- |
| [Startup](../src/start/mod.rs) | Supply saved data before `start`. Watch `footing()` for readiness. | Answer each non-null request from `startRead()` with `startReadBack` and its number. An empty string means no secret exists. Use `null` if the store could not answer. |
| Sign in | Begin with `entryBegin` and follow `entryPage(session)`. | Show the requested page. Pass its ticket back to `entryAdvance` with the user's choice. |
| [Pair a computer](../src/pair/mod.rs) | Call `pairBegin()` first. Use `pairOffer` on the computer and `pairScan` on the phone. Follow `pairState(line)`. | Display and scan the code, carry frames and ask for confirmation on both devices. |
| [Connection](../src/relays/link.rs) | Follow `relays()` for relay choices and `linkUpdates()` for connection changes. | Open sockets for `Host.linkDial`. Report `linkOpened`, `linkHeard` and `linkClosed` with the same link and line numbers. |
| [Profile](../src/me/mod.rs) | Use `profileBegin`, watch `profileNow()` and submit edits through `profileWords`. | Handle `profileTasks()` and return answers by ticket with `profileAnswer`. |
| [Settings](../src/settings/mod.rs) | After the chat database opens, use `settingsBegin`, then `settingsChange` for edits. | Apply `settingsChanges()` in order. Replace the local copy when `reset` is true. |

## Build the inbox

When `start` brings the account online, it loads people and friends. It also opens groups and circles unless the device is adopted. Skip the corresponding setup calls below for anything already open.

1. For separate setup, load the saved [people](../src/people/mod.rs) with `peopleBegin` and open messaging with `friendsBegin`. Watch `friendList()` for username friends. Call `peopleStart()` when the account is ready to exchange updates.
2. Follow [conversations](../src/chats/mod.rs) with `chats()`. Pass the chosen tab, search text and row changes to [`listShow`](../src/list/engine.rs). Give each open list its own view number.
3. Listen to `chatList(view)`. When `whole` is true, start with an empty list. Otherwise remove rows whose keys appear in either `gone` or `put`. Insert the new rows at their supplied indices. Use `badges(view)` for counts.
4. Give each [open chat](../src/open_chat/mod.rs) its own number in `openChat`. Supply `own` for a stored conversation. For other sources, pass messages to `openChatPut` oldest first. Draw `openChatRows(chat)` newest first. Remove gone rows before applying replacements.
5. To send to a friend, call `friendSend` and match `Host.friendsDid` by ticket. `openChatSends` only shows a pending row. When a view closes, cancel its subscriptions and call `openChatEnd` or `listEnd`.

For [scheduled messages](../src/open_chat/later.rs), call `schedule` and follow `scheduled()`. When `Host.plannedDue` fires, send the message and call `scheduleWent` with its ID and any error.

For [search](../src/search/mod.rs), provide the profile and local calendar to `searchBegin`, then give `searchPlaces` the places to search. Number each `searchAsk`. Keep listening to `searchAnswer()` for results with the current number in `ask`. More may arrive as content loads.

For [desktop alerts](../src/notices/mod.rs), use one session number for `noticesBegin` and `noticeSoon`. Each batch on `friendNotices()` is delivered once. Add local names and pictures before showing the system notification.

For [invitations](../src/people/choices.rs), pass friends, phone contacts and the search text to the top-level function `inviteCandidates`. For [phone texts](../src/texts/replies.rs), the top-level functions `smsChatsReply` and `smsMessagesReply` read the phone's replies.

## Add other conversations

| Feature | First calls | What the host does |
| --- | --- | --- |
| Group chat | Use `groupsBegin()` and create a group with `groupMake`. | Match `Host.friendsDid` by ticket to get the group ID for `groupSend`. |
| [Circles](../src/circles/turns.rs) | Restore keys with `circlesBegin`, then follow `circles()`. | Save changes from `Host.keepCircleKeys`. Keep the displayed order when `order` is absent. |
| [Space chat](../src/spaces/room/mod.rs) | Use `roomBegin`, follow `room(number)` and submit drafts with `roomSay`. | Handle `Host.roomSign` and `Host.roomSend`. Pass incoming packets to `roomHeard`. |
| [Calls](../src/talk/mod.rs) | Set up `callBegin`, enter with `callEnter` and follow `callNews(call)`. | Handle devices, peer connections and sound through `Host.callMedia`, `Host.callPeer` and `Host.callSound`. |
| [Linked services](../src/linked/accounts.rs) | Use `linkedBegin` and follow `linked(network)`. | Run the service helper. Write lines from `Host.linkedSay` and send replies back with `linkedCame`. |
| [Assistants](../src/assistant/engine.rs) | Open a chat with `assistantBegin`. Use `assistantWrite` and follow `assistantRows(who)`. | On a computer that runs tasks, use `assistantDesk` and handle `Host.assistantJob`. |
| [Local summaries](../src/recaps/engine.rs) | Use `recapOpen`, ask with `recapWant` and follow `recapRows()`. | Run the local model for `Host.recapModel`. Return its ticket to `recapAnswer`. |

## Connect device services

| Feature | First calls | What the host does |
| --- | --- | --- |
| [Shared files](../src/shared_files/book.rs) | Restore a long log in order with `filesRestore` before `filesBegin`. Follow `filesShown(space)`. | Handle relay requests and signatures through `Host.fileRequest` and `Host.fileSign`. Keep the transfer queue and folder journal. |
| [Plugins](../src/packs/turns.rs) | Supply installed copies to `packsBegin` and follow `packsShown()`. | For an install, write the files returned by a successful `packWant`. Report the outcome with `packWritten`. |
| [App lock](../src/locks/mod.rs) and [vault](../src/locks/outside.rs) | Start with `lockBegin` and `lockState()`. Use `vaultOpen` and `vaultItems()` for the vault. | For `Host.vaultWrite`, write the sealed file before the key store record. Read back the record and report the result through `vaultSaved`. |
| [Payments](../src/money/wallet.rs) | Use `walletBegin`, follow `wallet()` and submit an order with `walletPay`. | Show the request from `Host.walletAgree` and return the user's decision with `walletAgreed` and the same number. |
| [VPN](../src/money/vpn.rs) | Use `vpnBegin` and follow `vpnNow()`. | Bring the tunnel up or down for `Host.vpnUp` and `Host.vpnDown`. Report system changes with `vpnStateChanged`. |
| [Agents](../src/agents/mod.rs) | Use `agentsBegin` and follow `agentBook()` for grants. | Check `agentMaySend` before sending for an agent and call `agentSent` once sent. |
| [Work links](../src/work/accounts.rs) | Load accounts with `workOpen` and look up a link with `workRead`. | Fetch only when a new request is needed. Report attempts through `workAnswered` and completion through `workFinish`. |
| [Server import](../src/clone/engine.rs) | Start a Discord import with `cloneBegin` and watch `cloneProgress(run)`. | Carry out each `Host.cloneJob` and return `cloneResult` with the run and job numbers. |
