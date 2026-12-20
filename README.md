# YouTube for Wormation

Use Wormation v0.32.0 or later with protocol 0.3 activated. Verify the SHA-256
digest of each Marketplace download against its GitHub release. First install
[Google credentials v0.1.0](https://github.com/wormation/credential-provider-google/releases/tag/v0.1.0).
Enable YouTube Data API v3 and register the Wormation redirect URI with the
Google Cloud web application. Approve the YouTube liked videos type and
`accounts.google.com`, `oauth2.googleapis.com` and `youtube.googleapis.com`.
Create and authorize the account for the intended channel. It needs only
`https://www.googleapis.com/auth/youtube.readonly`.

Install this consumer, approve the same hosts and type, and link the account
under **Manage capabilities → Reuse existing credentials** for this version.
Import `smoke.json`, select the linked credential and start with one item.
The guest receives neither tokens nor the client secret.

## Results and pagination

`youtube.liked` returns one item per input, combining all requested pages in
order. For example, two videos and a continuation token produce:

```json
{"videos":[{"id":"a","title":"First"},{"id":"b"}],"nextPageToken":"p2"}
```

In Edit Fields, `{{ $json.videos[0].id }}` reads `a`. An empty result still
sends one item, `{"videos":[],"nextPageToken":null}`. Check for videos before
reading the first ID. Use Split Out on `videos` to run a step for each video.
When `{{ $json.nextPageToken }}` is nonempty, pass it as the next Starting
page token. Stop on `null` to avoid starting again.

Each page contains up to 50 videos; the default is one page. Limits are ten
pages, 512 KiB per reply and 2 MiB of projected metadata per input. Keep workloads exceeding
the host's 1,024-request or total output budget on the native version.
Reauthorize expired consent and check Google Cloud quota before retrying.

## Upgrade from 0.1.0

Version 0.1.1 uses SDK 0.3.0 with the same `guest-v3` protocol, retry policy,
Google provider pin, read-only scope and result shape. Existing expressions
and downstream counts stay the same. Approve and enable 0.1.1 separately,
link the account to that version and review the upgrade in a draft. Reopen
the draft, check the selected channel, empty results and continuation, then
publish after approval. Keep 0.1.0, the provider, credentials and grants for
pinned flows and queued runs. To roll back, restore the previous revision
and republish it without replaying downstream actions.

## Verification

Build the debug server and run `python3 crates/plugin-host/fixtures/mock_worker.py`
from the core checkout. With Docker available, run here with a fresh bundle path:

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
sh build.sh
wasm-tools component wit plugin.wasm
wormation-server plugin pack --manifest manifest.toml --provider-manifest provider.toml \
  --component plugin.wasm --output target/youtube.wormation-plugin
python3 -B parity.py --provider PATH_TO_GOOGLE_BUNDLE
```

Expect `wormation:node/node@0.3.0`. The disposable worker routes token
exchange and YouTube requests to loopback. Add `--previous PATH_TO_0.1.0_BUNDLE`
to verify the reviewed draft upgrade and rollback against the published
[0.1.0 bundle](https://github.com/wormation/plugin-youtube/releases/tag/v0.1.0).
Use `--export-smoke smoke.json` when preparing a new pin, then rerun without
that flag to check the committed flow. For Marketplace verification use
`--bundle PATH --marketplace`. Only use `--migration` with the original
0.1.0 bundle matching the native replacement catalog.

Releases use the [Wormation release action](https://github.com/wormation/plugin-release-action) on version tags matching the package manifest.
