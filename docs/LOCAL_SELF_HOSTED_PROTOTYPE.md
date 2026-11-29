# Local self-hosted mobile prototype

This fork can bypass Jcode Cloud sign-in and subscription checks by pairing
the app directly with a self-hosted jcode WebSocket gateway.

## Status

Implemented:

- `jcode://pair?host=<host>&port=<port>&code=<code>` deep-link parsing.
- Pairing against `POST /pair`, storing the returned token as a
  `ServerCredential` in the platform data directory.
- A std-only WebSocket gateway transport (`local_gateway.rs`) that performs the
  `/ws` upgrade with `Authorization: Bearer <token>` and bridges masked text
  frames to the newline-delimited harness API protocol.
- `Config::gateway(credential)` uses `Endpoint::Custom`, not `Endpoint::Cloud`.
- When no cloud account is present and a paired credential exists, the app
  starts a local gateway connection instead of showing the sign-in gate.

Not yet validated on the physical iPhone in this pass: full hosted gateway
session flow. The phone was disconnected during development, so verification
is host-test based.

## Host setup

On the machine that runs your own jcode sessions:

```toml
# ~/.jcode/config.toml
[gateway]
enabled = true
port = 7643
bind_addr = "0.0.0.0"
```

Restart the server so it picks up the config:

```sh
jcode server reload   # or: jcode server stop --force && jcode server start
curl -s http://127.0.0.1:7643/health
jcode pair            # prints a short-lived pairing code
```

Keep the gateway on a private network (Tailscale or equivalent). The pairing
code and bearer token are credentials.

## Phone setup

Open the pair link on the iPhone:

```text
jcode://pair?host=<host>&port=7643&code=<pairing-code>
```

The app pairs, saves the device token, then opens a chat tab using the gateway
connection. Later launches reuse the saved credential, so no cloud account is
required.

## Tests

```sh
cargo test -p jcode-mobile-core --lib local_gateway
cargo test -p jcode-mobile-core --lib gateway_config
cargo test -p jcode-mobile --lib pair_tests
```

The loopback test starts a fake gateway, verifies the Bearer header and masked
client frames, and checks that server text frames become readable API lines.

## Boundaries

This is a personal/self-hosted transport path, not a bypass of a third-party
hosted service. It still requires an authorized gateway that you control.
The app no longer needs a Jcode Cloud account or paid subscription for this
path, but it does need a reachable jcode server and a valid pairing token.
