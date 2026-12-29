use super::*;

// Keep the runtime allow-list and the two resource menus together.
type Action = (&'static str, &'static str, &'static str);
const READS: &[Action] = &[
    ("video", "listLiked", "List liked videos"),
    ("video", "getVideo", "Get a video"),
    ("video", "listVideos", "Get many videos"),
    ("playlist", "getPlaylist", "Get a playlist"),
    ("playlist", "listPlaylists", "Get many playlists"),
    ("playlistItem", "getPlaylistItem", "Get a playlist item"),
    (
        "playlistItem",
        "listPlaylistItems",
        "Get many playlist items",
    ),
    (
        "videoCategory",
        "listVideoCategories",
        "Get many video categories",
    ),
    ("channel", "getChannel", "Get a channel"),
    ("channel", "listChannels", "Get many channels"),
];
const WRITES: &[Action] = &[
    ("video", "rateVideo", "Rate a video"),
    ("video", "updateVideo", "Update a video"),
    ("video", "deleteVideo", "Delete a video"),
    ("playlist", "createPlaylist", "Create a playlist"),
    ("playlist", "updatePlaylist", "Update a playlist"),
    ("playlist", "deletePlaylist", "Delete a playlist"),
    ("playlistItem", "addPlaylistItem", "Add a playlist item"),
    (
        "playlistItem",
        "deletePlaylistItem",
        "Delete a playlist item",
    ),
];
const PAGED: &[&str] = &[
    "listLiked",
    "listVideos",
    "listChannels",
    "listPlaylists",
    "listPlaylistItems",
];

pub fn operation(kind: &str, config: &Value) -> Result<&'static str, String> {
    if !config.is_object() {
        return Err("Expected YouTube settings".into());
    }
    let actions = match kind {
        READ => READS,
        MANAGE => WRITES,
        UPLOAD if config.get("operation").is_none_or(|v| v == "uploadVideo") => {
            return Ok("uploadVideo");
        }
        _ => return Err("Unknown YouTube operation".into()),
    };
    let resource = config.get("resource").unwrap_or(&Value::Null);
    actions
        .iter()
        .find(|(parent, op, _)| {
            (resource == *parent || (config.get("resource").is_none() && *parent == "video"))
                && (config["operation"] == *op
                    || (config.get("operation").is_none() && *op == "listLiked"))
        })
        .map(|(_, op, _)| *op)
        .ok_or_else(|| "Select an operation for this YouTube resource".into())
}

fn selectors(read: bool) -> Vec<Value> {
    let actions = if read { READS } else { WRITES };
    let resources = [
        ("video", "Video"),
        ("playlist", "Playlist"),
        ("playlistItem", "Playlist item"),
        ("videoCategory", "Video category"),
        ("channel", "Channel"),
    ];
    let mut op = json!({"name":"operation","label":"Operation","type":"select","dependsOn":"resource",
        "runtimeExpression":false,"required":true,"searchable":true,
        "options":actions.iter().map(|(r,k,label)|json!({"value":k,"label":label,"parents":[r]})).collect::<Vec<_>>()});
    if read {
        op["default"] = json!("listLiked");
        op["description"] =
            json!("Use YouTube · Manage for changes or YouTube · Upload a video for files.");
    } else {
        op["description"] = json!(
            "Requires Read, edit and upload access. Updates read current metadata first. Check YouTube before repeating a failed write."
        );
    }
    vec![
        json!({"name":"resource","label":"Resource","type":"select","default":"video","runtimeExpression":false,
        "options":resources.iter().filter(|(k,_)|actions.iter().any(|(r,_,_)|r==k))
        .map(|(k,label)|json!({"value":k,"label":label})).collect::<Vec<_>>()}),
        op,
    ]
}

fn search(kind: &str) -> Value {
    let id = format!("{kind}Id");
    json!({"path":"/youtube/v3/search","query":{
        "part":{"value":"snippet"},"type":{"value":kind},"maxResults":{"value":"25"},
        "fields":{"value":format!("nextPageToken,items(id({id}),snippet(title,channelTitle))")}},
        "search":"q","page":{"cursor":"pageToken","next":"/nextPageToken"},
        "items":"/items","label":["/snippet/title"],"detail":"/snippet/channelTitle","value":format!("/id/{id}")})
}

fn targets(read: bool) -> Vec<Value> {
    let item = if read {
        "getPlaylistItem"
    } else {
        "deletePlaylistItem"
    };
    let mut playlist = vec![item];
    let mut video = vec![item];
    if read {
        playlist.extend(["listPlaylistItems", "getPlaylist"]);
        video.push("getVideo");
    } else {
        playlist.extend(["addPlaylistItem", "updatePlaylist", "deletePlaylist"]);
        video.extend(["addPlaylistItem", "updateVideo", "deleteVideo", "rateVideo"]);
    }
    vec![
        json!({"name":"itemBy","label":"Find playlist item by","type":"select","runtimeExpression":false,"default":"video",
            "options":[{"value":"video","label":"Playlist and video"},{"value":"id","label":"Exact playlist item ID"}],
            "showIf":{"operation":[item]},"description":"If the same video occurs more than once, use its exact entry ID from Get many playlist items."}),
        json!({"name":"playlistId","label":"Playlist","type":"string","expression":true,"required":true,"default":"",
            "showIf":{"operation":playlist},"hideIf":{"operation":[item],"itemBy":["id"]},
            "description":"Search public titles or enter an ID. For private playlists, map the id from Get many playlists. Each search uses YouTube quota."}),
        json!({"name":"videoId","label":"Video","type":"string","expression":true,"required":true,"default":"",
            "showIf":{"operation":video},"hideIf":{"operation":[item],"itemBy":["id"]},
            "description":"Search public titles or enter the video ID after v= in a watch URL. Map a private upload’s id from My videos. Each search uses quota."}),
        json!({"name":"playlistItemId","label":"Playlist item ID","type":"string","expression":true,"required":true,"default":"",
            "placeholder":"{{ $json.id }}","showIf":{"operation":[item],"itemBy":["id"]},
            "description":"Use the entry’s id from Add a playlist item or Get many playlist items. The video has a separate ID under snippet.resourceId.videoId."}),
    ]
}

fn reads() -> Value {
    let mut fields = selectors(true);
    fields.extend(targets(true));
    fields.extend([
        json!({"name":"source","label":"Video source","type":"select","default":"popular","runtimeExpression":false,
            "showIf":{"operation":["listVideos"]},"options":[{"value":"popular","label":"Most popular"},{"value":"search","label":"Search public videos"},{"value":"mine","label":"My videos"}],
            "description":"My videos searches the connected channel’s uploads. Searches return IDs and snippets. Use Get a video for statistics and status."}),
        json!({"name":"query","label":"Search terms","type":"string","expression":true,"default":"",
            "showIf":{"operation":["listVideos","listChannels"]},"hideIf":{"operation":["listVideos"],"source":["popular"]},
            "description":"Optional keywords for YouTube search. Each page uses search quota."}),
        json!({"name":"channelId","label":"Channel","type":"string","expression":true,"default":"",
            "showIf":{"operation":["getChannel","listPlaylists","listVideos"]},"hideIf":{"operation":["listVideos"],"source":["popular","mine"]},
            "description":"Search by name, enter a channel ID, or leave blank for your account. In public video search, blank includes all channels."}),
        json!({"name":"regionCode","label":"Region code","type":"string","expression":true,"default":"US",
            "showIf":{"operation":["listVideos","listVideoCategories"]},"hideIf":{"operation":["listVideos"],"source":["search","mine"]},
            "description":"Two-letter country code such as US or DE. For uploads, use a category whose snippet.assignable is true."}),
        json!({"name":"pageSize","label":"Page size","type":"number","default":50,"runtimeExpression":false,
            "showIf":{"operation":PAGED},"description":"1–50 entries per request. Reduce this if a response exceeds 512 KiB."}),
        json!({"name":"maxPages","label":"Maximum pages","type":"number","default":1,"runtimeExpression":false,
            "showIf":{"operation":PAGED},"description":"1–10 pages per input. The node stops at the last page. Limit the total to 1,024 requests."}),
        json!({"name":"pageToken","label":"Starting page token","type":"string","expression":true,"default":"",
            "showIf":{"operation":PAGED},"description":"Leave blank to start. To continue, use nextPageToken from the same query. Stop at null."}),
        json!({"name":"splitLiked","label":"One item per video","type":"boolean","runtimeExpression":false,"default":true,
            "showIf":{"operation":["listLiked"]},"description":"Map each video with {{ $json.id }}. Turn off to receive one item with videos and nextPageToken, even when the list is empty."}),
        json!({"name":"splitItems","label":"One item per result","type":"boolean","runtimeExpression":false,"default":true,
            "showIf":{"operation":["listVideos","listChannels","listPlaylists","listPlaylistItems"]},
            "description":"Turn off to receive one object with items and nextPageToken, including when there are no results."})
    ]);
    json!({"fields":fields,"pagedReads":true,"lookups":{"playlistId":search("playlist"),"videoId":search("video"),"channelId":search("channel")}})
}

fn metadata(upload: bool) -> Vec<Value> {
    let mut fields = vec![
        json!({"name":"title","label":"Title","type":"string","default":"","expression":true,"required":upload,
            "description":"Required for new content. Leave blank on update to keep the current title. Up to 100 characters for videos, 150 for playlists."}),
        json!({"name":"description","label":"Description","type":"text","default":"","expression":true,
            "description":"Up to 5,000 bytes. Leave blank on update to keep the existing description."}),
    ];
    if !upload {
        fields.push(json!({"name":"clearDescription","label":"Clear description","type":"boolean","runtimeExpression":false,"default":false,
            "showIf":{"operation":["updateVideo","updatePlaylist"]},"description":"Remove the existing description. Leave the Description field empty."}));
        for field in &mut fields[..2] {
            field["showIf"] =
                json!({"operation":["createPlaylist","updatePlaylist","updateVideo"]});
        }
    }
    let categories = [
        ("1", "Film & Animation"),
        ("2", "Autos & Vehicles"),
        ("10", "Music"),
        ("15", "Pets & Animals"),
        ("17", "Sports"),
        ("19", "Travel & Events"),
        ("20", "Gaming"),
        ("22", "People & Blogs"),
        ("23", "Comedy"),
        ("24", "Entertainment"),
        ("25", "News & Politics"),
        ("26", "Howto & Style"),
        ("27", "Education"),
        ("28", "Science & Technology"),
        ("29", "Nonprofits & Activism"),
        ("custom", "Enter or map an ID"),
    ];
    let mut options = Vec::new();
    if !upload {
        options.push(json!({"value":"keep","label":"Keep current category"}));
    }
    options.extend(
        categories
            .iter()
            .map(|(k, label)| json!({"value":k,"label":label})),
    );
    let mut category = json!({"name":"category","label":"Video category","type":"select","runtimeExpression":false,
        "searchable":true,"options":options,"default":if upload {"22"} else {"keep"},
        "description":"Common categories vary by region. Get many video categories lists available IDs and whether each is assignable."});
    let mut custom = json!({"name":"categoryId","label":"Category ID","type":"string","default":"","required":true,"expression":true,
        "showIf":{"category":["custom"]},"description":"Enter or map the numeric id of an assignable category."});
    if !upload {
        category["showIf"] = json!({"operation":["updateVideo"]});
        custom["showIf"]["operation"] = json!(["updateVideo"]);
    }
    fields.extend([category, custom]);
    let mut visibility = json!({"name":"privacy","label":"Visibility","type":"select","default":"private","runtimeExpression":false,
        "options":[{"value":"private","label":"Private"},{"value":"unlisted","label":"Unlisted"},{"value":"public","label":"Public"}],
        "description":"Public content is visible to anyone. Unlisted content is accessible to anyone with its link."});
    if !upload {
        let mut change = visibility.clone();
        change["name"] = json!("newPrivacy");
        change["options"]
            .as_array_mut()
            .unwrap()
            .insert(0, json!({"value":"keep","label":"Keep current visibility"}));
        change["default"] = json!("keep");
        change["showIf"] = json!({"operation":["updateVideo","updatePlaylist"]});
        fields.push(change);
        visibility["showIf"] = json!({"operation":["createPlaylist"]});
    }
    fields.push(visibility);
    fields
}

fn manage() -> Value {
    let mut fields = selectors(false);
    fields.extend(targets(false));
    fields.extend(metadata(false));
    fields.extend([
        json!({"name":"position","label":"Position","type":"string","default":"","expression":true,
            "showIf":{"operation":["addPlaylistItem"]},"description":"Blank appends to the end. Use 0 for first, 1 for second. A position requires manual playlist ordering."}),
        json!({"name":"rating","label":"Rating","type":"select","runtimeExpression":false,"required":true,
            "showIf":{"operation":["rateVideo"]},"options":[{"value":"like","label":"Like"},{"value":"dislike","label":"Dislike"},{"value":"none","label":"Remove rating"}],
            "description":"Changes the connected channel’s rating. Choose Remove rating to clear a like or dislike."}),
        json!({"name":"confirmDelete","label":"Confirm deletion","type":"boolean","widget":"checkbox","default":false,"runtimeExpression":false,
            "confirmationFor":"operation","showIf":{"operation":["deleteVideo","deletePlaylist","deletePlaylistItem"]},
            "description":"Applies to every input. Deleting a video is permanent. Deleting a playlist or an entry leaves the source videos intact."}),
    ]);
    json!({"fields":fields,"lookups":{"playlistId":search("playlist"),"videoId":search("video")}})
}

fn upload() -> Value {
    let mut fields = vec![
        json!({"name":"binaryId","label":"Binary object ID","type":"string","expression":true,"required":true,"default":"{{ $json.binary.id }}",
            "description":"Use this input’s binary.id from an earlier file step. Maximum 5,000,000 bytes per file and 16 files per run."}),
        json!({"name":"mediaType","label":"Video media type","type":"string","expression":true,"required":true,"default":"video/mp4",
            "description":"Match the actual file, for example video/mp4 or video/webm. The worker streams it without conversion."}),
    ];
    fields.extend(metadata(true));
    fields.push(json!({"name":"notifySubscribers","label":"Notify subscribers","type":"boolean","runtimeExpression":false,"default":false,
        "description":"Ask YouTube to notify subscribers when eligible. An unaudited Google project may be limited to private uploads."}));
    json!({"fields":fields})
}

pub fn descriptors() -> Vec<Descriptor> {
    use Capability::*;
    [
        (
            READ,
            "YouTube",
            "Read videos, playlists, playlist items, categories and channels.",
            vec![Batch, Http, Expressions],
            reads(),
        ),
        (
            MANAGE,
            "YouTube · Manage",
            "Edit videos and playlists, rate videos and manage playlist items.",
            vec![Http, Expressions],
            manage(),
        ),
        (
            UPLOAD,
            "YouTube · Upload a video",
            "Send a workflow file to YouTube. Uploads start private by default.",
            vec![BinaryUpload, Expressions],
            upload(),
        ),
    ]
    .into_iter()
    .map(|(kind, label, help, requires, schema)| Descriptor {
        kind: kind.into(),
        display_name: label.into(),
        description: help.into(),
        category: "Integrations".into(),
        icon: "plugin:youtube".into(),
        inputs: vec!["main".into()],
        outputs: vec!["main".into()],
        dynamic_outputs: false,
        automatic_retry: kind == READ,
        requires,
        config_schema: schema.to_string(),
    })
    .collect()
}
