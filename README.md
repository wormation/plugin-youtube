# <img src="icons/youtube.svg" width="36" height="36" alt=""> YouTube for Wormation

Use a server and workers supporting plugin-owned OAuth with protocol 0.3
activated. Verify the package digest and install YouTube 0.2.0.
Enable YouTube Data API v3 and register the Wormation redirect URI with the
Google Cloud web application. Approve the YouTube liked videos type and
`accounts.google.com`, `oauth2.googleapis.com` and `youtube.googleapis.com`.
Enable the plugin. Create a credential and select **Use OAuth app** for a
Google client registered under **Admin settings → OAuth apps**, or enter
the client ID and secret. Authorize the intended channel. It needs only
`https://www.googleapis.com/auth/youtube.readonly`.

Import `smoke.json`, select the credential and start with one item.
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

## Upgrade from 0.1.x

Version 0.2.0 keeps the read-only scope and result shape. Approve and
enable it separately, authorize a new YouTube credential and select it
when reviewing the upgrade in a draft. Reopen
the draft, check the selected channel, empty results and continuation, then
publish after approval. Keep 0.1.x, the provider, credentials and grants for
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
wormation-server plugin pack --manifest manifest.toml \
  --component plugin.wasm --output target/youtube.wormation-plugin
python3 -B parity.py
```

Expect `wormation:node/node@0.3.0`. The disposable worker routes token
exchange and YouTube requests to loopback. Add `--previous PATH_TO_0.1.0_BUNDLE`
to verify the reviewed draft upgrade and rollback against the published
[0.1.0 bundle](https://github.com/wormation/plugin-youtube/releases/tag/v0.1.0).
Use `--export-smoke smoke.json` when preparing a new pin, then rerun without
that flag to check the committed flow. For Marketplace verification use
`--bundle PATH --marketplace`. For upgrade tests, supply the former Google
0.1.0 provider with `--legacy-provider PATH` and set `WORMATION_PREVIOUS_SERVER`
to a pre-retirement server binary to seed the disposable tenant.

Releases use the [Wormation release action](https://github.com/wormation/plugin-release-action) on version tags matching the package manifest.
