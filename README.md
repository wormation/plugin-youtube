# <img src="icons/youtube.svg" width="36" height="36" alt=""> YouTube for Wormation

Use **YouTube** to read data, **YouTube · Manage** to make changes and
**YouTube · Upload a video** to send small files. The three nodes share
one YouTube connection type. Each account has its own Google consent.

## Connect

1. Use Wormation 0.78.0 or later on the server, workers and Admin UI with
   protocol 0.3.0 active. Verify the bundle checksum and install version
   0.4.0. Approve the YouTube credential and three HTTPS hosts:
   `accounts.google.com` for consent, `oauth2.googleapis.com` for token
   exchange and refresh, `youtube.googleapis.com` for API calls, searches
   and uploads. The plugin works independently of the retired Google provider.
2. Approve the optional search and upload operations below as needed.
   Enable the plugin. In Google Cloud, enable **YouTube Data API v3**,
   configure a web application and register the exact redirect URI shown by
   Wormation. If the consent screen is in testing mode, add your test user.
3. Create a YouTube connection. Select **Use OAuth app** for a Google client
   registered under **Admin settings → OAuth apps**, or enter its client ID
   and secret in Credentials. Choose access, connect and select the intended
   channel. With read or edit access, run **Get a channel** with Channel
   blank to check the identity.

| Access | Google scope (after `https://www.googleapis.com/auth/`) | Allowed requests |
|---|---|---|
| Read only (default) | `youtube.readonly` | GET videos, channels, search, playlists, playlist items and video categories |
| Read, edit and upload | `youtube.force-ssl` | Reads, playlist creation and editing, rating, updates, deletion and uploads |
| Upload only | `youtube.upload` | POST to `/upload/youtube/v3/videos` only |

Use a new connection to change access. The worker applies the credential;
the guest receives neither tokens nor client secrets.

## Operations

Select **Resource**, then **Operation**. Management actions have no default
selection. Each input runs independently in input order.

| Resource | YouTube | YouTube · Manage |
|---|---|---|
| Video | List liked videos, Get a video, Get many videos | Rate, Update, Delete |
| Playlist | Get a playlist, Get many playlists | Create, Update, Delete |
| Playlist item | Get a playlist item, Get many playlist items | Add, Delete |
| Video category | Get many video categories | |
| Channel | Get a channel, Get many channels | |

- **Video and channel discovery:** Choose Most popular by region, Search
  public videos or My videos. The two searches and **Get many channels**
  use `search.list`. They return a string `id` and `snippet`. Map
  `{{ $json.id }}` into a Get operation for full details and statistics.
  Leave Channel empty on **Get many playlists** for your playlists.
- **Pickers:** Approve `choices:videoId` and `choices:playlistId` separately
  on each node that needs them, and `choices:channelId` on the read node.
  Each explicit search or next page calls `GET /youtube/v3/search` with the
  selected connection and a fixed resource type. Choose by title and check
  the channel. Searches use quota and may omit private or unlisted content.
  You can always type a single ID or map it from a previous step.
- **Playlist items:** To add a video, choose a playlist and video. Leave
  Position blank to append, or enter a zero-based position for a manually
  ordered playlist. Get or remove an entry by selecting the pair. If it
  occurs twice, select **Exact playlist item ID** and map `{{ $json.id }}`
  from the Add or Get many playlist items result. The video's own ID is
  `{{ $json.snippet.resourceId.videoId }}`. Removing an entry leaves the
  video intact.
- **Updates:** The node reads the current resource, merges the supplied
  title, description, visibility or video category, and sends only the
  affected parts. Blank text preserves the current value. Use **Clear
  description** to remove it. Avoid editing the same resource concurrently.
  Change a scheduled video's visibility in YouTube Studio.
- **Ratings and deletion:** Choose Like, Dislike or Remove rating. Each
  delete operation requires **Confirm deletion** and applies to every
  incoming item. Deleting a video is permanent. A successful bodyless
  response produces `{"id":"…","rating":"like"}` or `{"id":"…","deleted":true}`.
  Creates and updates return the YouTube resource.

### Upload a video

Approve `binary-upload` on `youtube.upload` and choose an upload-capable
connection. Supply the output of a file step such as HTTP Request with
**Response format → Binary**. Keep `{{ $json.binary.id }}` for the current
item, specify the matching media type (default `video/mp4`) and a title.
The worker streams the file and JSON metadata as `multipart/related`.
The limit is **5,000,000 bytes per file** and 64 KiB per upload response.
Larger files and resumable uploads are unsupported.

New videos and playlists start private. Uploads default to People & Blogs
and subscriber notifications off. Use **Get many video categories** with
your country code and choose an entry with `snippet.assignable: true`.
You can map a numeric ID through **Enter or map an ID**. An upload receipt
includes the video ID. Check processing status in YouTube Studio.

## Example and pagination

Import [smoke.json](smoke.json), select the authorized account, save and run
with one input. **List liked videos** requests up to two videos and makes
no changes. Each video becomes a separate row by default:

```json
[
  {"id":"a","title":"First"},
  {"id":"b","title":"Second"}
]
```

Map `{{ $json.id }}` or `{{ $json.title }}` in the next step. An empty
list emits zero rows. Increase **Maximum pages** to read more pages in
order. Individual rows contain only video fields.

For manual pagination, turn off **One item per video** to receive one
`{"videos":[…],"nextPageToken":"p2"}` item per input, even for an empty
list. On other paged lists, turn off **One item per result** to get `items`
instead of `videos`. Pass `{{ $json.nextPageToken }}` as the next **Starting
page token**. Stop on `null` to avoid starting again.

Reads default to one page of up to 50 entries. Limits: ten pages, 512 KiB
per API reply, 2 MiB of list metadata per input and 1,024 requests per
execution. Updates and removal by playlist/video pair use two requests
each, so split these into groups of eight inputs. Other changes and
uploads accept up to 16 inputs. Worker deadlines and output limits apply.

## Troubleshooting

| Symptom | Action |
|---|---|
| Cannot sign in or HTTP 401 | Check the redirect URI, test user and channel. Reconnect after revoked or expired consent. |
| HTTP 403, API disabled | Enable YouTube Data API v3 in the OAuth client's project. |
| Permission denied | Check the selected access, channel ownership, tenant grants and whether the playlist allows edits. An upload-only account cannot read or search. |
| Empty search or missing ID | Check content visibility and ID type. Map private content from an authenticated list. A playlist item ID identifies one occurrence. |
| Invalid cursor or HTTP 400 | Clear the token when changing filters. Check country code, assignable category and metadata limits. |
| Quota error or HTTP 429 | Check the project's YouTube quota and wait for reset. Narrow searches and request fewer pages. |
| Timeout, HTTP 5xx or missing receipt | Check service availability and inspect the channel before trying again. A write may have succeeded. Neither write node retries automatically. |
| Upload stays private | Check the Google project's [YouTube audit restrictions](https://developers.google.com/youtube/v3/docs/videos/insert). |

## Upgrade and rollback

**Breaking change in 0.4.0:** `listLiked` now returns individual videos
when `splitLiked` is omitted. Explicit `true` and `false` settings are
preserved. On 0.3.0 you can already enable **One item per video**.

Install and approve this version separately. Create a new read-only
connection and choose it during the reviewed draft upgrade. For flows
that read `{{ $json.videos[0].id }}` or `{{ $json.nextPageToken }}`, turn
off **One item per video** (`splitLiked: false`) to keep the previous
output. To process each video, enable it and map `{{ $json.id }}`. Check
the number of downstream actions before publishing, especially for writes.
Retain the prior installation, credentials and grants
for pinned flows and queued runs. For legacy provider installations, keep
the existing provider available. Restore a previous revision to roll back.
Avoid replaying downstream writes.

## Verification

Build the debug server and run `python3 crates/plugin-host/fixtures/mock_worker.py`
from the core checkout. With Docker available, run here with a fresh bundle path:

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
sh build.sh
python3 -B check.py
../../wormation/target/debug/wormation-server plugin pack --manifest manifest.toml \
  --component plugin.wasm --output target/youtube.wormation-plugin
python3 -B parity.py --export-smoke target/local-smoke.json
```

Expect `wormation:node/node@0.3.0`. The disposable worker routes token
exchange and API calls to loopback. Add `--previous PATH` for a standalone
predecessor. Only the historical 0.1.0 fixture also needs `--legacy-provider
PATH` and `WORMATION_PREVIOUS_SERVER` to seed a pre-retirement tenant.
The checked-in example pins the Linux release component and credential.
Local builds can differ. `--export-smoke target/local-smoke.json` writes a
local copy without changing the shipped example. For a release, download
the `youtube-candidate` CI artifact, then verify the exact file:

```sh
python3 -B check.py --bundle path/to/bundle.wormation-plugin
python3 -B parity.py --bundle path/to/bundle.wormation-plugin --previous path/to/previous.wormation-plugin
```

If the pin changed, regenerate it with `parity.py --bundle PATH --export-smoke
smoke.json` and repeat both checks before tagging. `--marketplace` checks
the published digest. Live verification requires a dedicated test channel
on stock Wormation and a separate catalog review.

Releases use the [Wormation release action](https://github.com/wormation/plugin-release-action) on version tags matching the package manifest.
