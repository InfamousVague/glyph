[![Uplink plugin kit · View the latest CI results](https://raw.githubusercontent.com/UplinkMessenger/Uplink/project-status/plugin-kit.svg)](https://uplinkmessenger.com/tests/?repo=plugin-kit)

[![Plugin kit CI](https://uplinkmessenger.com/ci-badges/plugin-kit.svg)](https://github.com/UplinkMessenger/plugin-kit/actions/workflows/test.yml?query=branch%3Amain)

Build a portable Uplink plugin with Dart or JSON.

**[Quick start](https://uplinkmessenger.com/docs/plugin-quick-start/)  ·  [Examples](example/)  ·  [CLI guide](GUIDE.md)**

```sh
dart pub get
dart run bin/uplink_plugin.dart init standup standup.json
dart run bin/uplink_plugin.dart build standup.json standup.uplinkplugin
```

Open **Settings → Developer → Plugins in development** in Uplink and load `standup.uplinkplugin`.

## MCP image providers

```dart
const builder = McpImagesBuilder(
  domain: 'example.org',
  endpoint: 'https://images.example.org/mcp',
  tool: 'generate_image',
  statusTools: ['get_task_status'],
);
final pack = builder.check(metadata, appVersion: '0.15.19', submission: true);
```

The builder emits one `rules.mcp` module and only the `mcp.images` permission. The package ID identifies the service. Use a public HTTPS endpoint under the declared domain. For OAuth include an HTTPS issuer on that domain and a registered public client ID for the host (`clientId`) or Codex (`codexClient`). A token-only connection needs neither. An optional `cover` is a base64 PNG up to 150 KB with sides from 64 to 1600 pixels.

The host controls the inputs, tool allowlist, connection, preview and draft. The package receives no credentials, messages or tool results. No commands, links, executable scripts, headers, secrets or callbacks are accepted. A reviewer must verify the domain, service ownership, tool behavior and sign-in details. Development previews cannot authorize a generation.
