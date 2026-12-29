use super::*;
use std::collections::BTreeMap;

fn reply(status: u16, body: Value) -> host::HttpResponse {
    host::HttpResponse {
        status,
        headers: vec![],
        body: if status == 204 {
            vec![]
        } else {
            body.to_string().into_bytes()
        },
    }
}

fn run(kind: &str, config: Value, fetch: &mut Fetch) -> Result<Vec<Value>, String> {
    let op = form::operation(kind, &config)?;
    let input = Input {
        config: &config,
        render: &|key| Ok(config[key].as_str().unwrap_or("").into()),
    };
    match kind {
        READ => read::run(op, &input, fetch),
        MANAGE => write::run(op, &input, fetch).map(|v| vec![v]),
        _ => panic!(),
    }
}

fn query(req: &host::HttpRequest) -> BTreeMap<String, String> {
    let url = Url::parse(&req.url).unwrap();
    assert_eq!(url.origin().ascii_serialization(), ORIGIN);
    assert!(
        !req.headers
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case("authorization"))
    );
    url.query_pairs().into_owned().collect()
}

#[test]
fn validate_all_forms_and_allowed_choices() {
    for node in form::descriptors() {
        let schema: Value = serde_json::from_str(&node.config_schema).unwrap();
        wormation_plugin_sdk::forms::schema(schema.clone()).unwrap();
        assert!(node.config_schema.len() < 32768);
        assert_eq!(node.automatic_retry, node.kind == READ);
        let fields = schema["fields"].as_array().unwrap();
        assert!(fields.iter().all(|f| f["name"] != "credential"));
        if node.kind == UPLOAD {
            continue;
        }
        assert_eq!(fields[0]["name"], "resource");
        assert_eq!(fields[1]["name"], "operation");
        if node.kind == READ {
            let split = fields.iter().find(|f| f["name"] == "splitLiked").unwrap();
            assert_eq!(split["default"], true);
            assert_eq!(split["showIf"], json!({"operation":["listLiked"]}));
        }
        for option in fields[1]["options"].as_array().unwrap() {
            let config = json!({"resource":option["parents"][0],"operation":option["value"]});
            assert_eq!(
                form::operation(&node.kind, &config).unwrap(),
                option["value"]
            );
        }
    }
    assert_eq!(form::operation(READ, &json!({})).unwrap(), "listLiked");
    assert!(form::operation(MANAGE, &json!({})).is_err());
    assert!(form::operation(READ, &json!({"operation":"deleteVideo"})).is_err());
    assert!(
        form::operation(
            MANAGE,
            &json!({"resource":"playlist","operation":"deleteVideo"})
        )
        .is_err()
    );
}

#[test]
fn paged_search_encodes_query_and_emits_ids() {
    let mut n = 0;
    let mut config = json!({"operation":"listVideos","source":"search","query":"cats & dogs?","channelId":"UC1","pageSize":1,"maxPages":2,"regionCode":"bad"});
    let mut get = |req: &host::HttpRequest| {
        let q = query(req);
        assert!(req.url.contains("/youtube/v3/search?"));
        assert_eq!(q["type"], "video");
        assert_eq!(q["q"], "cats & dogs?");
        assert_eq!(q["channelId"], "UC1");
        assert_eq!(q["maxResults"], "1");
        n += 1;
        if n == 2 {
            assert_eq!(q["pageToken"], "+/=")
        }
        Ok(reply(
            200,
            json!({"items":[{"id":{"videoId":format!("v{n}")}}],"nextPageToken":if n==1 {"+/="}else{"end"}}),
        ))
    };
    assert_eq!(
        run(READ, config.clone(), &mut get).unwrap(),
        [json!({"id":"v1"}), json!({"id":"v2"})]
    );
    config["source"] = json!("mine");
    config["splitItems"] = json!(false);
    assert_eq!(
        run(READ, config, &mut |r| {
            let q = query(r);
            assert_eq!(q["forMine"], "true");
            assert!(!q.contains_key("channelId"));
            Ok(reply(200, json!({"items":[]})))
        })
        .unwrap(),
        [json!({"items":[],"nextPageToken":null})]
    );
}

#[test]
fn individual_reads_verify_the_target_and_ignore_hidden_paging() {
    for (resource, op, key, path) in [
        ("video", "getVideo", "videoId", "videos"),
        ("playlist", "getPlaylist", "playlistId", "playlists"),
        (
            "playlistItem",
            "getPlaylistItem",
            "playlistItemId",
            "playlistItems",
        ),
        ("channel", "getChannel", "channelId", "channels"),
    ] {
        let cfg = json!({"resource":resource,"operation":op,(key):"one","itemBy":"id","maxPages":99,"pageToken":"bad token"});
        for (page, ok) in [
            (json!([{"id":"one"}]), true),
            (json!([]), false),
            (json!([{"id":"two"}]), false),
        ] {
            let data = run(READ, cfg.clone(), &mut |req| {
                assert!(req.url.contains(&format!("/{path}?")));
                assert_eq!(query(req)["id"], "one");
                assert!(!req.url.contains("maxResults"));
                Ok(reply(200, json!({"items":page})))
            });
            assert_eq!(data.is_ok(), ok);
        }
    }
}

#[test]
fn categories_and_owned_lists_use_the_right_filters() {
    for (config, path, filter, value) in [
        (
            json!({"resource":"videoCategory","operation":"listVideoCategories","regionCode":"de"}),
            "videoCategories",
            "regionCode",
            "DE",
        ),
        (
            json!({"operation":"listVideos","regionCode":"us"}),
            "videos",
            "chart",
            "mostPopular",
        ),
        (
            json!({"resource":"channel","operation":"getChannel"}),
            "channels",
            "mine",
            "true",
        ),
        (
            json!({"resource":"playlist","operation":"listPlaylists"}),
            "playlists",
            "mine",
            "true",
        ),
        (
            json!({"resource":"playlistItem","operation":"listPlaylistItems","playlistId":"p"}),
            "playlistItems",
            "playlistId",
            "p",
        ),
    ] {
        let items = run(READ, config, &mut |req| {
            assert!(req.url.contains(&format!("/{path}?")));
            let q = query(req);
            assert_eq!(q[filter], value);
            if path == "videoCategories" {
                assert_eq!(q.len(), 2);
            }
            Ok(reply(
                200,
                json!({"items":[{"id":"a","snippet":{"title":"First"}}]}),
            ))
        })
        .unwrap();
        assert_eq!(items[0]["snippet"]["title"], "First");
    }
}

#[test]
fn liked_output_ignores_the_other_list_setting() {
    let mut get = |_: &host::HttpRequest| {
        Ok(reply(
            200,
            json!({"items":[{"id":"a"},{"id":"b"}],"nextPageToken":"p2"}),
        ))
    };
    let combined = run(
        READ,
        json!({"splitLiked":false,"splitItems":true}),
        &mut get,
    )
    .unwrap();
    assert_eq!(
        combined,
        [json!({"videos":[{"id":"a"},{"id":"b"}],"nextPageToken":"p2"})]
    );
    for config in [
        json!({"operation":"listLiked","splitItems":false}),
        json!({"splitLiked":true,"splitItems":false}),
    ] {
        assert_eq!(
            run(READ, config, &mut get).unwrap(),
            [json!({"id":"a"}), json!({"id":"b"})]
        );
    }
    assert!(run(READ, json!({"splitLiked":"false"}), &mut |_| panic!()).is_err());
}

#[test]
fn status_only_update_preserves_writable_settings_and_rejects_scheduled_publication() {
    let config = json!({"operation":"updateVideo","videoId":"v","newPrivacy":"unlisted"});
    let saved = json!({"license":"youtube","embeddable":false,"privacyStatus":"private",
                     "uploadStatus":"processed","selfDeclaredMadeForKids":false});
    let rows = run(MANAGE, config.clone(), &mut |req| {
        if req.method == "GET" {
            return Ok(reply(200, json!({"items":[{"id":"v","status":saved}]})));
        }
        assert_eq!(req.method, "PUT");
        assert_eq!(query(req)["part"], "status");
        let body: Value = serde_json::from_slice(req.body.as_ref().unwrap()).unwrap();
        assert_eq!(
            body,
            json!({"id":"v","status":{"license":"youtube","embeddable":false,
             "privacyStatus":"unlisted","selfDeclaredMadeForKids":false}})
        );
        Ok(reply(200, body))
    })
    .unwrap();
    assert_eq!(rows[0]["status"]["privacyStatus"], "unlisted");
    let err = run(MANAGE, config, &mut |req| {
        assert_eq!(req.method, "GET");
        Ok(reply(
            200,
            json!({"items":[{"id":"v","status":{"publishAt":"2030-01-01T00:00:00Z"}}]}),
        ))
    })
    .unwrap_err();
    assert!(err.contains("scheduled"));
}

#[test]
fn playlist_edits_ignore_hidden_video_and_creation_options() {
    let config = json!({"resource":"playlist","operation":"updatePlaylist","playlistId":"p",
        "category":"custom","categoryId":"invalid","privacy":"public","clearDescription":true});
    let rows = run(MANAGE, config, &mut |req| {
        if req.method == "GET" {
            return Ok(reply(
                200,
                json!({"items":[{"id":"p","snippet":{"title":"List","description":"old"}}]}),
            ));
        }
        assert_eq!(req.method, "PUT");
        assert_eq!(query(req)["part"], "snippet");
        Ok(reply(
            200,
            serde_json::from_slice(req.body.as_ref().unwrap()).unwrap(),
        ))
    })
    .unwrap();
    assert_eq!(
        rows,
        [json!({"id":"p","snippet":{"title":"List","description":""}})]
    );
}

#[test]
fn invalid_uploads_never_transfer_the_binary() {
    for (field, value) in [
        ("binaryId", ""),
        ("mediaType", "text/plain"),
        ("mediaType", "video/mp4\r\nx: y"),
        ("privacy", "keep"),
        ("category", "custom"),
        ("title", "<empty>"),
    ] {
        let mut cfg = json!({"binaryId":"file","mediaType":"video/mp4","title":"Clip"});
        cfg[field] = json!(value);
        let input = Input {
            config: &cfg,
            render: &|k| Ok(cfg[k].as_str().unwrap_or("").into()),
        };
        assert!(write::upload(&input, |_, _, _| panic!("unexpected upload")).is_err());
    }
}

#[test]
fn invalid_or_unconfirmed_writes_do_not_send() {
    for config in [
        json!({"operation":"deleteVideo","videoId":"v"}),
        json!({"operation":"deleteVideo","confirmDelete":"true","videoId":"v"}),
        json!({"operation":"deleteVideo","confirmDelete":true,"videoId":"v&x=1"}),
        json!({"operation":"deletePlaylistItem","resource":"playlistItem","playlistId":"p","videoId":"v"}),
        json!({"operation":"rateVideo","videoId":"v","rating":"bad"}),
        json!({"operation":"createPlaylist","resource":"playlist","title":" "}),
        json!({"operation":"addPlaylistItem","resource":"playlistItem","videoId":"v","playlistId":"p","position":"-1"}),
    ] {
        assert!(run(MANAGE, config, &mut |_| panic!("unexpected HTTP")).is_err())
    }
}

#[test]
fn updates_merge_only_writable_fields() {
    for (resource, op, key) in [
        ("video", "updateVideo", "videoId"),
        ("playlist", "updatePlaylist", "playlistId"),
    ] {
        let mut calls = 0;
        let config = json!({"resource":resource,"operation":op,(key):"123","title":"New"});
        run(MANAGE,config,&mut |req|{
            calls+=1;
            if calls==1 {
                assert_eq!(req.method,"GET");
                return Ok(reply(200,json!({"items":[{"id":"123","snippet":{"title":"Old","description":"Text","tags":["abc"],"channelId":"readOnly","categoryId":"22","defaultLanguage":"de"}}]})));
            }
            assert_eq!(req.method,"PUT");
            let body:Value=serde_json::from_slice(req.body.as_ref().unwrap()).unwrap();
            let mut expected=json!({"id":"123","snippet":{"title":"New","description":"Text","tags":["abc"],"defaultLanguage":"de"}});
            if resource=="video" {expected["snippet"]["categoryId"]=json!("22");}
            assert_eq!(body,expected);
            assert_eq!(query(req)["part"],"snippet");
            Ok(reply(200,body))
        }).unwrap();
        assert_eq!(calls, 2);
    }
}

#[test]
fn ambiguous_playlist_entries_never_delete() {
    for page in [
        json!({"items":[]}),
        json!({"items":[{"id":"a"},{"id":"b"}]}),
        json!({"items":[{"id":"a"}],"nextPageToken":"x"}),
        json!({"items":[{"id":"a","snippet":{"playlistId":"wrong"}}]}),
    ] {
        let cfg = json!({"operation":"deletePlaylistItem","resource":"playlistItem","playlistId":"p","videoId":"v","confirmDelete":true});
        assert!(
            run(MANAGE, cfg, &mut |req| {
                assert_eq!(req.method, "GET");
                assert_eq!(query(req)["maxResults"], "2");
                Ok(reply(200, page.clone()))
            })
            .is_err()
        );
    }
}

#[test]
fn rate_and_delete_use_bodyless_requests_and_no_retry() {
    for (cfg, method, path) in [
        (
            json!({"operation":"rateVideo","videoId":"v","rating":"none"}),
            "POST",
            "videos/rate",
        ),
        (
            json!({"operation":"deleteVideo","videoId":"v","confirmDelete":true}),
            "DELETE",
            "videos",
        ),
        (
            json!({"operation":"deletePlaylist","resource":"playlist","playlistId":"v","confirmDelete":true}),
            "DELETE",
            "playlists",
        ),
        (
            json!({"operation":"deletePlaylistItem","resource":"playlistItem","itemBy":"id","playlistItemId":"v","confirmDelete":true}),
            "DELETE",
            "playlistItems",
        ),
    ] {
        let mut calls = 0;
        let rows = run(MANAGE, cfg.clone(), &mut |r| {
            calls += 1;
            assert!(r.url.contains(&format!("/{path}?")));
            assert_eq!(r.method, method);
            assert!(r.body.is_none());
            assert_eq!(query(r)["id"], "v");
            Ok(reply(204, Value::Null))
        })
        .unwrap();
        assert_eq!(rows[0]["id"], "v");
        assert!(
            run(MANAGE, cfg, &mut |_| {
                calls += 1;
                Err("lost".into())
            })
            .unwrap_err()
            .contains("Check YouTube")
        );
        assert_eq!(calls, 2);
    }
}

#[test]
fn upload_defaults_private_and_uses_binary_reference() {
    let cfg = json!({"binaryId":"reference","mediaType":"video/mp4","title":"Demo"});
    let input = Input {
        config: &cfg,
        render: &|k| Ok(cfg[k].as_str().unwrap_or("").into()),
    };
    let item=write::upload(&input,|request,id,meta|{
        assert_eq!(request.method,"POST");
        assert_eq!(request.max_response_bytes,65536);
        assert!(request.body.is_none() && request.headers.is_empty());
        assert_eq!(query(request)["uploadType"],"multipart");
        assert_eq!(query(request)["notifySubscribers"],"false");
        assert_eq!(id,"reference");
        assert_eq!(serde_json::from_str::<Value>(meta).unwrap(),json!({"mediaType":"video/mp4","metadata":{"snippet":{"title":"Demo","description":"","categoryId":"22"},"status":{"privacyStatus":"private"}}}));
        Ok(reply(201,json!({"id":"uploaded"})))
    }).unwrap();
    assert_eq!(item["id"], "uploaded");
}

#[test]
fn service_errors_are_actionable_and_do_not_copy_the_body() {
    for (status, reason, help) in [
        (400, "invalidPageToken", "page token"),
        (401, "", "reconnect"),
        (403, "quotaExceeded", "quota"),
        (403, "SERVICE_DISABLED", "enable"),
        (403, "", "ownership"),
        (404, "", "check the ID"),
        (429, "", "rate limit"),
        (503, "", "availability"),
    ] {
        let message = response(reply(
            status,
            json!({"error":{"details":[{"reason":reason}],"message":"sensitive"}}),
        ))
        .unwrap_err();
        assert!(
            message.contains(help) && !message.contains("sensitive"),
            "{message}"
        );
    }
}
