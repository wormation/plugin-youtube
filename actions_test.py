"""Installed YouTube operations. Only called by parity.py's isolated transport."""
import json
from urllib.parse import parse_qs, urlsplit


class Actions:
    def __init__(self):
        self.calls = []
        self.size = 17
        self.lose_reply = False

    def respond(self, method, path, headers, raw):
        if path == "/clip.mp4":
            assert headers["x-fixture-origin"] == "https://example.com"
            assert method == "GET" and "Authorization" not in headers
            return 200, b"\x00" * self.size, {"Content-Type": "video/mp4"}
        assert headers["x-fixture-origin"] == "https://youtube.googleapis.com"
        url = urlsplit(path)
        q = {key: values[0] for key, values in parse_qs(url.query).items()}
        route = url.path.removeprefix("/youtube/v3/")
        self.calls.append((method, route, q))
        if route == "/upload/youtube/v3/videos":
            assert headers["Authorization"] == "Bearer access-upload"
            assert method == "POST" and q == dict(uploadType="multipart", part="snippet,status",
                                                  notifySubscribers="false")
            boundary = headers["Content-Type"].removeprefix("multipart/related; boundary=").encode()
            assert int(headers["Content-Length"]) == len(raw)
            metadata, file = raw.split(b"\r\n--" + boundary + b"\r\nContent-Type: video/mp4\r\n\r\n")
            assert file == b"\x00" * self.size + b"\r\n--" + boundary + b"--\r\n"
            assert json.loads(metadata.split(b"\r\n\r\n")[1]) == dict(
                snippet=dict(title="A clip", description="", categoryId="22"),
                status=dict(privacyStatus="private"))
            return 201, dict(id="uploaded")
        assert headers["Authorization"] in ("Bearer access-youtube", "Bearer access-edit")
        if method == "GET":
            assert not raw
            if route == "search":
                key = q["type"] + "Id"
                if "fields" in q:
                    assert q["q"] == "demo" and q["maxResults"] == "25" and key in q["fields"]
                    if "pageToken" not in q:
                        return 200, dict(items=[], nextPageToken="more+/=")
                    assert q["pageToken"] == "more+/="
                return 200, dict(items=[dict(id={key: "result"}, snippet=dict(title="Demo", channelTitle="Studio"))])
            if route == "videoCategories":
                assert q == dict(regionCode="DE", part="snippet")
                return 200, dict(items=[dict(id="22", snippet=dict(assignable=True))])
            if route == "playlistItems":
                if "playlistId" in q:
                    assert q["playlistId"] == "PL1"
                if "videoId" in q:
                    assert q["videoId"] == "v1" and q["maxResults"] == "2"
                return 200, dict(items=[dict(id="entry.1", snippet=dict(
                    playlistId="PL1", resourceId=dict(videoId="v1")))])
            if route == "playlists" and "id" not in q:
                assert q["mine"] == "true"
                if "pageToken" not in q:
                    return 200, dict(items=[dict(id="PL1")], nextPageToken="+/=")
                assert q["pageToken"] == "+/="
                return 200, dict(items=[dict(id="PL2")], nextPageToken="end")
            if route == "videos" and "id" not in q:
                assert q["chart"] == "mostPopular" and q["regionCode"] == "US"
                return 200, dict(items=[dict(id="popular")])
            assert route in ("channels", "videos", "playlists")
            if q.get("id") == "unknown":
                return 200, dict(items=[])
            return 200, dict(items=[dict(id=q.get("id", "mine"), status=dict(privacyStatus="private"),
                                         snippet=dict(title="Old", description="Keep", categoryId="22"))])
        assert headers["Authorization"] == "Bearer access-edit"
        if method == "DELETE":
            assert q == dict(id={"videos": "v1", "playlists": "PL1", "playlistItems": "entry.1"}[route])
            assert not raw
            return 204, b""
        if route == "videos/rate":
            assert method == "POST" and q == dict(id="v1", rating="like") and not raw
            return 204, b""
        body = json.loads(raw)
        if method == "PUT":
            assert q == dict(part="snippet")
            expected = dict(title="New", description="Keep")
            if route == "videos":
                expected["categoryId"] = "27"
            assert body == dict(id={"videos": "v1", "playlists": "PL1"}[route], snippet=expected)
            return 200, body
        assert method == "POST"
        if route == "playlistItems":
            assert body == dict(snippet=dict(playlistId="PL1", position=0,
                                             resourceId=dict(kind="youtube#video", videoId="v1")))
            return 200, dict(id="entry.1", **body)
        assert route == "playlists" and q == dict(part="snippet,status")
        assert body == dict(snippet=dict(title="Demo", description=""), status=dict(privacyStatus="private"))
        if self.lose_reply:
            return None, None
        return 200, dict(id="PL1", **body)

    def check(self, api, call, plugin, activation, oauth, reader, flow_id):
        def kind(name):
            match, = [k for k in plugin["kinds"] if f".youtube.{name}@" in k]
            return match

        def connect(access, scope):
            account = call("CredentialService/CreateCredential", type=activation["approvedTypes"][0],
                           name="Test " + access, fields=dict(access=access, client_id="fixture",
                                                             client_secret="sentinel"))["credential"]["id"]
            oauth.authorize(call, account, access, "https://accounts.google.com/o/oauth2/v2/auth",
                            "https://www.googleapis.com/auth/youtube." + scope)
            return account

        edit = connect("edit", "force-ssl")
        upload = connect("upload", "upload")
        read_kind, manage_kind = kind("liked"), kind("manage")
        grants = [dict(kind=g["kind"], operation=g["operation"], approved=True) for g in plugin["operations"]]
        assert len(grants) == 6
        request = dict(kind=read_kind, flowId=flow_id, field="videoId", credentialId=reader, search="demo")

        def denied():
            before = len(self.calls)
            try:
                call("PluginService/LookupPluginChoices", **request)
            except RuntimeError as err:
                assert "approval" in str(err), err
            else:
                raise AssertionError("Search without a lookup grant")
            assert len(self.calls) == before

        denied()
        call("PluginService/SetPluginActivation", **activation, operations=grants)
        for grant in grants:
            if not grant["operation"].startswith("choices:"):
                continue
            account = reader if grant["kind"] == read_kind else edit
            req = dict(request, field=grant["operation"].split(":")[1], kind=grant["kind"], credentialId=account)
            first = call("PluginService/LookupPluginChoices", **req)
            page = call("PluginService/LookupPluginChoices", **req, continuation=first["continuation"])
            assert page["choices"] == [dict(label="Demo", value="result", detail="Studio")], page
        print("Five approved, paged title searches passed", flush=True)

        def run(resource, operation, *, write=False, credential=None, count=1, error=None, items=None, **options):
            self.calls.clear()
            config = dict(resource=resource, operation=operation,
                          credential=credential or (edit if write else reader), **options)
            result = api.run(call, manage_kind if write else read_kind, config, items or [{}])
            assert "sentinel" not in json.dumps(result) and "access-" not in json.dumps(result)
            assert len(self.calls) == count, (operation, result.get("error"), self.calls)
            if error is not None:
                assert result["status"] == "failed" and error in result["error"], result
                return
            assert result["status"] == "succeeded", result
            return [row["id"] for row in json.loads(result["itemsJson"])]

        run("playlist", "createPlaylist", write=True, credential=reader, title="Demo", count=0, error="")
        run("video", "getVideo", credential=upload, videoId="v1", count=0, error="")
        run("video", "getVideo", videoId="unknown", error="not found")
        assert run("video", "getVideo", videoId="{{ $json.v }}", items=[{"v": "v1"}, {"v": "v2"}],
                   count=2) == ["v1", "v2"]
        assert run("video", "listVideos") == ["popular"]
        assert run("video", "listVideos", source="mine") == ["result"]
        assert run("channel", "getChannel") == ["mine"]
        assert run("channel", "listChannels", query="Search") == ["result"]
        assert run("videoCategory", "listVideoCategories", regionCode="de") == ["22"]
        assert run("playlist", "getPlaylist", playlistId="PL1") == ["PL1"]
        assert run("playlist", "listPlaylists", maxPages=2, count=2) == ["PL1", "PL2"]
        assert run("playlistItem", "listPlaylistItems", playlistId="PL1") == ["entry.1"]
        assert run("playlistItem", "getPlaylistItem", playlistId="PL1", videoId="v1") == ["entry.1"]
        assert run("playlistItem", "getPlaylistItem", itemBy="id", playlistItemId="entry.1") == ["entry.1"]
        assert run("playlist", "createPlaylist", write=True, title="Demo") == ["PL1"]
        assert run("playlist", "updatePlaylist", write=True, playlistId="PL1", title="New", count=2) == ["PL1"]
        assert run("playlistItem", "addPlaylistItem", write=True, playlistId="PL1", videoId="v1",
                   position="0") == ["entry.1"]
        assert run("playlistItem", "deletePlaylistItem", write=True, playlistId="PL1", videoId="v1",
                   confirmDelete=True, count=2) == ["entry.1"]
        assert run("playlist", "deletePlaylist", write=True, playlistId="PL1", confirmDelete=True) == ["PL1"]
        assert run("video", "rateVideo", write=True, videoId="v1", rating="like") == ["v1"]
        assert run("video", "updateVideo", write=True, title="New", category="27", videoId="v1", count=2) == ["v1"]
        assert run("video", "deleteVideo", write=True, videoId="v1", confirmDelete=True) == ["v1"]
        run("video", "deleteVideo", write=True, videoId="v1", count=0, error="Confirm deletion")
        run("video", "updateVideo", write=True, title="New", videoId="v1", items=[{}]*9, count=0, error="at most 8")
        self.lose_reply = True
        run("playlist", "createPlaylist", write=True, title="Demo", error="Check YouTube")
        self.lose_reply = False
        print("Read and edit operations, mappings, denial, confirmation and lost reply passed", flush=True)
        self.upload(call, kind("upload"), upload, 5_000_000)
        self.upload(call, kind("upload"), upload, 5_000_001, error="5,000,000")
        call("PluginService/SetPluginActivation", **activation)
        denied()
        print("Multipart upload at 5 MB, oversized file rejection and lookup withdrawal passed", flush=True)

    def upload(self, call, kind, account, size, error=None):
        self.calls.clear()
        self.size = size
        flow = call("FlowService/CreateFlow", name="Upload a clip")["flow"]
        start, = flow["nodes"]
        download = dict(url="https://example.com/clip.mp4", responseFormat="binary")
        flow.update(nodes=[start, dict(id="file", type="core.http", behaviorVersion=2,
                                      configJson=json.dumps(download)),
                           dict(id="upload", type=kind, configJson=json.dumps(dict(credential=account, title="A clip")))],
                    edges=[{"from": start["id"], "to": "file"}, {"from": "file", "to": "upload"}])
        run = call("RunService/StartRun", flowId=flow["id"], draft=flow, inputJson="[{}]")["runId"]
        call("RunService/WatchRun", runId=run)
        state = call("RunService/GetRun", runId=run)["state"]["run"]
        if error:
            assert state["status"] == "failed" and error in state["error"] and not self.calls, state
        else:
            assert state["status"] == "succeeded" and len(self.calls) == 1, state
            result = call("RunService/GetNodeData", runId=run, nodeId="upload", side="DATA_SIDE_OUTPUT")
            assert json.loads(result["itemsJson"]) == [dict(id="uploaded")]
