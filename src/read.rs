use super::*;
use serde::Deserialize;
use std::collections::BTreeSet;

const FIELDS: &str = "nextPageToken,items(id,snippet(title,description,channelId,channelTitle,publishedAt),contentDetails(duration))";
const OUTPUT: usize = 2 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    #[serde(default)]
    items: Vec<Value>,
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

pub fn pages(op: &str, config: &Value) -> Result<usize, String> {
    if !matches!(
        op,
        "listLiked" | "listVideos" | "listPlaylists" | "listPlaylistItems" | "listChannels"
    ) {
        return Ok(1);
    }
    limit(config, "pageSize", 50, 50)?;
    limit(config, "maxPages", 1, 10)
}

fn limit(config: &Value, name: &str, default: usize, max: usize) -> Result<usize, String> {
    let Some(value) = config.get(name) else {
        return Ok(default);
    };
    value
        .as_u64()
        .filter(|v| (1..=max as u64).contains(v))
        .map(|v| v as usize)
        .ok_or_else(|| format!("{name} must be a whole number between 1 and {max}"))
}

fn valid(token: &str) -> bool {
    token.len() <= 2048 && token.bytes().all(|b| b.is_ascii_graphic())
}

fn region(input: &Input) -> Result<String, String> {
    let code = input.text("regionCode")?;
    if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err("Enter a two-letter region code such as US or DE".into());
    }
    Ok(code.to_ascii_uppercase())
}

fn list_url(op: &str, input: &Input) -> Result<Url, String> {
    let mut url = match op {
        "listLiked" => {
            let mut url = endpoint("videos", "");
            url.query_pairs_mut()
                .extend_pairs([("myRating", "like"), ("part", "snippet,contentDetails")]);
            url
        }
        "listPlaylists" => {
            let mut url = endpoint("playlists", PLAYLIST);
            let channel = input.text("channelId")?;
            if channel.trim().is_empty() {
                url.query_pairs_mut().append_pair("mine", "true");
            } else {
                url.query_pairs_mut()
                    .append_pair("channelId", &identifier("channelId", &channel)?);
            }
            url
        }
        "listPlaylistItems" => {
            let mut url = endpoint("playlistItems", ITEM);
            url.query_pairs_mut()
                .append_pair("playlistId", &input.id("playlistId")?);
            url
        }
        "listVideos" if input.choice("source", "popular")? == "popular" => {
            let mut url = endpoint("videos", VIDEO);
            url.query_pairs_mut()
                .append_pair("chart", "mostPopular")
                .append_pair("regionCode", &region(input)?);
            url
        }
        "listVideos" | "listChannels" => {
            let mut url = endpoint("search", "snippet");
            if op == "listChannels" {
                url.query_pairs_mut().append_pair("type", "channel");
            } else {
                url.query_pairs_mut().append_pair("type", "video");
                match input.choice("source", "popular")? {
                    "mine" => {
                        url.query_pairs_mut().append_pair("forMine", "true");
                    }
                    "search" => {
                        let channel = input.text("channelId")?;
                        if !channel.trim().is_empty() {
                            url.query_pairs_mut()
                                .append_pair("channelId", &identifier("channelId", &channel)?);
                        }
                    }
                    _ => return Err("Select a video source".into()),
                }
            }
            let query = input.text("query")?;
            if !query.trim().is_empty() {
                url.query_pairs_mut().append_pair("q", query.trim());
            }
            url
        }
        _ => return Err("Select a YouTube list operation".into()),
    };
    url.query_pairs_mut().append_pair(
        "maxResults",
        &limit(input.config, "pageSize", 50, 50)?.to_string(),
    );
    if op == "listLiked" {
        url.query_pairs_mut().append_pair("fields", FIELDS);
    }
    Ok(url)
}

pub fn run(op: &str, input: &Input, fetch: &mut Fetch) -> Result<Vec<Value>, String> {
    match op {
        "getPlaylist" => {
            return one_by_id("playlists", PLAYLIST, &input.id("playlistId")?, fetch)
                .map(|v| vec![v]);
        }
        "getVideo" => {
            return one_by_id("videos", VIDEO, &input.id("videoId")?, fetch).map(|v| vec![v]);
        }
        "getPlaylistItem" => return playlist_item(input, fetch).map(|v| vec![v]),
        "getChannel" => {
            let channel = input.text("channelId")?;
            if !channel.trim().is_empty() {
                return one_by_id(
                    "channels",
                    CHANNEL,
                    &identifier("channelId", &channel)?,
                    fetch,
                )
                .map(|v| vec![v]);
            }
            let mut url = endpoint("channels", CHANNEL);
            url.query_pairs_mut().append_pair("mine", "true");
            return single(url, fetch).map(|v| vec![v]);
        }
        "listVideoCategories" => {
            let mut url = endpoint("videoCategories", "snippet");
            url.query_pairs_mut()
                .append_pair("regionCode", &region(input)?);
            let page = get(url, fetch)?;
            if page.items.len() > 500 || page.next_page_token.is_some() {
                return Err("Unexpected YouTube video category list".into());
            }
            for item in &page.items {
                resource_id(item)?;
            }
            return Ok(page.items);
        }
        _ => {}
    }
    let count = pages(op, input.config)?;
    let page_size = limit(input.config, "pageSize", 50, 50)?;
    let (split_key, list_key) = if op == "listLiked" {
        ("splitLiked", "videos")
    } else {
        ("splitItems", "items")
    };
    let split = input.flag(split_key, true)?;
    let base = list_url(op, input)?;
    let mut token = input.text("pageToken")?;
    if !valid(&token) {
        return Err("invalid YouTube starting page token".into());
    }
    let mut seen = BTreeSet::new();
    let mut results = Vec::new();
    let mut remaining = OUTPUT;
    for _ in 0..count {
        let mut url = base.clone();
        if !token.is_empty() {
            url.query_pairs_mut().append_pair("pageToken", &token);
            seen.insert(token);
        }
        let data = get(url, fetch)?;
        if data.items.len() > page_size {
            return Err("YouTube exceeded the requested page size".into());
        }
        for mut item in data.items {
            if op == "listLiked" {
                let video =
                    serde_json::from_value(item).map_err(|_| "invalid YouTube video page")?;
                item = project(video, &mut remaining)?;
            } else {
                if base.path().ends_with("/search") {
                    let key = if op == "listChannels" {
                        "channelId"
                    } else {
                        "videoId"
                    };
                    let id = item["id"][key]
                        .as_str()
                        .ok_or("Missing YouTube search result ID")?
                        .to_owned();
                    item["id"] = Value::String(id);
                }
                resource_id(&item)?;
                remaining = remaining
                    .checked_sub(item.to_string().len())
                    .ok_or("YouTube data exceeded the output byte limit; request fewer pages")?;
            }
            results.push(item);
        }
        token = data.next_page_token.unwrap_or_default();
        if token.is_empty() {
            break;
        }
        if !valid(&token) || seen.contains(&token) {
            return Err("YouTube returned an invalid or repeated page token".into());
        }
    }
    if split {
        return Ok(results);
    }
    Ok(vec![
        json!({(list_key):results,"nextPageToken":(!token.is_empty()).then_some(token)}),
    ])
}

fn get(url: Url, fetch: &mut Fetch) -> Result<Page, String> {
    let liked = url.query_pairs().any(|(key, _)| key == "myRating");
    let body = send("GET", url, None, fetch)?;
    // The historical partial-response projection allows a missing empty list.
    if !body.is_object() || (!liked && !body["items"].is_array()) || body.get("error").is_some() {
        return Err("Invalid YouTube page".into());
    }
    serde_json::from_value(body).map_err(|_| "Invalid YouTube page".into())
}

fn single(url: Url, fetch: &mut Fetch) -> Result<Value, String> {
    let mut page = get(url, fetch)?;
    if page.items.len() > 1 || page.next_page_token.is_some_and(|s| !s.is_empty()) {
        return Err("More than one YouTube entry matched; use the exact item ID".into());
    }
    let item = page
        .items
        .pop()
        .ok_or("YouTube resource not found; check the ID and channel access")?;
    resource_id(&item)?;
    Ok(item)
}

const CHANNEL: &str = "snippet,contentDetails,statistics";
const VIDEO: &str = "snippet,status,contentDetails,statistics";
const PLAYLIST: &str = "snippet,status,contentDetails";
const ITEM: &str = "snippet,contentDetails,status";

pub fn one_by_id(resource: &str, part: &str, id: &str, fetch: &mut Fetch) -> Result<Value, String> {
    let mut url = endpoint(resource, part);
    url.query_pairs_mut().append_pair("id", id);
    let item = single(url, fetch)?;
    if item["id"] != id {
        return Err("YouTube returned a different resource ID".into());
    }
    Ok(item)
}

pub fn playlist_item(input: &Input, fetch: &mut Fetch) -> Result<Value, String> {
    match input.choice("itemBy", "video")? {
        "id" => one_by_id("playlistItems", ITEM, &input.id("playlistItemId")?, fetch),
        "video" => {
            let playlist = input.id("playlistId")?;
            let video = input.id("videoId")?;
            let mut url = endpoint("playlistItems", ITEM);
            url.query_pairs_mut()
                .append_pair("playlistId", &playlist)
                .append_pair("videoId", &video)
                .append_pair("maxResults", "2");
            let item = single(url, fetch)?;
            if item["snippet"]["playlistId"] != playlist
                || item["snippet"]["resourceId"]["videoId"] != video
            {
                return Err("YouTube returned a different playlist or video".into());
            }
            Ok(item)
        }
        _ => Err("Choose how to identify the playlist item".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn liked(
        config: &Value,
        token: String,
        mut fetch: impl FnMut(&host::HttpRequest) -> Result<host::HttpResponse, String>,
    ) -> Result<Vec<Value>, String> {
        let render = |_: &str| Ok(token.clone());
        run(
            "listLiked",
            &Input {
                config,
                render: &render,
            },
            &mut fetch,
        )
    }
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
            assert!(pages("listLiked", &serde_json::from_str(raw).unwrap()).is_err())
        }
        assert!(liked(&json!({}), "bad token".into(), |_| panic!()).is_err());
        assert!(
            liked(&json!({}), "a".into(), |_| Ok(reply(
                json!({"nextPageToken":"a"})
            )))
            .is_err()
        );
    }
    #[test]
    fn liked_videos_default_to_projected_rows_even_with_a_cursor() {
        let rows = liked(&json!({}), "a+/=".into(), |req| {
            assert!(req.url.ends_with("&pageToken=a%2B%2F%3D"));
            Ok(reply(json!({
                "items":[
                    {"id":"a","snippet":{"title":"First","description":"","tags":["omit"]},
                     "contentDetails":{"duration":"PT2M"}},
                    {"id":"b","snippet":{"channelTitle":"Studio","channelId":"UC2",
                     "publishedAt":"2026-01-02T03:04:05Z"}}
                ],
                "nextPageToken":"z"
            })))
        })
        .unwrap();
        assert_eq!(
            rows,
            [
                json!({"id":"a","title":"First","description":"","duration":"PT2M"}),
                json!({"id":"b","channelTitle":"Studio","channelId":"UC2","publishedAt":"2026-01-02T03:04:05Z"})
            ]
        );
    }
    #[test]
    fn empty_liked_page_only_emits_an_item_in_combined_mode() {
        let mut calls = 0;
        let result = liked(&json!({}), String::new(), |req| {
            calls += 1;
            assert_eq!(req.max_response_bytes, 512 * 1024);
            assert!(!req.url.contains("pageToken="));
            Ok(reply(json!({"items":[]})))
        })
        .unwrap();
        assert_eq!(calls, 1);
        assert!(result.is_empty());
        let config = json!({"splitLiked":false});
        assert_eq!(
            liked(&config, String::new(), |_| Ok(reply(json!({})))).unwrap(),
            [json!({"videos":[], "nextPageToken":null})]
        );
    }

    #[test]
    fn two_pages_keep_order_duplicates_and_last_cursor() {
        let config = json!({"maxPages":2,"pageSize":2,"splitLiked":false});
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
            result,
            [json!({"videos":[{"id":"b"},{"id":"a"},{"id":"a"},{"id":"c"}],"nextPageToken":"p3"})]
        );
    }

    #[test]
    fn malformed_second_page_fails_the_whole_input() {
        let config = json!({"maxPages":10});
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
