[The run](https://github.com/InfamousVague/glyph/actions/runs/48922220375), 2026-12-12 03:09 UTC

# Code quality: Uplink 0.13.62

✅ **Nothing is worse than it has been.**

The first run: there is nothing to compare with yet. The next one is held to these numbers.

| | Lines | **Warnings** | **Unformatted** | **Untranslated** | **Unused files** | Unused names | Only tests use | Copied lines | Tangled | Long | Big files | Silenced |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Uplink | 325,963 | 153 | 1 | 1,269 | 29 | 108 | 117 | 8,460 | 81 | 70 | 25 | 64 |
| glacier-flutter | 11,105 | 1 | · | · | · | · | · | · | · | 1 | · | · |
| uplink-relay | 36,397 | 50 | · | · | · | 19 | 61 | 608 | 25 | 9 | 5 | 2 |
| uplink-p2p | 7,121 | 4 | 2 | · | · | · | · | 64 | 1 | · | 1 | 1 |
| uplink-voicefx | 1,097 | 8 | 1 | · | · | · | · | · | · | · | · | · |
| uplink-bridges | 26,877 | 11 | 3 | · | · | · | · | 1,399 | 6 | 3 | 3 | 10 |
| uplink-keys-extension | 2,058 | · | · | · | · | · | · | · | · | · | · | · |
| uplink-icons | 719 | · | · | · | · | · | · | · | 1 | · | · | · |
| uplink-notes | 46,259 | 2 | · | · | · | · | 157 | 76 | 11 | 4 | 4 | 5 |
| uplink-docs | 490 | · | · | · | · | · | · | · | · | · | · | · |
| uplink-crypto | 3,965 | · | · | · | · | · | 17 | 10 | · | · | · | · |
| uplink-routes | 2,516 | · | · | · | · | · | 4 | · | · | · | · | · |
| uplink-plugin-kit | 2,341 | · | · | · | · | · | 2 | 19 | 2 | · | · | · |
| uplink-voice | 4,596 | · | · | · | · | · | 5 | 41 | 1 | · | 1 | · |
| uplink-plugins | 0 | · | · | · | · | · | · | · | · | · | · | · |
| **All** | **471,504** | **229** | **7** | **1,269** | **29** | **127** | **363** | **10,677** | **128** | **87** | **39** | **82** |

None anywhere: TODOs.

More of a measure in **bold** than a repository has had turns a run red.

<details open><summary><b>Errors (3)</b></summary>

What an analyzer calls an error, not a warning.

- [`apps/relay/headless/pubspec.yaml:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/apps/relay/headless/pubspec.yaml#L1) `pub_get_fails` Because uplink_relay_headless depends on ghost_messaging from path which depends on uplink_routes from path, version solving failed.
- [`apps/relay/pubspec.yaml:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/apps/relay/pubspec.yaml#L1) `pub_get_fails` Because uplink_relay depends on ghost_messaging from path which depends on uplink_routes from path, version solving failed.
- [`native/voicefx/voicefx.c:271`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/voicefx/voicefx.c#L271) `arrayIndexOutOfBounds` Array 'x[384]' accessed at index 384, which is out of bounds.

</details>

<details open><summary><b>Warnings by rule (41 rules)</b></summary>

| Tool | Rule | How many | The first |
| --- | --- | --- | --- |
| dart | `unnecessary_import` | 49 | [`lib/files/local_thumbs.dart:12`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/files/local_thumbs.dart#L12) The import of 'file_kinds.dart' is unnecessary because all of the used elements are also provided b… |
| dart | `unintended_html_in_doc_comment` | 46 | [`lib/circles/circle.dart:517`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/circles/circle.dart#L517) Angle brackets will be interpreted as HTML. |
| oxlint | `eslint(no-unused-vars)` | 23 | [`tool/deploy-link.mjs:44`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/tool/deploy-link.mjs#L44) Identifier 'pathToFileURL' is imported but never used. |
| dart | `unawaited_return_in_try_block` | 11 | [`lib/account/recovery.dart:180`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/account/recovery.dart#L180) Returning a 'Future' without 'await' inside a try block. |
| dart | `avoid_print` | 11 | [`relay/lib/hub.dart:1593`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/hub.dart#L1593) Don't invoke 'print' in production code. |
| dart | `unused_import` | 9 | [`lib/ui/thread.dart:20`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/thread.dart#L20) Unused import: '../desktop/platform.dart'. |
| dart | `use_null_aware_elements` | 8 | [`lib/api/api.dart:187`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/api/api.dart#L187) Use the null-aware marker '?' rather than a null check via an 'if'. |
| staticcheck | `U1000` | 7 | [`sidecar/discord/guard.go:139`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/discord/guard.go#L139) const mostFile is unused |
| dart | `unused_element` | 6 | [`relay/test/admins_only_rooms_test.dart:36`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/test/admins_only_rooms_test.dart#L36) The declaration '_Install.copyOf' isn't referenced. |
| dart | `library_private_types_in_public_api` | 5 | [`relay/lib/hub.dart:1200`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/hub.dart#L1200) Invalid use of a private type in a public API. |
| dart | `file_names` | 5 | [`relay/test/audit_fix_A_test.dart:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/test/audit_fix_A_test.dart#L1) The file name 'audit_fix_A_test.dart' isn't a lower_case_with_underscores identifier. |
| dart | `invalid_use_of_visible_for_testing_member` | 4 | [`tool/net/live_files_test.dart:78`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/tool/net/live_files_test.dart#L78) The member 'FilesStore.forTest' can only be used within 'package:ghost_messaging/files/files_store.… |
| dart | `prefer_collection_literals` | 4 | [`lib/ui/ion_name.dart:97`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/ion_name.dart#L97) Unnecessary constructor invocation. |
| dart | `depend_on_referenced_packages` | 4 | [`test/analytics_test.dart:5`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/test/analytics_test.dart#L5) The imported package 'fake_async' isn't a dependency of the importing package. |
| clippy | `clippy::missing_safety_doc` | 4 | [`native/voicefx/deepfilter/src/lib.rs:16`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/voicefx/deepfilter/src/lib.rs#L16) unsafe function's docs are missing a `# Safety` section |
| dart | `curly_braces_in_flow_control_structures` | 3 | [`relay/lib/hub.dart:2309`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/hub.dart#L2309) Statements in an if should be enclosed in a block. |
| dart | `avoid_single_cascade_in_expression_statements` | 3 | [`test/plugin_filter_settings_test.dart:152`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/test/plugin_filter_settings_test.dart#L152) Unnecessary cascade expression. |
| dart | `unnecessary_cast` | 2 | [`relay/lib/public_relays.dart:636`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/public_relays.dart#L636) Unnecessary cast. |
| dart | `undefined_shown_name` | 2 | [`test/circle_admins_only_test.dart:21`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/test/circle_admins_only_test.dart#L21) The library 'package:ghost_messaging/voice/rtc.dart' doesn't export a member with the shown name 'V… |
| dart | `pub_get_fails` | 2 | [`apps/relay/headless/pubspec.yaml:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/apps/relay/headless/pubspec.yaml#L1) Because uplink_relay_headless depends on ghost_messaging from path which depends on uplink_routes f… |
| dart | `unnecessary_null_comparison` | 1 | [`test/support/figma_dump.dart:612`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/test/support/figma_dump.dart#L612) The operand can't be 'null', so the condition is always 'true'. |
| dart | `use_build_context_synchronously` | 1 | [`lib/main.dart:665`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/main.dart#L665) Don't use 'BuildContext's across async gaps. |
| dart | `prefer_function_declarations_over_variables` | 1 | [`test/circles_test.dart:234`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/test/circles_test.dart#L234) Use a function declaration rather than a variable assignment to bind a function to a name. |
| dart | `dangling_library_doc_comments` | 1 | [`relay/test/audit_2026_12_11_names_test.dart:2`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/test/audit_2026_12_11_names_test.dart#L2) Dangling library doc comment. |
| dart | `prefer_interpolation_to_compose_strings` | 1 | [`test/spotify_queue_test.dart:183`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/test/spotify_queue_test.dart#L183) Use interpolation to compose strings and values. |
| dart | `unnecessary_brace_in_string_interps` | 1 | [`tool/nameplates/render_test.dart:220`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/tool/nameplates/render_test.dart#L220) Unnecessary braces in a string interpolation. |
| shellcheck | `SC2034` | 1 | [`native/voicefx/test/run_pack.sh:13`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/voicefx/test/run_pack.sh#L13) size appears unused. Verify use (or export if used externally). |
| clippy | `clippy::redundant_closure` | 1 | [`native/p2p/src/node.rs:1454`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/p2p/src/node.rs#L1454) redundant closure |
| clippy | `clippy::unnecessary_lazy_evaluations` | 1 | [`native/p2p/src/vpn.rs:694`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/p2p/src/vpn.rs#L694) unnecessary closure used with `bool::then` |
| clippy | `clippy::manual_is_multiple_of` | 1 | [`native/p2p/src/mlkem.rs:242`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/p2p/src/mlkem.rs#L242) manual implementation of `.is_multiple_of()` |
| dart | `prefer_null_aware_operators` | 1 | [`lib/circles/circles.dart:1912`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/circles/circles.dart#L1912) Use the null-aware operator '?.' rather than an explicit 'null' comparison. |
| dart | `unnecessary_this` | 1 | [`relay/test/fed_support.dart:187`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/test/fed_support.dart#L187) Unnecessary 'this.' qualifier. |
| staticcheck | `S1024` | 1 | [`sidecar/discord/servers.go:198`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/discord/servers.go#L198) should use time.Until instead of t.Sub(time.Now()) |
| staticcheck | `SA1019` | 1 | [`sidecar/matrix/audit_2026_12_11_test.go:47`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/matrix/audit_2026_12_11_test.go#L47) (*maunium.net/go/mautrix/crypto/attachment.EncryptedFile).Encrypt is deprecated: this makes a copy … |
| staticcheck | `SA1012` | 1 | [`sidecar/signal/main.go:1425`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/signal/main.go#L1425) do not pass a nil Context, even if a function permits it; pass context.TODO if you are unsure about… |
| staticcheck | `SA4000` | 1 | [`sidecar/twitter/main_test.go:970`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/twitter/main_test.go#L970) identical expressions on the left and right side of the '\|\|' operator |
| dart | `unnecessary_string_interpolations` | 1 | [`relay/test/market_test.dart:346`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/test/market_test.dart#L346) Unnecessary use of string interpolation. |
| cppcheck | `shiftTooManyBitsSigned` | 1 | [`native/voicefx/music_pack.c:79`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/voicefx/music_pack.c#L79) Shifting signed 32-bit value by 31 bits is implementation-defined behaviour |
| cppcheck | `arrayIndexOutOfBounds` | 1 | [`native/voicefx/voicefx.c:271`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/voicefx/voicefx.c#L271) Array 'x[384]' accessed at index 384, which is out of bounds. |
| cppcheck | `negativeIndex` | 1 | [`native/voicefx/voicefx.c:286`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/voicefx/voicefx.c#L286) Either the condition 'best<0' is redundant or the array 'd[173]' is accessed at index -1, which is … |
| clippy | `clippy::type_complexity` | 1 | [`native/p2p/src/node.rs:313`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/p2p/src/node.rs#L313) very complex type used. Consider factoring parts into `type` definitions |

</details>

<details><summary><b>Unformatted files (7)</b></summary>

- [`native/link-check/src/main.rs`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/link-check/src/main.rs) `rustfmt`
- [`native/p2p/src/vpn/tests.rs`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/p2p/src/vpn/tests.rs) `rustfmt`
- [`native/p2p/src/vpn.rs`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/p2p/src/vpn.rs) `rustfmt`
- [`native/voicefx/deepfilter/src/lib.rs`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/voicefx/deepfilter/src/lib.rs) `rustfmt`
- [`sidecar/discord/servers_off_test.go`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/discord/servers_off_test.go) `gofmt`
- [`sidecar/gmessages/main.go`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/gmessages/main.go) `gofmt`
- [`sidecar/signal/main_test.go`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/signal/main_test.go) `gofmt`

</details>

<details><summary><b>Phrases with a translation missing (47)</b></summary>

Drawn in English until `assets/l10n` has them.

- in use · every language
- your role in {circle} can't change it · every language
- Find a pack · every language
- It couldn't be fetched. Check the connection and try again. · every language
- That picture couldn't be made ready. Try another one. · every language
- Fetching · every language
- Fetching the list · every language
- Textures · every language
- No pack: flat colours · every language
- Resource packs · every language
- What {look} is drawn with. Each pack brings its own colours, and is light or dark by itself. · every language
- couldn't be fetched · every language
- The banner is set, but its full-size copy didn't go up: {why}. Choose it again to try once more. · every language
- The look as it comes, with no pack · every language
- By · every language
- Banner set · every language
- The list of packs couldn't be fetched. Check the connection and try again. · every language
- The picture couldn't be set: {why}. · every language
- Update · every language
- {circle} has no room left for it · every language
- No pack by that name · every language
- That picture couldn't be opened: {why} · every language
- no reason given · every language
- Get a resource pack · every language
- A resource pack · every language
- The pack Runestone comes with · every language
- the relay didn't answer in time · every language
- Use plain stone · every language
- The banner couldn't be set: {why}. · every language
- Remove from this device · every language
- Fetching it from the packs' hub · every language
- Uploading the picture… · every language
- Group details · every language
- Not fetched · every language
- {name} isn't a picture this device can read. Try a JPEG or a PNG. · every language
- Get · every language
- it couldn't be cut out of the picture · every language
- Packs · every language
- Resize the thread · every language
- Runestone draws its windows, buttons and chat parchment from a resource pack: pixel art that players of the game it is modelled on have mad… · every language
- Each pack is its artist's own work, made for the game Runestone is modelled on and kept in the packs' hub on GitHub. Get fetches one to thi… · every language
- From the packs' hub · every language
- Picture set · every language
- The pictures couldn't be opened: {why} · every language
- The picture is set, but its full-size copy didn't go up: {why}. Choose it again to try once more. · every language
- Choose one from the hub to fetch · every language
- Uploading the banner… · every language

</details>

<details><summary><b>Files nothing imports, or only tests (29)</b></summary>

- [`lib/account/argon2_browser.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/account/argon2_browser.dart) nothing imports it
- [`lib/account/argon2_browser_none.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/account/argon2_browser_none.dart) nothing imports it
- [`lib/account/argon2_browser_web.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/account/argon2_browser_web.dart) nothing imports it
- [`lib/account/bip39_words.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/account/bip39_words.dart) only tests import it
- [`lib/account/gzip.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/account/gzip.dart) only tests import it
- [`lib/account/gzip_io.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/account/gzip_io.dart) only tests import it
- [`lib/account/gzip_web.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/account/gzip_web.dart) only tests import it
- [`lib/art/icon_wash.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/art/icon_wash.dart) only tests import it
- [`lib/aside_io.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/aside_io.dart) nothing imports it
- [`lib/aside_web.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/aside_web.dart) only tests import it
- [`lib/net/fast_gcm_64.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/fast_gcm_64.dart) nothing imports it
- [`lib/net/fast_gcm_web.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/fast_gcm_web.dart) nothing imports it
- [`lib/net/file_seal_async_io.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/file_seal_async_io.dart) nothing imports it
- [`lib/net/file_seal_async_web.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/file_seal_async_web.dart) nothing imports it
- [`lib/net/keccak.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/keccak.dart) nothing imports it
- [`lib/net/lan/lan_ground_io.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/lan/lan_ground_io.dart) only tests import it
- [`lib/net/lan/lan_ground_web.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/lan/lan_ground_web.dart) nothing imports it
- [`lib/net/lan/lan_words.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/lan/lan_words.dart) only tests import it
- [`lib/net/lora/mesh_link_io.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/lora/mesh_link_io.dart) only tests import it
- [`lib/net/lora/mesh_link_web.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/lora/mesh_link_web.dart) nothing imports it
- [`lib/net/lora/meshtastic_wire.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/lora/meshtastic_wire.dart) only tests import it
- [`lib/net/ml_kem_native.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/ml_kem_native.dart) only tests import it
- [`lib/net/ml_kem_native_io.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/ml_kem_native_io.dart) nothing imports it
- [`lib/net/ml_kem_native_web.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/ml_kem_native_web.dart) only tests import it
- [`lib/net/tunnel/circle_hop.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/tunnel/circle_hop.dart) only tests import it
- [`lib/voice/call_sound_none.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/call_sound_none.dart) nothing imports it
- [`lib/voice/call_sound_web.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/call_sound_web.dart) nothing imports it
- [`tool/nameplates/candidates.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/tool/nameplates/candidates.dart) only tests import it
- [`tool/perf/probe.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/tool/perf/probe.dart) only tests import it

</details>

<details><summary><b>Public names nothing uses (127)</b></summary>

- [`lib/inbox/telegram.dart:109`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/telegram.dart#L109) getter `loginLink`
- [`lib/inbox/account_helper.dart:89`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/account_helper.dart#L89) field `cookieSite`
- [`lib/inbox/workspaces.dart:272`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/workspaces.dart#L272) getter `active`
- [`lib/inbox/workspaces.dart:274`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/workspaces.dart#L274) method `withPresence`
- [`lib/inbox/workspaces.dart:371`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/workspaces.dart#L371) method `addWorkspace`
- [`lib/inbox/bluesky.dart:439`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/bluesky.dart#L439) function `blueskyPlain`
- [`lib/inbox/merged_chats.dart:99`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/merged_chats.dart#L99) method `textOf`
- [`lib/inbox/alerts.dart:22`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/alerts.dart#L22) field `count`
- [`lib/inbox/matrix.dart:482`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/matrix.dart#L482) method `declineInvite`
- [`lib/plugins/pack/pack_plugin.dart:52`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/pack/pack_plugin.dart#L52) field `approval`
- [`lib/plugins/registry.dart:264`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/registry.dart#L264) field `shippedSectionIds`
- [`lib/plugins/plugin.dart:479`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/plugin.dart#L479) field `conversations`
- [`lib/plugins/plugin.dart:526`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/plugin.dart#L526) field `count`
- [`lib/plugins/plugin.dart:586`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/plugin.dart#L586) field `spaceName`
- [`lib/plugins/plugin.dart:590`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/plugin.dart#L590) field `people`
- [`lib/plugins/plugin.dart:600`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/plugin.dart#L600) field `canChange`
- [`lib/plugins/plugin.dart:647`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/plugin.dart#L647) field `workspace`
- [`lib/plugins/plugin.dart:616`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/plugin.dart#L616) field `url`
- [`lib/plugins/plugin.dart:648`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/plugin.dart#L648) field `chat`
- [`lib/plugins/plugin.dart:635`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/plugin.dart#L635) field `topic`
- [`lib/plugins/plugin.dart:639`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/plugin.dart#L639) field `members`
- [`lib/kit/settings_kit.dart:1087`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/kit/settings_kit.dart#L1087) class `GoWord`
- [`lib/kit/settings_kit.dart:1230`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/kit/settings_kit.dart#L1230) class `Copied`
- [`lib/kit/settings_kit.dart:1255`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/kit/settings_kit.dart#L1255) function `revealSetting`
- [`lib/wallet/chains.dart:31`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/wallet/chains.dart#L31) field `coin`
- [`lib/wallet/chains.dart:112`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/wallet/chains.dart#L112) getter `isMonad`
- [`lib/wallet/pay_card.dart:167`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/wallet/pay_card.dart#L167) getter `amount`
- [`lib/wallet/wallet.dart:554`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/wallet/wallet.dart#L554) getter `sendingOwn`
- [`lib/wallet/wc/wc_relay.dart:56`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/wallet/wc/wc_relay.dart#L56) field `tag`
- [`lib/games/music_sense.dart:26`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/games/music_sense.dart#L26) getter `supported`
- [`lib/net/net.dart:718`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/net.dart#L718) getter `sms`
- [`lib/net/ledger.dart:461`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/ledger.dart#L461) getter `friends`
- [`lib/net/hub_carrier.dart:288`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/hub_carrier.dart#L288) method `adopt`
- [`lib/net/name_watch.dart:332`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/name_watch.dart#L332) getter `askedInDay`
- [`lib/relay_host/hosting.dart:66`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/relay_host/hosting.dart#L66) method `forgetLimits`
- [`lib/voice/hangout.dart:76`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/hangout.dart#L76) getter `readOnly`
- [`lib/voice/hangout.dart:2331`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/hangout.dart#L2331) field `guest`
- [`lib/voice/open_space.dart:558`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/open_space.dart#L558) getter `current`
- [`lib/voice/live_changer.dart:85`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/live_changer.dart#L85) getter `changing`
- [`lib/voice/spotify_app.dart:61`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/spotify_app.dart#L61) method `seek`
- [`lib/voice/scribe.dart:124`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/scribe.dart#L124) method `subtitlesOf`
- [`lib/friends/friend_devices.dart:13`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/friends/friend_devices.dart#L13) field `peer`
- [`lib/scheduled.dart:53`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/scheduled.dart#L53) getter `conversation`
- [`lib/analytics/analytics.dart:885`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/analytics/analytics.dart#L885) method `pageOf`
- [`lib/analytics/analytics.dart:1114`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/analytics/analytics.dart#L1114) field `relayConnection`
- [`lib/ui/shell.dart:245`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/shell.dart#L245) method `dockedOf`
- [`lib/ui/shell.dart:506`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/shell.dart#L506) getter `openWorkspaceKey`
- [`lib/ui/inbox_ui.dart:101`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/inbox_ui.dart#L101) function `inboxTab`
- [`lib/ui/wallet/wallet_icons.dart:12`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/wallet/wallet_icons.dart#L12) field `handCoins`
- [`lib/ui/wallet/wallet_icons.dart:13`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/wallet/wallet_icons.dart#L13) field `piggyBank`
- [`lib/ui/wallet/wallet_icons.dart:23`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/wallet/wallet_icons.dart#L23) field `vault`
- [`lib/ui/wallet/wallet_icons.dart:28`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/wallet/wallet_icons.dart#L28) field `cube`
- [`lib/ui/wallet/wallet_icons.dart:31`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/wallet/wallet_icons.dart#L31) field `dollar`
- [`lib/ui/wallet/wallet_icons.dart:35`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/wallet/wallet_icons.dart#L35) field `lightning`
- [`lib/ui/hangout_screen.dart:2230`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/hangout_screen.dart#L2230) field `owner`
- [`lib/ui/name_tag_profile_frames.dart:160`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/name_tag_profile_frames.dart#L160) method `glowLine`
- [`lib/ui/claude_settings.dart:220`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/claude_settings.dart#L220) function `claudeStatusWords`
- [`lib/ui/call_float.dart:270`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/call_float.dart#L270) getter `onCallPage`
- [`lib/ui/chat_rows.dart:111`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/chat_rows.dart#L111) method `unshift`
- [`lib/ui/name_tag_avatar_frames.dart:582`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/name_tag_avatar_frames.dart#L582) getter `wingKind`
- and 67 more, in quality.json

</details>

<details><summary><b>Public names only tests use (363)</b></summary>

- [`lib/voice/screen_sound.dart:164`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/screen_sound.dart#L164) getter `sendingTo`
- [`lib/voice/friend_calls.dart:118`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/friend_calls.dart#L118) getter `ringingOut`
- [`lib/voice/hangout.dart:2418`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/hangout.dart#L2418) method `mentionsOf`
- [`lib/voice/voice.dart:638`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/voice.dart#L638) getter `unanswered`
- [`lib/net/net.dart:1729`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/net.dart#L1729) method `unlisten`
- [`lib/net/tunnel/tunnel.dart:358`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/tunnel/tunnel.dart#L358) method `onionOf`
- [`lib/net/p2p/node.dart:133`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/p2p/node.dart#L133) field `rttMs`
- [`lib/net/ledger.dart:467`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/ledger.dart#L467) method `missingFrom`
- [`lib/net/ledger.dart:551`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/ledger.dart#L551) getter `sessions`
- [`lib/net/ledger.dart:931`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/ledger.dart#L931) getter `checkedNow`
- [`lib/net/circle_fallback.dart:178`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/circle_fallback.dart#L178) getter `downSince`
- [`lib/net/home_record.dart:141`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/home_record.dart#L141) getter `relayHost`
- [`lib/relay_host/handover.dart:174`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/relay_host/handover.dart#L174) method `mayRun`
- [`lib/relay_host/address.dart:63`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/relay_host/address.dart#L63) method `withNode`
- [`lib/l10n/words.dart:85`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/l10n/words.dart#L85) getter `coverage`
- [`lib/claude/claude_agent.dart:1027`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/claude/claude_agent.dart#L1027) class `FakeClaudeShell`
- [`lib/claude/claude_dm.dart:251`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/claude/claude_dm.dart#L251) getter `readyHere`
- [`lib/claude/claude_runner.dart:218`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/claude/claude_runner.dart#L218) class `ClaudeTaskMemory`
- [`lib/art/logo_loop.dart:67`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/art/logo_loop.dart#L67) getter `isWhole`
- [`lib/plugins/conversation.dart:97`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/conversation.dart#L97) method `composer`
- [`lib/plugins/plugin_sync.dart:143`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/plugin_sync.dart#L143) method `seal`
- [`lib/plugins/pack/installed.dart:234`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/pack/installed.dart#L234) getter `revocations`
- [`lib/plugins/embeds.dart:145`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/embeds.dart#L145) method `forget`
- [`lib/plugins/settings.dart:61`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/settings.dart#L61) function `pluginsScreen`
- [`lib/plugins/plugin.dart:633`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/plugin.dart#L633) field `kind`
- [`lib/plugins/plugin.dart:637`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/plugin.dart#L637) field `member`
- [`lib/plugins/shown_store.dart:155`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/plugins/shown_store.dart#L155) method `forget`
- [`lib/inbox/inbox.dart:975`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/inbox.dart#L975) getter `unreadChats`
- [`lib/inbox/threads.dart:82`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/threads.dart#L82) getter `roots`
- [`lib/inbox/teams.dart:117`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/teams.dart#L117) getter `waitingUntil`
- [`lib/inbox/human_check.dart:375`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/human_check.dart#L375) method `recordOf`
- [`lib/inbox/telegram.dart:1592`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/telegram.dart#L1592) function `telegramPlain`
- [`lib/inbox/signal.dart:962`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/signal.dart#L962) class `SignalLog`
- [`lib/stardust/stardust_bridge_api.dart:288`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/stardust/stardust_bridge_api.dart#L288) field `spender`
- [`lib/stardust/stardust_bridge_api.dart:290`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/stardust/stardust_bridge_api.dart#L290) field `deep`
- [`lib/stardust/stardust_bridge_api.dart:302`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/stardust/stardust_bridge_api.dart#L302) getter `onChain`
- [`lib/stardust/stardust_v2.dart:78`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/stardust/stardust_v2.dart#L78) field `tx`
- [`lib/stardust/stardust_voucher.dart:182`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/stardust/stardust_voucher.dart#L182) method `withSignature`
- [`lib/stardust/stardust_voucher.dart:194`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/stardust/stardust_voucher.dart#L194) getter `expires`
- [`lib/stardust/stardust_voucher.dart:308`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/stardust/stardust_voucher.dart#L308) field `statusOf`
- [`lib/stardust/stardust_voucher.dart:318`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/stardust/stardust_voucher.dart#L318) method `isUsedCall`
- [`lib/stardust/stardust_chain.dart:62`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/stardust/stardust_chain.dart#L62) getter `rpc`
- [`lib/stardust/stardust_chain.dart:101`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/stardust/stardust_chain.dart#L101) getter `deployed`
- [`lib/circles/claude_fix.dart:204`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/circles/claude_fix.dart#L204) getter `working`
- [`lib/circles/claude.dart:300`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/circles/claude.dart#L300) method `answersFor`
- [`lib/circles/blend.dart:623`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/circles/blend.dart#L623) method `keyOf`
- [`lib/circles/circles.dart:1446`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/circles/circles.dart#L1446) method `ownerClaims`
- [`lib/circles/circles.dart:2264`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/circles/circles.dart#L2264) method `joinsIn`
- [`lib/circles/circle_keys.dart:202`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/circles/circle_keys.dart#L202) getter `inboxKey`
- [`lib/circles/circle_keys.dart:280`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/circles/circle_keys.dart#L280) method `flushed`
- [`lib/circles/circle_keys.dart:388`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/circles/circle_keys.dart#L388) getter `inboxMade`
- [`lib/circles/circle_keys.dart:391`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/circles/circle_keys.dart#L391) getter `oldInboxes`
- [`lib/circles/circle_keys.dart:606`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/circles/circle_keys.dart#L606) method `handOn`
- [`lib/me/name_chain.dart:90`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/me/name_chain.dart#L90) method `forgetProofs`
- [`lib/me/picture_make.dart:271`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/me/picture_make.dart#L271) field `width`
- [`lib/me/picture_make.dart:271`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/me/picture_make.dart#L271) field `height`
- [`lib/ui/chat_rail.dart:100`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/chat_rail.dart#L100) field `people`
- [`lib/ui/chat_rail.dart:110`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/chat_rail.dart#L110) getter `count`
- [`lib/ui/chat_rail.dart:129`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/chat_rail.dart#L129) field `face`
- [`lib/ui/chat_rail.dart:1161`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/chat_rail.dart#L1161) method `yOf`
- and 303 more, in quality.json

</details>

<details open><summary><b>The most tangled functions</b></summary>

| Where | Function | Ways through | Lines |
| --- | --- | --- | --- |
| [`relay/lib/handles.dart:1476`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/handles.dart#L1476) | `Handles.said` | 262 | 485 |
| [`lib/ui/conversations.dart:1405`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/conversations.dart#L1405) | `_ConversationsScreenState._listPage` | 249 | 548 |
| [`relay/lib/accounts.dart:550`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/accounts.dart#L550) | `Accounts.said` | 161 | 341 |
| [`lib/voice/hangout.dart:2082`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/hangout.dart#L2082) | `HangoutRoom._heard` | 138 | 215 |
| [`lib/ui/shell.dart:1873`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/shell.dart#L1873) | `AppShellState.build` | 135 | 477 |
| [`relay/bin/relay.dart:66`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/bin/relay.dart#L66) | `_main` | 132 | 383 |
| [`lib/files/folder_sync.dart:473`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/files/folder_sync.dart#L473) | `FolderSyncEngine._run` | 127 | 243 |
| [`relay/lib/hub.dart:1864`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/hub.dart#L1864) | `Hub.attach` | 126 | 301 |
| [`relay/lib/relay.dart:264`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/relay.dart#L264) | `Relay._route` | 125 | 182 |
| [`lib/net/hub_carrier.dart:640`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/net/hub_carrier.dart#L640) | `HubCarrier._said` | 121 | 289 |
| [`lib/circles/circles.dart:2737`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/circles/circles.dart#L2737) | `CircleRoom._heard` | 115 | 188 |
| [`relay/lib/files.dart:599`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/files.dart#L599) | `Files._handle` | 115 | 246 |
| [`lib/desktop/remote.dart:531`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/desktop/remote.dart#L531) | `LinkCalls._phoneCall` | 108 | 370 |
| [`lib/ui/inbox_ui.dart:411`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/inbox_ui.dart#L411) | `_InboxChatScreenState.build` | 103 | 231 |
| [`relay/lib/market.dart:1129`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/market.dart#L1129) | `Market._submit` | 100 | 207 |

</details>

<details open><summary><b>The longest functions</b></summary>

| Where | Function | Ways through | Lines |
| --- | --- | --- | --- |
| [`tool/web/e2e.mjs:622`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/tool/web/e2e.mjs#L622) | `run` | 37 | 810 |
| [`site/mock/features.js:16`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/site/mock/features.js#L16) | `(anonymous)` | 3 | 561 |
| [`lib/ui/conversations.dart:1405`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/conversations.dart#L1405) | `_ConversationsScreenState._listPage` | 249 | 548 |
| [`relay/lib/handles.dart:1476`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/handles.dart#L1476) | `Handles.said` | 262 | 485 |
| [`lib/ui/shell.dart:1873`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/shell.dart#L1873) | `AppShellState.build` | 135 | 477 |
| [`lib/api/methods.dart:125`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/api/methods.dart#L125) | `appMethods` | 37 | 431 |
| [`lib/ui/settings_panes.dart:185`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/settings_panes.dart#L185) | `_sectionsEach` | 47 | 414 |
| [`relay/bin/relay.dart:66`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/bin/relay.dart#L66) | `_main` | 132 | 383 |
| [`tool/net/test_crowd.dart:225`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/tool/net/test_crowd.dart#L225) | `main` | 92 | 371 |
| [`lib/desktop/remote.dart:531`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/desktop/remote.dart#L531) | `LinkCalls._phoneCall` | 108 | 370 |
| [`site-src/calls3d/pair.js:46`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/site-src/calls3d/pair.js#L46) | `startPair` | 12 | 369 |
| [`lib/ui/name_tag_avatar_frames.dart:1435`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/name_tag_avatar_frames.dart#L1435) | `_secondSet` | 44 | 361 |
| [`lib/ui/name_tag_profile_frames.dart:466`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/name_tag_profile_frames.dart#L466) | `_profileFrames` | 11 | 355 |
| [`android/app/src/main/kotlin/com/infamousvague/ghostmessaging/Notifier.kt:192`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/android/app/src/main/kotlin/com/infamousvague/ghostmessaging/Notifier.kt#L192) | `incoming` | 37 | 355 |
| [`lib/ui/name_tag_avatar_frames.dart:1081`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/name_tag_avatar_frames.dart#L1081) | `_avatarFrames` | 12 | 352 |

</details>

<details><summary><b>The biggest files</b></summary>

| File | Lines |
| --- | --- |
| [`relay/lib/federation.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/federation.dart) | 3,944 |
| [`lib/ui/hangout_screen.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/hangout_screen.dart) | 3,634 |
| [`lib/ui/thread.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/thread.dart) | 3,380 |
| [`relay/lib/hub.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/hub.dart) | 3,168 |
| [`lib/circles/circles.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/circles/circles.dart) | 2,933 |
| [`lib/voice/hangout.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/hangout.dart) | 2,893 |
| [`lib/friends/friends.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/friends/friends.dart) | 2,807 |
| [`native/p2p/src/node.rs`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/p2p/src/node.rs) | 2,740 |
| [`relay/lib/handles.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/handles.dart) | 2,725 |
| [`lib/ui/inbox_ui.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/inbox_ui.dart) | 2,603 |
| [`lib/ui/shell.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/shell.dart) | 2,576 |
| [`lib/ui/conversations.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/conversations.dart) | 2,476 |
| [`lib/files/files_store.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/files/files_store.dart) | 2,429 |
| [`lib/ui/name_tag_avatar_frames.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/name_tag_avatar_frames.dart) | 2,264 |
| [`lib/friends/buddies.dart`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/friends/buddies.dart) | 2,193 |

</details>

<details><summary><b>The same code in two places (238 blocks)</b></summary>

| Lines | Here | And here |
| --- | --- | --- |
| 373 | [`ios/Runner/MusicSink.swift:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/ios/Runner/MusicSink.swift#L1) | [`macos/Runner/MusicSink.swift:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/macos/Runner/MusicSink.swift#L1) |
| 334 | [`ios/Runner/CallRecorder.swift:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/ios/Runner/CallRecorder.swift#L1) | [`macos/Runner/CallRecorder.swift:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/macos/Runner/CallRecorder.swift#L1) |
| 303 | [`ios/Runner/VpnChannel.swift:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/ios/Runner/VpnChannel.swift#L1) | [`macos/Runner/VpnChannel.swift:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/macos/Runner/VpnChannel.swift#L1) |
| 177 | [`ios/UplinkVpn/PacketTunnelProvider.swift:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/ios/UplinkVpn/PacketTunnelProvider.swift#L1) | [`macos/UplinkVpn/PacketTunnelProvider.swift:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/macos/UplinkVpn/PacketTunnelProvider.swift#L1) |
| 161 | [`ios/Runner/Scribe.swift:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/ios/Runner/Scribe.swift#L1) | [`macos/Runner/Scribe.swift:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/macos/Runner/Scribe.swift#L1) |
| 160 | [`ios/Runner/LocalAi.swift:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/ios/Runner/LocalAi.swift#L1) | [`macos/Runner/LocalAi.swift:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/macos/Runner/LocalAi.swift#L1) |
| 135 | [`ios/Runner/LiveCaptions.swift:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/ios/Runner/LiveCaptions.swift#L1) | [`macos/Runner/LiveCaptions.swift:1`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/macos/Runner/LiveCaptions.swift#L1) |
| 117 | [`ios/Runner/DeskChannels.swift:192`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/ios/Runner/DeskChannels.swift#L192) | [`macos/Runner/DeskChannels.swift:227`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/macos/Runner/DeskChannels.swift#L227) |
| 68 | [`ios/Runner/DeskSound.swift:52`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/ios/Runner/DeskSound.swift#L52) | [`macos/Runner/DeskSound.swift:49`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/macos/Runner/DeskSound.swift#L49) |
| 63 | [`ios/Runner/DeskVideo.swift:23`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/ios/Runner/DeskVideo.swift#L23) | [`macos/Runner/DeskVideo.swift:21`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/macos/Runner/DeskVideo.swift#L21) |
| 61 | [`lib/relay_host/limits.dart:26`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/relay_host/limits.dart#L26) | [`relay/lib/host_limits.dart:19`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/host_limits.dart#L19) |
| 57 | [`lib/inbox/signal.dart:738`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/signal.dart#L738) | [`lib/inbox/whatsapp.dart:654`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/whatsapp.dart#L654) |
| 47 | [`ios/Runner/DeskSound.swift:119`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/ios/Runner/DeskSound.swift#L119) | [`macos/Runner/DeskSound.swift:116`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/macos/Runner/DeskSound.swift#L116) |
| 47 | [`relay/lib/souls_send.dart:117`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/souls_send.dart#L117) | [`relay/lib/stardust_bridge.dart:702`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/stardust_bridge.dart#L702) |
| 46 | [`relay/lib/p256.dart:35`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/p256.dart#L35) | [`relay/lib/secp256k1.dart:37`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/relay/lib/secp256k1.dart#L37) |
| 43 | [`lib/ui/name_tag_avatar_frames.dart:2186`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/name_tag_avatar_frames.dart#L2186) | [`lib/ui/name_tag_profile_frames.dart:1245`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/name_tag_profile_frames.dart#L1245) |
| 42 | [`lib/ui/name_tag_avatar_frames.dart:2186`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/name_tag_avatar_frames.dart#L2186) | [`lib/ui/name_tag_profile_frames.dart:967`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/name_tag_profile_frames.dart#L967) |
| 41 | [`sidecar/linkedin/main.go:536`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/linkedin/main.go#L536) | [`sidecar/twitter/main.go:647`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/twitter/main.go#L647) |
| 40 | [`sidecar/linkedin/main.go:108`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/linkedin/main.go#L108) | [`sidecar/twitter/main.go:135`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/twitter/main.go#L135) |
| 38 | [`tool/release-linux.mjs:42`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/tool/release-linux.mjs#L42) | [`tool/release-windows.mjs:41`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/tool/release-windows.mjs#L41) |
| 38 | [`lib/ui/space_designs/call_plugins.dart:98`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/space_designs/call_plugins.dart#L98) | [`lib/ui/workspace/workspace_pages.dart:1072`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/ui/workspace/workspace_pages.dart#L1072) |
| 37 | [`sidecar/discord/main.go:256`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/discord/main.go#L256) | [`sidecar/twitter/main.go:221`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/twitter/main.go#L221) |
| 37 | [`sidecar/discord/main.go:256`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/discord/main.go#L256) | [`sidecar/linkedin/main.go:193`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/linkedin/main.go#L193) |
| 37 | [`lib/inbox/signal.dart:893`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/signal.dart#L893) | [`lib/inbox/whatsapp.dart:802`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/whatsapp.dart#L802) |
| 36 | [`lib/inbox/matrix.dart:752`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/matrix.dart#L752) | [`lib/inbox/signal.dart:740`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/inbox/signal.dart#L740) |

</details>

<details><summary><b>Silenced warnings by rule</b></summary>

| Rule | How many | The first |
| --- | --- | --- |
| `Suppress("DEPRECATION")` | 32 | [`android/app/src/main/kotlin/com/infamousvague/ghostmessaging/AppLock.kt:55`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/android/app/src/main/kotlin/com/infamousvague/ghostmessaging/AppLock.kt#L55) |
| `Suppress("UNCHECKED_CAST")` | 10 | [`android/app/src/main/kotlin/com/infamousvague/ghostmessaging/DeskSession.kt:556`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/android/app/src/main/kotlin/com/infamousvague/ghostmessaging/DeskSession.kt#L556) |
| `lint:ignore SA2001` | 10 | [`sidecar/discord/guard.go:56`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/sidecar/discord/guard.go#L56) |
| `deprecated_member_use` | 4 | [`apps/admin/lib/start_io.dart:2`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/apps/admin/lib/start_io.dart#L2) |
| `invalid_use_of_visible_for_testing_member` | 4 | [`lib/claude/claude_network.dart:276`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/claude/claude_network.dart#L276) |
| `avoid_catches_without_on_clauses` | 4 | [`packages/uplink_notes/lib/src/editor/code/stream/js_mode.dart:43`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/packages/uplink_notes/lib/src/editor/code/stream/js_mode.dart#L43) |
| `prefer_single_quotes` | 3 | [`lib/automod/automod_lexicon.dart:2`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/automod/automod_lexicon.dart#L2) |
| `lines_longer_than_80_chars` | 2 | [`lib/automod/automod_lexicon.dart:2`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/automod/automod_lexicon.dart#L2) |
| `depend_on_referenced_packages` | 2 | [`tool/perf/cpu_profile.dart:13`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/tool/perf/cpu_profile.dart#L13) |
| `Suppress("UnspecifiedRegisterReceiverFlag")` | 1 | [`android/app/src/main/kotlin/com/infamousvague/ghostmessaging/CallPip.kt:133`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/android/app/src/main/kotlin/com/infamousvague/ghostmessaging/CallPip.kt#L133) |
| `Suppress("UNUSED_PARAMETER")` | 1 | [`android/app/src/main/kotlin/com/infamousvague/ghostmessaging/GmBridge.kt:290`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/android/app/src/main/kotlin/com/infamousvague/ghostmessaging/GmBridge.kt#L290) |
| `Suppress("DEPRECATION", "MissingPermission")` | 1 | [`android/app/src/main/kotlin/com/infamousvague/ghostmessaging/Store.kt:141`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/android/app/src/main/kotlin/com/infamousvague/ghostmessaging/Store.kt#L141) |
| `Suppress("unused")` | 1 | [`android/app/src/main/kotlin/com/infamousvague/ghostmessaging/Store.kt:1561`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/android/app/src/main/kotlin/com/infamousvague/ghostmessaging/Store.kt#L1561) |
| `invalid_use_of_protected_member` | 1 | [`lib/claude/claude_network.dart:276`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/claude/claude_network.dart#L276) |
| `avoid_print` | 1 | [`lib/main.dart:298`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/main.dart#L298) |
| `unnecessary_getters_setters` | 1 | [`lib/sms.dart:805`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/sms.dart#L805) |
| `unused_field` | 1 | [`lib/voice/space_history_io.dart:19`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/voice/space_history_io.dart#L19) |
| `unnecessary_nullable_for_final_variable_declarations` | 1 | [`lib/wallet/chains.dart:229`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/lib/wallet/chains.dart#L229) |
| `allow(unreachable_patterns)` | 1 | [`native/p2p/src/vpn.rs:972`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/native/p2p/src/vpn.rs#L972) |
| `library_private_types_in_public_api` | 1 | [`packages/uplink_notes/lib/src/editor/state/rangeset.dart:217`](https://github.com/InfamousVague/glyph/blob/bf50ca264e19d47cae49f59f6249ae30f0971a31/messaging/packages/uplink_notes/lib/src/editor/state/rangeset.dart#L217) |

</details>

<details><summary>What each measure is</summary>

- **Warnings**: What each language's own analyzer says: `dart analyze`, clippy, `go vet` and staticcheck, oxlint for JavaScript and TypeScript, cppcheck, shellcheck.
- **Unformatted**: Go and Rust files that gofmt and rustfmt would change. Dart is left out: it is laid out by hand here.
- **Untranslated**: Phrases of `assets/l10n/app_en.arb` a language has no translation of, counted for each language. They are drawn in English.
- **Unused files**: Dart files nothing imports, or only tests.
- **Unused names**: Public Dart names nothing refers to, tests included. The Glacier kit and the icons are left out: they are for other apps too.
- **Only tests use**: Public Dart names that only tests refer to.
- **Copied lines**: Lines in a block of eight or more that is somewhere else too, tests and generated code aside.
- **Tangled**: Functions with more than 40 ways through them (cyclomatic complexity).
- **Long**: Functions of more than 150 lines.
- **Big files**: Files of more than 1,500 lines.
- **Silenced**: Comments that turn an analyzer off for a line or a file, outside the tests.
- **TODOs**: TODO, FIXME, HACK and XXX in comments.

docs/QUALITY.md says more. Measured with Flutter 3.47.6, Rust 1.94.1, Go 1.26.12, staticcheck v0.8.2, cppcheck 2.13.0-2ubuntu3, shellcheck 0.9.0-1, dart_code_linter 4.4.5, jscpd 5.4.3, oxlint 1.97.0, lizard 1.26.1; recipe 2, pins f1c5eaff.

</details>
