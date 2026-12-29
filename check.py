"""Verify YouTube's manifest, WIT and smoke pins without a tenant or OAuth token."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tomllib


def access(manifest):
    assert manifest["id"] == "youtube" and manifest["protocol"] == "0.3.0"
    assert not any(manifest.get(k) for k in (
        "requires_provider", "tenant_hosts", "hosts_from_credentials", "http_credential"))
    assert sorted(manifest["hosts"]) == ["accounts.google.com", "oauth2.googleapis.com", "youtube.googleapis.com"]
    shared = {"expressions", "http", "dependent-choices", "choices:playlistId", "choices:videoId"}
    policies = {
        "youtube.liked": shared | {"batch", "paged-reads", "choices:channelId"},
        "youtube.manage": shared,
        "youtube.upload": {"expressions", "binary-upload"},
    }
    assert set(manifest["kinds"]) == manifest["execution"].keys() == policies.keys()
    for kind, requires in policies.items():
        policy = manifest["execution"][kind]
        assert policy["automatic_retry"] is (kind == "youtube.liked")
        assert set(policy["requires"]) == requires
    binding, = manifest["credential_bindings"]
    account, = manifest["credential_types"]
    assert binding["type"] == account["id"] == "youtube" and binding["required"]
    assert set(binding["kinds"]) == policies.keys()
    assert account["origin"] == "https://youtube.googleapis.com"
    selector, client, secret = account["fields"]
    assert selector["name"] == "access" and selector["default"] == "read"
    assert [o["value"] for o in selector["options"]] == ["read", "edit", "upload"]
    assert client["name"] == "client_id" and secret["name"] == "client_secret" and secret["secret"]
    auth = account["auth"]
    assert auth["kind"] == "oauth2_authorization_code" and auth["offline"]
    assert auth["authorization_url"] == "https://accounts.google.com/o/oauth2/v2/auth"
    assert auth["token_url"] == "https://oauth2.googleapis.com/token"
    assert auth["lookup"] == dict(path="/youtube/v3/search", access=["read", "edit"])
    reads = {("GET", "/youtube/v3/" + resource) for resource in
             ["playlists", "playlistItems", "search", "videos", "videoCategories", "channels"]}
    writes = {(m, "/youtube/v3/" + path) for path, methods in [
        ("playlists", ["POST", "PUT", "DELETE"]), ("playlistItems", ["POST", "DELETE"]),
        ("videos/rate", ["POST"]), ("videos", ["PUT", "DELETE"])] for m in methods}
    upload = {("POST", "/upload/youtube/v3/videos")}
    expected = {"read": ("readonly", reads), "edit": ("force-ssl", reads | writes | upload),
                "upload": ("upload", upload)}
    assert [p["value"] for p in auth["permissions"]] == list(expected)
    for permission in auth["permissions"]:
        suffix, routes = expected[permission["value"]]
        assert permission["scope"] == "https://www.googleapis.com/auth/youtube." + suffix
        assert {(r["method"], r["path"]) for r in permission["routes"]} == routes


def example(manifest, digest, packed):
    flow, = json.loads(Path("smoke.json").read_bytes())["flows"]
    start, read = flow["definition"]["nodes"]
    assert start["type"] == "trigger.start"
    assert read["type"] == f"tenantpkg.youtube.youtube.liked@{manifest['version']}:{digest}", \
        "Stale smoke component pin: regenerate from the tested candidate"
    assert read["config"] == dict(credential="rustmation:credential:0", operation="listLiked",
                                  pageSize=1, maxPages=1)
    if packed:
        # Match Manifest::recipes using the packer's serialized field order.
        recipe = ["youtube", manifest["version"], list(bytes.fromhex(digest)),
                  manifest["credential_types"], manifest["credential_bindings"], "youtube"]
        encoded = json.dumps(recipe, ensure_ascii=False, separators=(",", ":")).encode()
        credential, = flow["credentials"]
        assert credential["type"] == "plugin:" + hashlib.sha256(encoded).hexdigest(), \
            "Stale smoke credential: regenerate from the tested candidate"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", type=Path)
    args = parser.parse_args()
    manifest = tomllib.loads(Path("manifest.toml").read_text())
    assert manifest["version"] == tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
    assert not Path("provider.toml").exists()
    access(manifest)
    if args.bundle:
        raw = args.bundle.read_bytes()
        bundle = json.loads(raw)
        assert manifest["version"] == bundle["manifest"]["version"]
        manifest = bundle["manifest"]
        access(manifest)
        component = base64.b64decode(bundle["component"], validate=True)
        print("Bundle SHA-256:", hashlib.sha256(raw).hexdigest())
    else:
        component = Path("plugin.wasm").read_bytes()
    subprocess.run(["wasm-tools", "validate"], input=component, check=True)
    wit = subprocess.check_output(["wasm-tools", "component", "wit"], input=component).decode()
    assert "export wormation:node/node@0.3.0;" in wit and "import wasi:" not in wit
    digest = hashlib.sha256(component).hexdigest()
    print("Component SHA-256:", digest)
    if args.bundle or os.getenv("GITHUB_REF_TYPE") == "tag":
        example(manifest, digest, bool(args.bundle))
        print("Smoke pins passed.")
    print("YouTube access and protocol passed.")


if __name__ == "__main__":
    main()
