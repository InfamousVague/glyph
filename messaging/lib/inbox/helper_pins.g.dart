// Written by tool/release-helpers.mjs: the helpers a computer fetches, each held to its SHA-256. Do not edit by hand.
//
// A key is `<platform>/<name>` (lib/inbox/helper_store.dart, HelperStore.here): 'mac-arm64/signal'. Empty until the
// helpers are first published apart from the app: with no pin for a helper, the app looks for it beside itself, as it
// always did.
import 'helper_store.dart' show HelperPin;

const Map<String, HelperPin> helperPins = {
  'linux-x64/discord': HelperPin(file: 'discord-sidecar', version: 'b4294694e64a', sha256: '102c7718c8e5b6e9b4577b9dc4c9536f3ef69013d49c10913abfad0e47daa301', bytes: 13144226),
  'linux-x64/gm': HelperPin(file: 'gmsidecar', version: '90c0e520a570', sha256: 'd815997a5a9c0d1ad9fd007a8caf4b22b16551c2904834c60530aa73ed630182', bytes: 9490594),
  'linux-x64/instagram': HelperPin(file: 'instagram-sidecar', version: 'd9fb6c885f2a', sha256: 'e038ff3411f25cb27db05e2daee73d3fbe9dd64c8c5f29148fa7b11ded3b79c8', bytes: 16470178),
  'linux-x64/messenger': HelperPin(file: 'messenger-sidecar', version: '2f20452c0b74', sha256: '755f2f3a99e20202cfc45bb047e25ecb100576ddbe1e07d983d8fb6bf88e0fb5', bytes: 26419362),
  'linux-x64/slack': HelperPin(file: 'slack-sidecar', version: '016def273298', sha256: '8d7120a95890220cdae84d26b12319ef893ffaeb1192a74580861495d37e21dc', bytes: 8016034),
  'linux-x64/twitter': HelperPin(file: 'twitter-sidecar', version: '442891082eb3', sha256: '3b527af6acc195a471b0e06bcf102e20cfb99254e3ca3a392df39d50bc1bb2a3', bytes: 14397602),
  'mac-arm64/discord': HelperPin(file: 'discord-sidecar', version: 'b4294694e64a', sha256: 'ed82abd0149b1f139fb6be881bec460b34080a73a372c0166c009d11b71770ca', bytes: 12556880),
  'mac-arm64/gm': HelperPin(file: 'gmsidecar', version: '90c0e520a570', sha256: 'aab72c8e93bd22a9cc0e528d8933ae9e2b488345379e497aa8b1f559ec8c5710', bytes: 9063152),
  'mac-arm64/instagram': HelperPin(file: 'instagram-sidecar', version: 'd9fb6c885f2a', sha256: 'a17b4592bfca4aba92c3f12fef2ae1183a43768a5b2707b28a30cdfec134ed76', bytes: 15876464),
  'mac-arm64/matrix': HelperPin(file: 'matrix-sidecar', version: '6d8c78617137', sha256: '0c43e88cf9b789bf7c284d22b7f955e72c629b7a9d26f9c4ab97b31c80ee003e', bytes: 12465664),
  'mac-arm64/messenger': HelperPin(file: 'messenger-sidecar', version: '2f20452c0b74', sha256: '8462671d489a2c0b322b9d87677ee2f0b84253be036d14e344967f462308604d', bytes: 25621952),
  'mac-arm64/signal': HelperPin(file: 'signal-sidecar', version: '066b7ec70c3d', sha256: '667b2415dd597c0ac7604d7e37ad32dfd5ab621529c63d7cfb38e99eeb0c2261', bytes: 50758352),
  'mac-arm64/slack': HelperPin(file: 'slack-sidecar', version: '016def273298', sha256: 'd289be33605280ee54038ae74d1d10025dd699aae653925ee40b7e41b76baafd', bytes: 7593360),
  'mac-arm64/tdjson': HelperPin(file: 'libtdjson.dylib', version: 'e0afeefdfa05', sha256: '2f804a5169613bbe1025194a76ea06a58d88f82ac25ff6f96cc27262d07928f3', bytes: 29223440),
  'mac-arm64/twitter': HelperPin(file: 'twitter-sidecar', version: '442891082eb3', sha256: 'f73f23512711e2c1b79bd75c901a3f11878c5c93178c02c4a0d77e7baf4e9cda', bytes: 13622128),
  'mac-arm64/whatsapp': HelperPin(file: 'whatsapp-sidecar', version: '7184c3d19cdc', sha256: 'b0a70d4251b08bc1ad8cfad38fda819034360e1130efabd4254ce30b5eaee387', bytes: 15300864),
  'mac-x64/gm': HelperPin(file: 'gmsidecar', version: '90c0e520a570', sha256: '08f61c1717dae3b47ae57cc3576521172f03f3f911568effaa0f3b1c77fd6a42', bytes: 9785296),
  'windows-x64/discord': HelperPin(file: 'discord-sidecar.exe', version: '672537d968c4', sha256: '3a2a1233affce086b0960a5c07b100aff13226321b0514c181e7d94d85a2dd7b', bytes: 13432112),
  'windows-x64/gm': HelperPin(file: 'gmsidecar.exe', version: '862fe71897d2', sha256: 'fcac2124935f2b899b404dc3280f196bda35b90d3232d76ec4a76b85a69fc9dc', bytes: 9525040),
  'windows-x64/instagram': HelperPin(file: 'instagram-sidecar.exe', version: '672537d968c4', sha256: 'a11d496f4e2aa9fa50643a44402b7717cbc1fd091aecd8b3feb839532f3f1f15', bytes: 16777008),
  'windows-x64/messenger': HelperPin(file: 'messenger-sidecar.exe', version: '672537d968c4', sha256: '969d12260a0d506434a3bbd3565dbd63cf9060f271792ca52bb5a4909460f895', bytes: 26669872),
  'windows-x64/slack': HelperPin(file: 'slack-sidecar.exe', version: '672537d968c4', sha256: '6b754aa14a5901a352e791b9d2dcff6cd2575ed199974926a2e54a0aa9c74dfc', bytes: 8281392),
  'windows-x64/twitter': HelperPin(file: 'twitter-sidecar.exe', version: '672537d968c4', sha256: '972a18cc3b3cca736b5d15721684c4ec8d271479c177e23688c38d19297a9c79', bytes: 14699824),
};
