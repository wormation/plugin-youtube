"""Replay YouTube requests through a disposable worker after real OAuth checks."""
import argparse
import hashlib
import json
from pathlib import Path
import sys
from urllib.parse import parse_qs, urlsplit

ORIGIN = "https://youtube.googleapis.com"
AUTH = "https://accounts.google.com/o/oauth2/v2/auth"
TOKEN = "https://oauth2.googleapis.com"
SCOPE = "https://www.googleapis.com/auth/youtube.readonly"
NATIVE = "integration.youtube"
HOSTS = ["accounts.google.com", "oauth2.googleapis.com", "youtube.googleapis.com"]
CONFIG = dict(operation="listLiked", pageSize=2, maxPages=2, pageToken="{{ $json.cursor }}")
INPUT = [{"cursor": "start+/="}]


def check(args):
    oauth = consent.OAuth(TOKEN)
    calls = []
    mode = "empty"

    def respond(method, path, headers, raw):
        if path == "/token":
            return oauth.exchange(method, path, headers, raw)
        assert method == "GET" and not raw and headers["x-fixture-origin"] == ORIGIN
        assert headers["Accept"] == "application/json"
        assert headers["Authorization"] in ["Bearer access-native", "Bearer access-youtube"]
        calls.append(path)
        url = urlsplit(path)
        assert url.path == "/youtube/v3/videos"
        query = parse_qs(url.query)
        assert query["myRating"] == ["like"] and query["part"] == ["snippet,contentDetails"]
        token = query.get("pageToken", [""])[0]
        n = len(calls)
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

    with api.tenant(respond) as call:
        native = call("CredentialService/CreateCredential", name="Native YouTube", type="oauth2AuthorizationCode",
                      presetId="youtube", fields=dict(origin=ORIGIN, authorizationUrl=AUTH,
                      tokenUrl=TOKEN+"/token", clientId="fixture", clientSecret="sentinel", scope=SCOPE))["credential"]["id"]
        oauth.authorize(call, native, "native", AUTH, SCOPE)
        assert api.native_resume(call, NATIVE, {"credential": native}, [{}]) == [{"videos": [], "nextPageToken": None}]
        provider = api.install(call, args.provider, "wormation/credential-provider-google" if args.marketplace else None)
        recipe, = [r for r in provider["credentialRequests"] if SCOPE in r["strategy"]]
        consent.activate(call, provider, [recipe["id"]], hosts=HOSTS)
        account = call("CredentialService/CreateCredential", type=recipe["id"], name="YouTube smoke account",
                       fields=dict(client_id="fixture", client_secret="sentinel"))["credential"]["id"]
        oauth.authorize(call, account, "youtube", AUTH, SCOPE)
        plugin = api.install(call, args.bundle, "wormation/plugin-youtube" if args.marketplace else None)
        kind, = plugin["kinds"]
        target, = plugin["credentialRequests"]
        assert plugin["providerPin"] == provider["providerPin"] and SCOPE in target["strategy"]
        print(kind, target["id"], recipe["id"], hashlib.sha256(args.bundle.read_bytes()).hexdigest(), flush=True)
        consent.activate(call, plugin, [target["id"]], enabled=True, hosts=HOSTS)
        activation = dict(package="youtube", version=plugin["version"], installation=plugin["installation"],
                          enabled=True, hosts=HOSTS, approvedTypes=[target["id"]], acknowledgeUnsigned=True)
        data = json.loads(args.bundle.read_bytes())
        data["manifest"]["id"] = "other-reader"
        data["manifest"].pop("signature", None)
        other = call("PluginService/UploadPlugin", manifestJson=json.dumps(data["manifest"]),
                     component=data["component"])["plugin"]
        consent.activate(call, other, [other["credentialRequests"][0]["id"]], enabled=True, hosts=HOSTS)
        consent.link(call, other, account, hosts=HOSTS)
        assert api.run(call, other["kinds"][0], dict(credential=account), [{}])["status"] == "succeeded"
        calls.clear()
        try:
            result = api.run(call, kind, dict(credential=account), [{}])
        except RuntimeError as err:
            assert "credential" in str(err).lower()
        else:
            assert result["status"] == "failed"
        assert not calls
        consent.link(call, plugin, account, hosts=HOSTS)
        smoke = {"format":1, "variables":{}, "flows":[{
            "key":"cc9f36f8-927f-4de5-b7c1-a6d906f1747d", "name":"YouTube · liked videos",
            "credentials":[{"type":recipe["id"],"name":"YouTube smoke account"}],
            "settings":{"tags":["node-smoke-test"]},
            "definition":{"edges":[{"from":"start","to":"read"}],"nodes":[
                {"id":"start","type":"trigger.start","position":{"x":0,"y":0},"config":{}},
                {"id":"read","type":kind,"position":{"x":270,"y":0},
                 "config":{"operation":"listLiked","credential":"rustmation:credential:0","pageSize":1,"maxPages":1}}
            ]}}]}
        if args.marketplace:
            assert json.loads(Path("smoke.json").read_text()) == smoke
        flow_id, = call("VersionService/ImportBundle",bundleJson=json.dumps(smoke))["flowIds"]
        saved = call("FlowService/GetFlow", id=flow_id)["flow"]
        node, = [n for n in saved["nodes"] if n["type"] == kind]
        assert json.loads(node["configJson"])["credential"] == account
        for mode, config, count, ok in [
            ("empty", {}, 1, True), ("pages", CONFIG, 2, True),
            ("cursor", dict(CONFIG, maxPages=1), 1, True), ("ten", {"maxPages":10}, 10, True),
            ("repeat", CONFIG, 1, False), ("bad-id", {}, 1, False),
            ("too-many", CONFIG, 1, False), ("bad-token", {"pageToken":"bad token"}, 0, False),
            ("quota", {}, 1, False), ("expired", {}, 1, False), ("rate", {}, 1, False),
            ("invalid-json", {}, 1, False), ("unavailable", {}, 1, False),
            ("limit", {}, 1, True), ("oversize", {}, 1, False),
            ("aggregate", {"maxPages":5}, 5, True), ("overflow", {"maxPages":5}, 5, False),
        ]:
            pair = []
            for node, who in [(NATIVE, native), (kind, account)]:
                calls.clear()
                result = api.run(call, node, dict(config, credential=who), INPUT)
                assert "access-" not in json.dumps(result) and "sentinel" not in json.dumps(result)
                assert len(calls) == count and result["status"] == ("succeeded" if ok else "failed"), (
                    mode, node, len(calls), result.get("error"))
                if not ok:
                    expected = {"quota":"quota or rate limit", "expired":"rejected the OAuth grant",
                                "rate":"rate limit reached", "bad-token":"starting page token",
                                "bad-id":"invalid video ID", "too-many":"requested page size",
                                "repeat":"repeated page token", "invalid-json":"not valid JSON",
                                "unavailable":"HTTP 503 Service Unavailable", "oversize":"524288 bytes",
                                "overflow":"output byte limit"}
                    assert expected[mode] in result.get("error",""), (mode,node,result.get("error"))
                pair.append((calls.copy(), json.loads(result.get("itemsJson") or "[]")))
            assert pair[0] == pair[1], mode
            print(mode, count, "requests per implementation", flush=True)
        calls.clear()
        if args.migration:
            api.migration(call, [(NATIVE,native),(kind,account)], CONFIG, activation,
                          expected_note="page size 2, maximum pages 2")
            assert not calls
            api.check_second_version(call,args.bundle,activation,flow_id)
        def withdraw():
            consent.activate(call, provider, [], hosts=HOSTS)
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
    parser.add_argument("--provider", type=Path, default=Path("../credential-provider-google/target/release-0.1.0/google-0.1.0.wormation-plugin"))
    parser.add_argument("--marketplace", action="store_true")
    parser.add_argument("--migration", action="store_true")
    parser.add_argument("--export-smoke",type=Path)
    args = parser.parse_args()
    sys.path.insert(0, str(args.wormation.resolve() / "crates/plugin-host/fixtures"))
    import integration as api
    import consent
    check(args)
