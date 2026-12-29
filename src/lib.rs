use serde_json::{Value, json};
use url::Url;
use wormation_plugin_sdk::guest_v3::{self as api, *};

mod form;
mod read;
#[cfg(test)]
mod tests;
mod write;

const READ: &str = "youtube.liked";
const MANAGE: &str = "youtube.manage";
const UPLOAD: &str = "youtube.upload";
const ORIGIN: &str = "https://youtube.googleapis.com";
const REPLY: u32 = 512 * 1024;
type Fetch<'a> = dyn FnMut(&host::HttpRequest) -> Result<host::HttpResponse, String> + 'a;

struct Input<'a> {
    config: &'a Value,
    render: &'a dyn Fn(&str) -> Result<String, String>,
}

impl Input<'_> {
    fn text(&self, key: &str) -> Result<String, String> {
        (self.render)(key)
    }

    fn id(&self, key: &str) -> Result<String, String> {
        identifier(key, &self.text(key)?)
    }

    fn flag(&self, key: &str, default: bool) -> Result<bool, String> {
        match self.config.get(key) {
            None => Ok(default),
            Some(Value::Bool(v)) => Ok(*v),
            _ => Err(format!("{key} must be a boolean")),
        }
    }

    fn choice<'a>(&'a self, key: &str, default: &'a str) -> Result<&'a str, String> {
        match self.config.get(key) {
            None => Ok(default),
            Some(Value::String(v)) => Ok(v),
            _ => Err(format!("Select a valid {key}")),
        }
    }
}

fn identifier(field: &str, value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 256
        || !value.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'_' | b'-')
                || (field == "playlistItemId" && matches!(b, b'.' | b'='))
        })
        || !value.bytes().any(|b| b.is_ascii_alphanumeric())
    {
        return Err(format!(
            "Enter a single valid YouTube {field} or map it from a previous step"
        ));
    }
    Ok(value.to_owned())
}

fn resource_id(item: &Value) -> Result<&str, String> {
    item["id"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256 && s.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or_else(|| "YouTube returned a missing or invalid ID".into())
}

// Only code selects paths. All user values go through the query encoder or JSON.
fn endpoint(resource: &str, part: &str) -> Url {
    let mut url = Url::parse(ORIGIN).unwrap();
    url.set_path(&format!("/youtube/v3/{resource}"));
    if !part.is_empty() {
        url.query_pairs_mut().append_pair("part", part);
    }
    url
}

fn response(reply: host::HttpResponse) -> Result<Value, String> {
    if (200..300).contains(&reply.status) {
        if reply.status == 204 && reply.body.is_empty() {
            return Ok(Value::Null);
        }
        return serde_json::from_slice(&reply.body)
            .map_err(|_| "YouTube response is not valid JSON".into());
    }
    let body: Value = serde_json::from_slice(&reply.body).unwrap_or_default();
    let reason = |choices: &[&str]| {
        body["error"]["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(body["error"]["details"].as_array().into_iter().flatten())
            .any(|e| e["reason"].as_str().is_some_and(|s| choices.contains(&s)))
    };
    Err(match reply.status {
        400 if reason(&["invalidPageToken"]) => "YouTube rejected the page token (HTTP 400); clear it or use the cursor from the same query".into(),
        400 => "YouTube rejected the request (HTTP 400); check IDs, page token, category and metadata".into(),
        401 => "YouTube rejected the OAuth grant (HTTP 401); reconnect the account".into(),
        403 if reason(&["quotaExceeded","dailyLimitExceeded","rateLimitExceeded","userRateLimitExceeded"]) =>
            "YouTube quota or rate limit reached (HTTP 403); check your Google Cloud project's quota before retrying".into(),
        403 if reason(&["accessNotConfigured","SERVICE_DISABLED"]) =>
            "YouTube Data API v3 is disabled (HTTP 403); enable it in the OAuth client's Google Cloud project".into(),
        403 => "YouTube denied access (HTTP 403); check channel ownership and the connection's access level".into(),
        404 => "YouTube resource not found (HTTP 404); check the ID and channel access".into(),
        412 => "YouTube metadata changed (HTTP 412); read the latest values before editing again".into(),
        429 => "YouTube rate limit reached (HTTP 429); wait before retrying".into(),
        n => {
            let status=http::StatusCode::from_u16(n).map_or_else(|_| n.to_string(), |s| s.to_string());
            format!("YouTube returned HTTP {status}; check service availability")
        }
    })
}

fn send(method: &str, url: Url, body: Option<&Value>, fetch: &mut Fetch) -> Result<Value, String> {
    let mut headers = vec![("accept".into(), "application/json".into())];
    if body.is_some() {
        headers.push((
            "content-type".into(),
            "application/json; charset=utf-8".into(),
        ));
    }
    let reply = fetch(&host::HttpRequest {
        url: url.into(),
        method: method.into(),
        headers,
        body: body.map(|v| v.to_string().into_bytes()),
        timeout_ms: 30_000,
        max_response_bytes: REPLY,
    })
    .map_err(|message| match message.as_str() {
        "plugin HTTP response exceeds requested limit" => {
            format!("YouTube response exceeds {REPLY} bytes; reduce the page size")
        }
        _ => message,
    })?;
    response(reply)
}

fn render(key: &str, source: &Source) -> Result<String, String> {
    let raw = host::render(key, source)
        .map_err(|_| format!("Could not evaluate {key}; check its mapping"))?;
    match serde_json::from_str::<Value>(&raw).map_err(|_| format!("Invalid value for {key}"))? {
        Value::String(s) => Ok(s),
        Value::Null => Ok(String::new()),
        Value::Number(n) => Ok(n.to_string()),
        _ => Err(format!("Enter or map a single value for {key}")),
    }
}

struct YouTube;
impl api::exports::wormation::node::node::Guest for YouTube {
    fn descriptors() -> Vec<Descriptor> {
        form::descriptors()
    }
    fn output_ports(_: String, _: String) -> Vec<String> {
        vec!["main".into()]
    }
    fn execute(kind: String, ctx: Context) -> Result<NodeResult, NodeError> {
        if ctx.resumed || ctx.batch.is_some() != (kind == READ) {
            return Err(NodeError::Config(
                "Expected a fresh YouTube invocation with the declared execution policy".into(),
            ));
        }
        let config: Value = serde_json::from_str(&ctx.config)
            .map_err(|_| NodeError::Config("Invalid YouTube configuration".into()))?;
        let op = form::operation(&kind, &config).map_err(NodeError::Config)?;
        let Some(port) = ctx.inputs.iter().find(|p| p.port == "main") else {
            return Ok(NodeResult::Output(vec![]));
        };
        let items: Vec<serde::de::IgnoredAny> = serde_json::from_str(&port.items)
            .map_err(|_| NodeError::Config("Invalid YouTube input".into()))?;
        let offset = if let Some(batch) = ctx.batch {
            let pages = read::pages(op, &config).map_err(NodeError::Config)?;
            if batch.total as usize > 1024 / pages {
                return Err(NodeError::Config("Reduce maximum pages or split the inputs to stay within 1,024 YouTube requests".into()));
            }
            batch.offset
        } else {
            let limit = write::input_limit(op, &config);
            if items.len() > limit {
                return Err(NodeError::Config(format!(
                    "Split this action into groups of at most {limit} inputs before writing to YouTube"
                )));
            }
            0
        };
        let mut rows = Vec::new();
        for index in 0..items.len() {
            let source = Source {
                port: "main".into(),
                index: offset + index as u32,
            };
            let input = Input {
                config: &config,
                render: &|key| render(key, &source),
            };
            let result = match kind.as_str() {
                READ => read::run(op, &input, &mut host::http_fetch),
                MANAGE => write::run(op, &input, &mut host::http_fetch).map(|v| vec![v]),
                UPLOAD => write::upload(&input, |request, id, metadata| {
                    host::upload(request, &source, id, metadata)
                })
                .map(|v| vec![v]),
                _ => return Err(NodeError::Config("Unknown YouTube node".into())),
            };
            match result {
                Ok(items) => rows.extend(items.into_iter().map(|item| {
                    Outcome::Item(OutputItem {
                        port: "main".into(),
                        item: item.to_string(),
                        origin: Some(source.clone()),
                    })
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
        Ok(NodeResult::Output(rows))
    }
}
api::export_v3!(YouTube with_types_in api);
