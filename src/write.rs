use super::*;

// Non-batched invocations have 16 host calls. Reserve the full cost before
// the first mutation, including the read needed to merge a YouTube PUT.
pub fn input_limit(op: &str, config: &Value) -> usize {
    match op {
        "updatePlaylist" | "updateVideo" => 8,
        "deletePlaylistItem" if config["itemBy"] != "id" => 8,
        _ => 16,
    }
}

fn title(text: &str, video: bool) -> Result<(), String> {
    let max = if video { 100 } else { 150 };
    if text.trim().is_empty()
        || text.chars().count() > max
        || text.contains(['<', '>'])
        || text.chars().any(char::is_control)
    {
        return Err(format!(
            "Enter a title of 1–{max} characters without angle brackets or line breaks"
        ));
    }
    Ok(())
}

fn category(input: &Input, default: &str) -> Result<Option<String>, String> {
    let choice = input.choice("category", default)?;
    if choice == "keep" && default == "keep" {
        return Ok(None);
    }
    let id = if choice == "custom" {
        input.text("categoryId")?
    } else {
        choice.to_owned()
    };
    let id = id.trim();
    if id.is_empty()
        || id.len() > 10
        || !id.bytes().all(|b| b.is_ascii_digit())
        || id.starts_with('0')
    {
        return Err("Choose an assignable YouTube category or enter its numeric ID".into());
    }
    Ok(Some(id.into()))
}

fn privacy<'a>(input: &'a Input, update: bool) -> Result<&'a str, String> {
    let value = if update {
        input.choice("newPrivacy", "keep")?
    } else {
        input.choice("privacy", "private")?
    };
    match value {
        "keep" if update => Ok(value),
        "private" | "unlisted" | "public" => Ok(value),
        _ => Err("Select a valid YouTube visibility".into()),
    }
}

// Only send the parts being changed. For those parts YouTube replaces omitted
// writable properties, so carry them forward while excluding read-only data.
fn metadata(
    input: &Input,
    video: bool,
    existing: Option<&Value>,
) -> Result<(Value, &'static str), String> {
    let update = existing.is_some();
    let name = input.text("title")?;
    let description = input.text("description")?;
    let clear = update && input.flag("clearDescription", false)?;
    if clear && !description.is_empty() {
        return Err("Choose either a new description or Clear description".into());
    }
    if description.len() > 5000 || (video && description.contains(['<', '>'])) {
        return Err(
            "Limit descriptions to 5,000 bytes. Video descriptions cannot contain < or >.".into(),
        );
    }
    let category = if video {
        category(input, if update { "keep" } else { "22" })?
    } else {
        None
    };
    let visibility = privacy(input, update)?;
    let change_snippet = !update
        || !name.trim().is_empty()
        || !description.is_empty()
        || clear
        || category.is_some();
    let part = match (change_snippet, visibility != "keep") {
        (true, true) => "snippet,status",
        (true, false) => "snippet",
        (false, true) => "status",
        (false, false) => return Err("Choose at least one field to update".into()),
    };
    let mut body = json!({});
    if let Some(item) = existing {
        body["id"] = item["id"].clone();
    }
    if change_snippet {
        let mut snippet = json!({});
        if let Some(item) = existing {
            let current = item["snippet"]
                .as_object()
                .ok_or("Missing current YouTube metadata; update cancelled")?;
            for key in ["title", "description", "tags", "defaultLanguage"] {
                if let Some(v) = current.get(key) {
                    snippet[key] = v.clone();
                }
            }
            if video {
                for key in ["categoryId", "defaultAudioLanguage"] {
                    if let Some(v) = current.get(key) {
                        snippet[key] = v.clone();
                    }
                }
            }
        }
        if !update || !name.trim().is_empty() {
            title(&name, video)?;
            snippet["title"] = json!(name);
        }
        if !update || !description.is_empty() || clear {
            snippet["description"] = json!(description);
        }
        if let Some(category) = category {
            snippet["categoryId"] = json!(category);
        }
        if !snippet["title"].is_string() || (video && !snippet["categoryId"].is_string()) {
            return Err(
                "Missing title or category in current YouTube metadata; update cancelled".into(),
            );
        }
        body["snippet"] = snippet;
    }
    if visibility != "keep" {
        let mut status = json!({"privacyStatus":visibility});
        if let Some(item) = existing {
            let current = item["status"]
                .as_object()
                .ok_or("Missing current YouTube visibility; update cancelled")?;
            if video {
                if current.contains_key("publishAt") {
                    return Err(
                        "Change scheduled publication in YouTube Studio before updating visibility"
                            .into(),
                    );
                }
                for key in [
                    "embeddable",
                    "license",
                    "publicStatsViewable",
                    "selfDeclaredMadeForKids",
                    "containsSyntheticMedia",
                ] {
                    if let Some(v) = current.get(key) {
                        status[key] = v.clone();
                    }
                }
            } else if let Some(v) = current.get("podcastStatus") {
                status["podcastStatus"] = v.clone();
            }
        }
        body["status"] = status;
    }
    Ok((body, part))
}

fn receipt(result: Result<Value, String>) -> Result<Value, String> {
    let item = result.map_err(uncertain)?;
    resource_id(&item).map_err(uncertain)?;
    Ok(item)
}

fn uncertain(message: String) -> String {
    format!("{message}. Check YouTube before repeating this action; the change may have succeeded.")
}

pub fn run(op: &str, input: &Input, fetch: &mut Fetch) -> Result<Value, String> {
    match op {
        "createPlaylist" => {
            let (body, part) = metadata(input, false, None)?;
            receipt(send(
                "POST",
                endpoint("playlists", part),
                Some(&body),
                fetch,
            ))
        }
        "updateVideo" | "updatePlaylist" => {
            let video = op == "updateVideo";
            let (resource, key) = if video {
                ("videos", "videoId")
            } else {
                ("playlists", "playlistId")
            };
            let id = input.id(key)?;
            let current = read::one_by_id(resource, "snippet,status", &id, fetch)?;
            let (body, part) = metadata(input, video, Some(&current))?;
            let result = receipt(send("PUT", endpoint(resource, part), Some(&body), fetch))?;
            if result["id"] != id {
                return Err(uncertain("YouTube returned a different resource ID".into()));
            }
            Ok(result)
        }
        "addPlaylistItem" => {
            let mut snippet = json!({"playlistId":input.id("playlistId")?,
                "resourceId":{"kind":"youtube#video","videoId":input.id("videoId")?}});
            let position = input.text("position")?;
            if !position.trim().is_empty() {
                snippet["position"] = json!(
                    position
                        .trim()
                        .parse::<u32>()
                        .map_err(|_| "Enter a zero-based playlist position or leave it blank")?
                );
            }
            receipt(send(
                "POST",
                endpoint("playlistItems", "snippet"),
                Some(&json!({"snippet":snippet})),
                fetch,
            ))
        }
        "deleteVideo" | "deletePlaylist" | "deletePlaylistItem" => {
            if !input.flag("confirmDelete", false)? {
                return Err("Confirm deletion for the selected YouTube operation".into());
            }
            let (resource, id) = match op {
                "deleteVideo" => ("videos", input.id("videoId")?),
                "deletePlaylist" => ("playlists", input.id("playlistId")?),
                _ => (
                    "playlistItems",
                    match input.choice("itemBy", "video")? {
                        "id" => input.id("playlistItemId")?,
                        _ => identifier(
                            "playlistItemId",
                            resource_id(&read::playlist_item(input, fetch)?)?,
                        )?,
                    },
                ),
            };
            let mut url = endpoint(resource, "");
            url.query_pairs_mut().append_pair("id", &id);
            send("DELETE", url, None, fetch).map_err(uncertain)?;
            Ok(json!({"id":id,"deleted":true}))
        }
        "rateVideo" => {
            let id = input.id("videoId")?;
            let rating = input.choice("rating", "")?;
            if !matches!(rating, "like" | "dislike" | "none") {
                return Err("Choose Like, Dislike or Remove rating".into());
            }
            let mut url = endpoint("videos/rate", "");
            url.query_pairs_mut()
                .append_pair("id", &id)
                .append_pair("rating", rating);
            send("POST", url, None, fetch).map_err(uncertain)?;
            Ok(json!({"id":id,"rating":rating}))
        }
        _ => Err("Select a YouTube management operation".into()),
    }
}

pub fn upload(
    input: &Input,
    send_file: impl FnOnce(&host::HttpRequest, &str, &str) -> Result<host::HttpResponse, String>,
) -> Result<Value, String> {
    let binary = input.text("binaryId")?;
    if binary.trim().is_empty() {
        return Err("Supply the binary ID from this input item".into());
    }
    let media = input.text("mediaType")?;
    let media = media.trim();
    if !media.strip_prefix("video/").is_some_and(|s| {
        !s.is_empty()
            && s.len() <= 100
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
    }) {
        return Err("Enter a video media type such as video/mp4".into());
    }
    let (body, part) = metadata(input, true, None)?;
    let mut url = Url::parse(ORIGIN).unwrap();
    url.set_path("/upload/youtube/v3/videos");
    url.query_pairs_mut()
        .append_pair("uploadType", "multipart")
        .append_pair("part", part)
        .append_pair(
            "notifySubscribers",
            if input.flag("notifySubscribers", false)? {
                "true"
            } else {
                "false"
            },
        );
    let request = host::HttpRequest {
        method: "POST".into(),
        url: url.into(),
        headers: vec![],
        body: None,
        timeout_ms: 120_000,
        max_response_bytes: 65_536,
    };
    let metadata = json!({"mediaType":media,"metadata":body}).to_string();
    receipt(send_file(&request, binary.trim(), &metadata).and_then(response))
}
