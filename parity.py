"""Exercise installed youtube against the disposable loopback worker."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import sys
from urllib.parse import parse_qs, urlsplit

import actions_test

ORIGIN = "https://youtube.googleapis.com"
AUTH = "https://accounts.google.com/o/oauth2/v2/auth"
TOKEN = "https://oauth2.googleapis.com"
SCOPE = "https://www.googleapis.com/auth/youtube.readonly"
HOSTS = ["accounts.google.com", "oauth2.googleapis.com", "youtube.googleapis.com"]
CONFIG = dict(operation="listLiked", pageSize=2, maxPages=2, pageToken="{{ $json.cursor }}")
INPUT = [{"cursor": "start+/="}]
PREVIOUS_SHA = "157bbc6b7a457735814013c9bb8f0f3f3d49635f7fd7a33a29a6a6fe9bf45f40"


def save_and_reopen(call, flow):
    saved = call("FlowService/SaveFlow", flow=flow, expectedDraftVersion=flow["draftVersion"])["flow"]
    reopened = call("FlowService/GetFlow", id=flow["id"])["flow"]
    assert reopened["draftVersion"] == saved["draftVersion"]
    return reopened


def execute(call, flow, inputs):
    run = call("RunService/StartRun", flowId=flow["id"], draft=flow, inputJson=json.dumps(inputs))["runId"]
    call("RunService/WatchRun", runId=run)
    state = call("RunService/GetRun", runId=run)["state"]["run"]
    assert state["status"] == "succeeded", state.get("error")

    def output(node):
        data = call("RunService/GetNodeData", runId=run, nodeId=node, side="DATA_SIDE_OUTPUT")
        assert "access-" not in json.dumps(data) and "sentinel" not in json.dumps(data)
        return json.loads(data["itemsJson"])
    return output


def downstream(call, flow, kind, account, calls):
    """Run the example, then use combined pages to drive a per-video continuation."""
    start, = [n["id"] for n in flow["nodes"] if n["type"] == "trigger.start"]
    reader, = [n for n in flow["nodes"] if n["type"] == kind]
    read = reader["id"]
    calls.clear()
    assert execute(call, flow, [{}])(read) == [dict(id="v0"), dict(id="other0")]
    assert len(calls) == 1

    reader["configJson"] = json.dumps(dict(json.loads(reader["configJson"]), splitLiked=False))
    output = dict(keepOnlySet=True, assignments=[
        dict(name="first", value="{{ $json.videos[0].id }}"),
        dict(name="cursor", value="{{ $json.nextPageToken }}"),
        dict(name="source", value="{{ $('" + start + "').linked().source }}")])
    continuation = dict(credential=account, pageSize=2, maxPages=1, pageToken="{{ $json.cursor }}")
    per_video = dict(keepOnlySet=True, assignments=[
        dict(name="video", value="{{ $json.id }}"),
        dict(name="source", value="{{ $('" + start + "').linked().source }}")])
    flow["nodes"].extend([
        dict(id="mapped", type="core.set", configJson=json.dumps(output)),
        dict(id="next", type=kind, configJson=json.dumps(continuation)),
        dict(id="videos", type="core.set", configJson=json.dumps(per_video))])
    flow["edges"].extend([{"from": read, "to": "mapped"}, {"from": "mapped", "to": "next"},
                          {"from": "next", "to": "videos"}])
    flow = save_and_reopen(call, flow)
    for node in flow["nodes"]:
        if node["type"] == kind:
            assert json.loads(node["configJson"])["credential"] == account
    inputs = [{"source": f"input-{i}"} for i in range(16)]
    calls.clear()
    data = execute(call, flow, inputs)
    assert data(read) == [dict(videos=[dict(id=f"v{i}"), dict(id=f"other{i}")],
                               nextPageToken=f"next-{i}") for i in range(16)]
    assert data("mapped") == [dict(first=f"v{i}", cursor=f"next-{i}", **item)
                              for i, item in enumerate(inputs)]
    # Input zero has no more videos. Each other input, including the next batch, has two.
    expected = [dict(video=f"next-{i}-{suffix}", source=f"input-{i}")
                for i in range(1, 16) for suffix in ("a", "b")]
    assert data("next") == [dict(id=row["video"]) for row in expected]
    assert data("videos") == expected
    assert len(calls) == 32
    print("Smoke rows, 16 combined pages and 30 linked continuation rows passed", flush=True)


def seed_previous(call, previous, oauth, legacy_provider):
    shared = uses_provider(previous)
    if shared:
        assert hashlib.sha256(previous.read_bytes()).hexdigest() == PREVIOUS_SHA
        provider = api.install(call, legacy_provider)
        recipe, = [r for r in provider["credentialRequests"] if SCOPE in r["strategy"]]
        consent.activate(call, provider, [recipe["id"]], hosts=HOSTS)
    else:
        old = api.install(call, previous)
        assert old["package"] == "youtube" and sorted(old["requestedHosts"]) == HOSTS
        recipe, = old["credentialRequests"]
        consent.activate(call, old, [recipe["id"]], enabled=True, hosts=HOSTS)
    legacy = call("CredentialService/CreateCredential", type=recipe["id"], name="Legacy YouTube",
                  fields=dict(client_id="fixture", client_secret="sentinel"))["credential"]["id"]
    oauth.authorize(call, legacy, "youtube", AUTH, SCOPE)
    if shared:
        old = api.install(call, previous)
        consent.activate(call, old, [old["credentialRequests"][0]["id"]], enabled=True, hosts=HOSTS)
        consent.link(call, old, legacy, hosts=HOSTS)
    source, = [k for k in old["kinds"] if ".youtube.liked@" in k]
    flow = call("FlowService/CreateFlow", name="YouTube upgrade")["flow"]
    start, = flow["nodes"]
    config = dict(CONFIG, credential=legacy)
    flow.update(nodes=[start, dict(id="read", type=source, configJson=json.dumps(config))],
                edges=[{"from": start["id"], "to": "read"}])
    saved = save_and_reopen(call, flow)
    pinned = call("VersionService/PublishFlow", flowId=flow["id"], expectedDraftVersion=saved["draftVersion"],
                  expectedPublishedVersion=saved.get("publishedVersion", "0"))["flow"]
    return pinned, config, source, execute(call, pinned, INPUT)("read")


def uses_provider(bundle):
    return bool(json.loads(bundle.read_bytes())["manifest"].get("requires_provider"))


def check_upgrade(call, previous, kind, account, calls):
    pinned, config, source, before = previous
    calls.clear()
    original = execute(call, pinned, INPUT)("read")
    requests = calls.copy()
    assert len(requests) == 2 and len(original) == 1 and before == original
    config["credential"] = account
    config["splitLiked"] = False  # Keep the prior page shape during the reviewed upgrade.
    selection = dict(nodeId="read", source=source, target=kind, configJson=json.dumps(config))
    review = call("FlowService/ReviewPluginUpgrade", flow=pinned, selection=[selection])
    assert review["diagnostics"][0]["status"] == "Ready", review["diagnostics"]
    patch, = review["patch"]
    draft = call("FlowService/GetFlow", id=pinned["id"])["flow"]
    step = next(n for n in draft["nodes"] if n["id"] == "read")
    step.update(type=patch["target"], configJson=patch.get("configJson") or step["configJson"])
    draft = save_and_reopen(call, draft)
    step = next(n for n in draft["nodes"] if n["id"] == "read")
    assert step["type"] == kind and json.loads(step["configJson"]) == config
    assert draft["publishedVersion"] == pinned["publishedVersion"]
    calls.clear()
    assert execute(call, draft, INPUT)("read") == original
    assert calls == requests
    step["configJson"] = json.dumps(dict(config, splitLiked=True))
    draft = save_and_reopen(call, draft)
    calls.clear()
    assert execute(call, draft, INPUT)("read") == original[0]["videos"]
    restored = call("VersionService/RestoreVersion", flowId=pinned["id"], version=pinned["publishedVersion"],
                    expectedDraftVersion=draft["draftVersion"])["flow"]
    assert restored["nodes"] == pinned["nodes"]
    assert calls == requests, (calls, requests)
    calls.clear()
    assert execute(call, restored, INPUT)("read") == before and calls == requests
    print("Reviewed upgrade from", source, "combined and individual output and rollback passed", flush=True)


def check(args):
    oauth = consent.OAuth(TOKEN)
    actions = actions_test.Actions()
    calls = []
    mode = "empty"

    def respond(method, path, headers, raw):
        if path == "/token":
            return oauth.exchange(method, path, headers, raw)
        if mode == "actions":
            return actions.respond(method, path, headers, raw)
        assert method == "GET" and not raw and headers["x-fixture-origin"] == ORIGIN
        assert headers["Accept"] == "application/json"
        assert headers["Authorization"] == "Bearer access-youtube"
        calls.append(path)
        url = urlsplit(path)
        assert url.path == "/youtube/v3/videos"
        query = parse_qs(url.query)
        assert query["myRating"] == ["like"] and query["part"] == ["snippet,contentDetails"]
        token = query.get("pageToken", [""])[0]
        n = len(calls)
        if mode == "smoke":
            assert query["maxResults"] == ["2"]
            if token:
                return 200, dict(items=[] if token == "next-0" else
                                 [dict(id=token+"-a"), dict(id=token+"-b")])
            return 200, dict(items=[dict(id=f"v{n-1}"), dict(id=f"other{n-1}")], nextPageToken=f"next-{n-1}")
        if mode == "mixed":
            if token == "input-15":
                return 401, {"error": {"message": "access-youtube"}}
            return 200, dict(items=[dict(id=token)])
        if mode == "empty":
            return 200, {}
        if mode == "invalid-json":
            return 200, b"not-json"
        if mode == "unavailable":
            return 503, b"unavailable"
        if mode == "repeat":
            return 200, {"nextPageToken": token}
        if mode == "bad-id":
            return 200, {"items": [{"id": "../"}]}
        if mode in ["quota", "expired", "rate"]:
            return {"quota": 403, "expired": 401, "rate": 429}[mode], {
                "error": {"errors": [{"reason": "quotaExceeded"}], "message": "access-youtube"}}
        if mode in ["limit", "oversize"]:
            return 200, b'{"items":[]}'.ljust(512*1024 + int(mode == "oversize"))
        if mode in ["aggregate", "overflow"]:
            # One id byte and description plus 27 bytes of native value framing.
            size = 420000 if n < 5 else 2*1024*1024 - 4*420000 + int(mode == "overflow")
            return 200, dict(items=[dict(id="v", snippet=dict(description="x"*(size-28)))],
                             nextPageToken=str(n) if n < 5 else "")
        if mode == "ten":
            return 200, dict(items=[dict(id=f"v{n}_{i}") for i in range(50)], nextPageToken=str(n))
        if mode == "too-many":
            return 200, dict(items=[dict(id="vid")]*3)
        return 200, dict(items=[dict(id=f"v{n}", snippet=dict(title="A", channelTitle="B", tags=["omit"]),
                                     contentDetails=dict(duration="PT3M")), dict(id=f"other{n}")],
                         nextPageToken="next+/=" if n == 1 else None)

    upgrade = bool(args.previous and uses_provider(args.previous))
    with api.tenant(respond, upgrade=upgrade) as call:
        if args.previous:
            mode = "pages"
            previous = seed_previous(call, args.previous, oauth, args.legacy_provider)
            if upgrade:
                call.upgrade()
        plugin = api.install(call, args.bundle, "wormation/plugin-youtube" if args.marketplace else None)
        kind, = [k for k in plugin["kinds"] if ".youtube.liked@" in k]
        data = json.loads(args.bundle.read_bytes())
        digest = hashlib.sha256(base64.b64decode(data["component"])).hexdigest()
        if args.bundle == Path("target/youtube.wormation-plugin"):
            assert digest == hashlib.sha256(Path("plugin.wasm").read_bytes()).hexdigest()
        assert kind == f"tenantpkg.youtube.youtube.liked@{data['manifest']['version']}:{digest}"
        target, = plugin["credentialRequests"]
        assert not plugin.get("providerPin") and SCOPE in target["strategy"]
        assert sorted(plugin["requestedHosts"]) == HOSTS
        print(kind, target["id"], hashlib.sha256(args.bundle.read_bytes()).hexdigest(), flush=True)
        consent.activate(call, plugin, [target["id"]], enabled=True, hosts=HOSTS)
        activation = dict(package="youtube", version=plugin["version"], installation=plugin["installation"],
                          enabled=True, hosts=HOSTS, approvedTypes=[target["id"]], acknowledgeUnsigned=True)
        account = call("CredentialService/CreateCredential", type=target["id"], name="YouTube smoke account",
                       fields=dict(client_id="fixture", client_secret="sentinel"))["credential"]["id"]
        oauth.authorize(call, account, "youtube", AUTH, SCOPE)
        data["manifest"]["id"] = "other-reader"
        data["manifest"].pop("signature", None)
        other = call("PluginService/UploadPlugin", manifestJson=json.dumps(data["manifest"]),
                     component=data["component"])["plugin"]
        consent.activate(call, other, [other["credentialRequests"][0]["id"]], enabled=True, hosts=HOSTS)
        calls.clear()
        try:
            foreign, = [k for k in other["kinds"] if ".youtube.liked@" in k]
            result = api.run(call, foreign, dict(credential=account), [{}])
        except RuntimeError as err:
            assert "credential" in str(err).lower()
        else:
            assert result["status"] == "failed"
        assert not calls
        smoke = {"format":1, "variables":{}, "flows":[{
            "key":"cc9f36f8-927f-4de5-b7c1-a6d906f1747d", "name":"YouTube · liked videos",
            "credentials":[{"type":target["id"],"name":"YouTube smoke account"}],
            "settings":{"tags":["node-smoke-test"]},
            "definition":{"edges":[{"from":"start","to":"read"}],"nodes":[
                {"id":"start","type":"trigger.start","position":{"x":0,"y":0},"config":{}},
                {"id":"read","type":kind,"position":{"x":270,"y":0},
                 "config":{"operation":"listLiked","credential":"rustmation:credential:0","pageSize":2,"maxPages":1}}
            ]}}]}
        if not args.export_smoke:
            fixture = json.loads(Path("smoke.json").read_text())
            assert fixture == smoke
        flow_id, = call("VersionService/ImportBundle",bundleJson=json.dumps(smoke))["flowIds"]
        saved = call("FlowService/GetFlow", id=flow_id)["flow"]
        node, = [n for n in saved["nodes"] if n["type"] == kind]
        assert json.loads(node["configJson"])["credential"] == account
        mode = "smoke"
        downstream(call, saved, kind, account, calls)
        if args.previous:
            mode = "pages"
            check_upgrade(call, previous, kind, account, calls)
        mode = "actions"
        actions.check(api, call, plugin, activation, oauth, account, flow_id)
        mode = "mixed"
        inputs = [dict(cursor=f"input-{i}") for i in range(17)]
        for collect in [False, True]:
            calls.clear()
            result = api.run(call, kind, dict(CONFIG, credential=account), inputs, collect=collect)
            assert "access-" not in json.dumps(result) and "sentinel" not in json.dumps(result)
            assert len(calls) == (17 if collect else 16)
            if collect:
                failure, = result["failures"]
                assert failure["error"].startswith("item 15:") and "HTTP 401" in failure["error"]
                assert json.loads(result["itemsJson"]) == [
                    dict(id=item["cursor"])
                    for i, item in enumerate(inputs) if i != 15]
            else:
                assert result["status"] == "failed" and "HTTP 401" in result["error"]
        print("Stop and collect at input 15 passed", flush=True)
        for mode, config, count, ok in [
            ("empty", {}, 1, True), ("pages", CONFIG, 2, True),
            ("cursor", dict(CONFIG, maxPages=1), 1, True), ("ten", {"maxPages":10,"splitLiked":False}, 10, True),
            ("repeat", CONFIG, 1, False), ("bad-id", {}, 1, False),
            ("too-many", CONFIG, 1, False), ("bad-token", {"pageToken":"bad token"}, 0, False),
            ("quota", {}, 1, False), ("expired", {}, 1, False), ("rate", {}, 1, False),
            ("invalid-json", {}, 1, False), ("unavailable", {}, 1, False),
            ("limit", {}, 1, True), ("oversize", {}, 1, False),
            ("aggregate", {"maxPages":5}, 5, True), ("overflow", {"maxPages":5}, 5, False),
        ]:
            calls.clear()
            result = api.run(call, kind, dict(config, credential=account), INPUT)
            assert "access-" not in json.dumps(result) and "sentinel" not in json.dumps(result)
            assert len(calls) == count and result["status"] == ("succeeded" if ok else "failed"), (
                mode, kind, len(calls), result.get("error"))
            if not ok:
                expected = {"quota":"quota or rate limit", "expired":"rejected the OAuth grant",
                            "rate":"rate limit reached", "bad-token":"starting page token",
                            "bad-id":"invalid video ID", "too-many":"requested page size",
                            "repeat":"repeated page token", "invalid-json":"not valid JSON",
                            "unavailable":"HTTP 503 Service Unavailable", "oversize":"524288 bytes",
                            "overflow":"output byte limit"}
                assert expected[mode] in result.get("error",""), (mode,kind,result.get("error"))
            rows = json.loads(result.get("itemsJson") or "[]")
            if mode == "empty":
                assert rows == []
            if mode in ["pages", "cursor"]:
                videos = []
                for i in range(1, count + 1):
                    videos.extend([dict(id=f"v{i}", title="A", channelTitle="B", duration="PT3M"),
                                   dict(id=f"other{i}")])
                assert rows == videos
            if mode == "ten":
                assert rows == [dict(videos=[dict(id=f"v{n}_{i}") for n in range(1, 11)
                                                   for i in range(50)], nextPageToken="10")]
            print(mode, count, "requests per run", flush=True)
        calls.clear()
        api.check_second_version(call, args.bundle, activation, flow_id)
        def withdraw():
            call("PluginService/SetPluginActivation", **dict(activation, approvedTypes=[]))
        result = api.resume_snapshot(call, kind, dict(credential=account), [{}], before_resume=withdraw)
        assert result["status"] == "failed" and not calls
        second = call("TeamService/CreateTenant", name="Second", slug="second")["tenantId"]
        call("TeamService/SwitchTenant", tenantId=second)
        assert not call("PluginService/ListPlugins").get("plugins")
        try:
            api.run(call,kind,dict(credential=account),[{}])
        except RuntimeError as err:
            assert "sentinel" not in str(err)
        else:
            raise AssertionError("foreign tenant admitted YouTube")
        assert not calls
        if args.export_smoke:
            args.export_smoke.write_text(json.dumps(smoke, ensure_ascii=False, indent=2)+"\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wormation", type=Path, default=Path("../../wormation"))
    parser.add_argument("--bundle", type=Path, default=Path("target/youtube.wormation-plugin"))
    parser.add_argument("--previous", type=Path, help="prior standalone bundle or legacy 0.1.0 for upgrade and rollback")
    parser.add_argument("--legacy-provider", type=Path, default=Path("../credential-provider-google/google.wormation-plugin"))
    parser.add_argument("--marketplace", action="store_true")
    parser.add_argument("--export-smoke",type=Path)
    args = parser.parse_args()
    sys.path.insert(0, str(args.wormation.resolve() / "crates/plugin-host/fixtures"))
    import integration as api
    import consent
    check(args)
