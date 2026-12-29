use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use url::Url;
use wormation_plugin_sdk::guest_v3::{self as api, *};

const KIND: &str = "youtube.liked";
const ENDPOINT: &str = "https://youtube.googleapis.com/youtube/v3/videos";
const FIELDS: &str = "nextPageToken,items(id,snippet(title,description,channelId,channelTitle,publishedAt),contentDetails(duration))";
const REPLY: u32 = 512 * 1024;
const OUTPUT: usize = 2 * 1024 * 1024;
struct YouTube;

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    operation: String,
    page_size: usize,
    max_pages: usize,
    page_token: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            operation: "listLiked".into(),
            page_size: 50,
            max_pages: 1,
            page_token: String::new(),
        }
    }
}
impl Config {
    fn parse(raw: &str) -> Result<Self, String> {
        let c: Self =
            serde_json::from_str(raw).map_err(|_| "invalid YouTube pagination configuration")?;
        if c.operation != "listLiked" {
            return Err("select List Liked Videos".into());
        }
        if !(1..=50).contains(&c.page_size) {
            return Err("page size must be between 1 and 50".into());
        }
        if !(1..=10).contains(&c.max_pages) {
            return Err("maximum pages must be between 1 and 10".into());
        }
        Ok(c)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    #[serde(default)]
    items: Vec<Video>,
    next_page_token: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Video {
    id: String,
    snippet: Option<serde_json::Map<String, Value>>,
    content_details: Option<serde_json::Map<String, Value>>,
}

fn project(video: Video, remaining: &mut usize) -> Result<Value, String> {
    if video.id.is_empty()
        || video.id.len() > 64
        || !video
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("YouTube returned an invalid video ID".into());
    }
    let mut entry = json!({"id":video.id});
    for (fields, keys) in [
        (
            video.snippet,
            &[
                "title",
                "description",
                "channelId",
                "channelTitle",
                "publishedAt",
            ][..],
        ),
        (video.content_details, &["duration"][..]),
    ] {
        if let Some(mut map) = fields {
            for key in keys {
                if let Some(value) = map.remove(*key).filter(|v| !v.is_null()) {
                    if !value.is_string() {
                        return Err("invalid YouTube video page".into());
                    }
                    entry[*key] = value;
                }
            }
        }
    }
    // Native value_size counts UTF-8 bytes before JSON escaping, plus framing.
    let bytes = 2 + entry
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| k.len() + v.as_str().unwrap().len() + 6)
        .sum::<usize>();
    *remaining = remaining
        .checked_sub(bytes)
        .ok_or("YouTube data exceeded the output byte limit")?;
    Ok(entry)
}

fn page(reply: host::HttpResponse) -> Result<Page, String> {
    if (200..300).contains(&reply.status) {
        let body: Value = if reply.status == 204 && reply.body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&reply.body).map_err(|_| "response is not valid JSON")?
        };
        return serde_json::from_value(body).map_err(|_| "invalid YouTube video page".into());
    }
    let body: Value = serde_json::from_slice(&reply.body).unwrap_or_default();
    let quota = body["error"]["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|e| {
            matches!(
                e["reason"].as_str(),
                Some(
                    "quotaExceeded"
                        | "dailyLimitExceeded"
                        | "rateLimitExceeded"
                        | "userRateLimitExceeded"
                )
            )
        });
    Err(match reply.status{
        429=>"YouTube rate limit reached (HTTP 429); wait before retrying".into(),
        403 if quota=>"YouTube quota or rate limit reached (HTTP 403); check your Google Cloud project's quota before retrying".into(),
        n @ (401|403)=>format!("YouTube rejected the OAuth grant (HTTP {n}); check the read-only scope and authorize again"),
        n=>match http::StatusCode::from_u16(n) {
            Ok(status) => format!("YouTube returned HTTP {status}"),
            Err(_) => format!("YouTube returned HTTP {n}"),
        },
    })
}
fn valid(token: &str) -> bool {
    token.len() <= 2048 && token.bytes().all(|b| b.is_ascii_graphic())
}
fn liked(
    config: &Config,
    mut token: String,
    mut fetch: impl FnMut(&host::HttpRequest) -> Result<host::HttpResponse, String>,
) -> Result<String, String> {
    if !valid(&token) {
        return Err("invalid YouTube starting page token".into());
    }
    let mut base = Url::parse(ENDPOINT).unwrap();
    base.query_pairs_mut().extend_pairs([
        ("myRating", "like"),
        ("part", "snippet,contentDetails"),
        ("maxResults", &config.page_size.to_string()),
        ("fields", FIELDS),
    ]);
    let mut seen = BTreeSet::new();
    let mut videos = Vec::new();
    let mut remaining = OUTPUT;
    for _ in 0..config.max_pages {
        let mut url = base.clone();
        if !token.is_empty() {
            url.query_pairs_mut().append_pair("pageToken", &token);
            seen.insert(token);
        }
        let reply = fetch(&host::HttpRequest {
            url: url.into(),
            method: "GET".into(),
            headers: vec![("accept".into(), "application/json".into())],
            body: None,
            timeout_ms: 30000,
            max_response_bytes: REPLY,
        })
        .map_err(|message| match message.as_str() {
            "plugin HTTP response exceeds requested limit" => {
                format!("response exceeds {REPLY} bytes")
            }
            _ => message,
        })?;
        let data = page(reply)?;
        if data.items.len() > config.page_size {
            return Err("YouTube exceeded the requested page size".into());
        }
        for item in data.items {
            videos.push(project(item, &mut remaining)?)
        }
        token = data.next_page_token.unwrap_or_default();
        if token.is_empty() {
            break;
        }
        if !valid(&token) || seen.contains(&token) {
            return Err("YouTube returned an invalid or repeated page token".into());
        }
    }
    Ok(json!({"videos":videos,"nextPageToken":(!token.is_empty()).then_some(token)}).to_string())
}

impl api::exports::wormation::node::node::Guest for YouTube {
    fn descriptors() -> Vec<Descriptor> {
        vec![Descriptor{kind:KIND.into(),display_name:"YouTube".into(),category:"Integrations".into(),description:"List videos liked by the authorized YouTube user.".into(),
        icon:"plugin:youtube".into(),inputs:vec!["main".into()],outputs:vec!["main".into()],dynamic_outputs:false,automatic_retry:true,
        requires:vec![Capability::Batch,Capability::Http,Capability::Expressions],
        config_schema:json!({"pagedReads":true,"fields":[
            {"name":"operation","label":"Operation","type":"select","default":"listLiked","options":[{"value":"listLiked","label":"List Liked Videos"}],"runtimeExpression":false},
            {"name":"pageSize","label":"Page size","type":"number","default":50,"min":1,"max":50,"runtimeExpression":false},
            {"name":"maxPages","label":"Maximum pages","type":"number","default":1,"min":1,"max":10,"runtimeExpression":false},
            {"name":"pageToken","label":"Starting page token","type":"string","expression":true,"default":""}
        ]}).to_string()}]
    }
    fn output_ports(_: String, _: String) -> Vec<String> {
        vec!["main".into()]
    }
    fn execute(kind: String, ctx: Context) -> Result<NodeResult, NodeError> {
        if kind != KIND || ctx.resumed {
            return Err(NodeError::Config(
                "Expected a fresh YouTube invocation".into(),
            ));
        }
        let batch = ctx
            .batch
            .ok_or_else(|| NodeError::Config("Expected a batch window".into()))?;
        let config = Config::parse(&ctx.config).map_err(NodeError::Config)?;
        let mut rows = Vec::new();
        for port in ctx.inputs.iter().filter(|p| p.port == "main") {
            let items: Vec<serde::de::IgnoredAny> = serde_json::from_str(&port.items)
                .map_err(|_| NodeError::Config("Invalid input".into()))?;
            for index in 0..items.len() {
                let source = Source {
                    port: "main".into(),
                    index: batch.offset + index as u32,
                };
                let result = host::render("pageToken", &source).and_then(|raw| {
                    let token = match serde_json::from_str::<Value>(&raw)
                        .map_err(|_| "invalid page token")?
                    {
                        Value::String(s) => s,
                        Value::Null => String::new(),
                        value => value.to_string(),
                    };
                    liked(&config, token, host::http_fetch)
                });
                match result {
                    Ok(item) => rows.push(Outcome::Item(OutputItem {
                        port: "main".into(),
                        item,
                        origin: Some(source),
                    })),
                    Err(message) => {
                        rows.push(Outcome::Failure(ItemError {
                            origin: source,
                            message,
                        }));
                        if !ctx.collect_item_errors {
                            break;
                        }
                    }
                }
            }
        }
        Ok(NodeResult::Output(rows))
    }
}
api::export_v3!(YouTube with_types_in api);

#[cfg(test)]
mod tests {
    use super::*;
    fn reply(body: Value) -> host::HttpResponse {
        host::HttpResponse {
            status: 200,
            headers: vec![],
            body: body.to_string().into_bytes(),
        }
    }
    #[test]
    fn enforces_limits() {
        for raw in [
            r#"{"pageSize":0}"#,
            r#"{"maxPages":11}"#,
            r#"{"pageSize":51}"#,
            r#"{"maxPages":0}"#,
        ] {
            assert!(Config::parse(raw).is_err())
        }
        assert!(liked(&Config::default(), "bad token".into(), |_| panic!()).is_err());
        assert!(
            liked(&Config::default(), "a".into(), |_| Ok(reply(
                json!({"nextPageToken":"a"})
            )))
            .is_err()
        );
    }
    #[test]
    fn projection_and_continuation() {
        let result=liked(&Config::default(),"a+/=".into(),|req|{
            assert!(req.url.ends_with("&pageToken=a%2B%2F%3D"));
            Ok(reply(json!({"items":[{"id":"a","snippet":{"title":"First","tags":["omit"]},"contentDetails":{"duration":"PT2M"}},{"id":"b"}],"nextPageToken":"z"})))
        }).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&result).unwrap(),
            json!({"videos":[{"id":"a","title":"First","duration":"PT2M"},{"id":"b"}],"nextPageToken":"z"})
        );
    }
    #[test]
    fn empty_page_is_one_result() {
        let mut calls = 0;
        let result = liked(&Config::parse("{}").unwrap(), String::new(), |req| {
            calls += 1;
            assert_eq!(req.max_response_bytes, 512 * 1024);
            assert!(!req.url.contains("pageToken="));
            Ok(reply(json!({"items":[]})))
        })
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(
            serde_json::from_str::<Value>(&result).unwrap(),
            json!({"videos":[], "nextPageToken":null})
        );
    }

    #[test]
    fn two_pages_keep_order_duplicates_and_last_cursor() {
        let config = Config::parse(r#"{"maxPages":2,"pageSize":2}"#).unwrap();
        let mut calls = 0;
        let result = liked(&config, "start".into(), |req| {
            calls += 1;
            match calls {
                1 => {
                    assert!(req.url.ends_with("&pageToken=start"));
                    Ok(reply(
                        json!({"items":[{"id":"b"},{"id":"a"}],"nextPageToken":"p2"}),
                    ))
                }
                2 => {
                    assert!(req.url.ends_with("&pageToken=p2"));
                    Ok(reply(
                        json!({"items":[{"id":"a"},{"id":"c"}],"nextPageToken":"p3"}),
                    ))
                }
                _ => panic!("read past maxPages"),
            }
        })
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(
            serde_json::from_str::<Value>(&result).unwrap(),
            json!({"videos":[{"id":"b"},{"id":"a"},{"id":"a"},{"id":"c"}],"nextPageToken":"p3"})
        );
    }

    #[test]
    fn malformed_second_page_fails_the_whole_input() {
        let config = Config::parse(r#"{"maxPages":10}"#).unwrap();
        let mut calls = 0;
        let result = liked(&config, String::new(), |_| {
            calls += 1;
            Ok(reply(if calls == 1 {
                json!({"items":[{"id":"ok"}],"nextPageToken":"p2"})
            } else {
                json!({"items":[{"id":"bad","snippet":{"title":42}}],"nextPageToken":"p3"})
            }))
        });
        assert_eq!(calls, 2);
        assert_eq!(result.unwrap_err(), "invalid YouTube video page");
    }

    #[test]
    fn native_size_includes_field_framing() {
        let video = || serde_json::from_value(json!({"id":"a","snippet":{"title":"ä"}})).unwrap();
        let mut remaining = 24;
        project(video(), &mut remaining).unwrap();
        assert_eq!(remaining, 0);
        assert!(project(video(), &mut 23).is_err());
    }
}
