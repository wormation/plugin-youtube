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

`youtube.liked` returns `{videos,nextPageToken}` per input. Each page contains
up to 50 videos; the default is one page. Pass `{{ $json.nextPageToken }}`
as the starting token to continue when nonempty. Up to ten pages, 512 KiB per
reply and 2 MiB of projected metadata per input. Keep workloads exceeding
the host's 1,024-request or total output budget on the native version.
Reauthorize expired consent and check Google Cloud quota before retrying.
To roll back, restore and publish the saved native revision. Keep both
packages and grants available until all pinned runs finish.

## Verification

Run `cargo test --locked`, `sh build.sh` and
`wormation-server plugin pack --manifest manifest.toml --provider-manifest provider.toml --component plugin.wasm --output target/youtube.wormation-plugin`.
Build the debug server and run `python3 crates/plugin-host/fixtures/mock_worker.py`
from the core checkout. Here run `python3 -B parity.py --provider PATH` with
the Google provider bundle. For released assets add `--bundle PATH --marketplace
--migration` against the matching replacement catalog. The disposable worker
routes token exchange and YouTube requests to loopback.

Releases use the [Wormation release action](https://github.com/wormation/plugin-release-action) on version tags matching the package manifest.
