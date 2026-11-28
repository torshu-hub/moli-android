//! One HTTPS exchange with Hyundai's servers, with the answer's headers
//! (the login reads a redirect's `location` and keeps cookies).

use std::time::Duration;

use anyhow::{Context as _, bail};
use http::{HeaderMap, Method, Request, StatusCode};
use http_body_util::Full;
use moli_net::Body as Bytes;
use serde_json::Value as Json;

const MAX_BODY: usize = 4 * 1024 * 1024;

/// The answer to one request.
#[derive(Debug)]
pub(crate) struct Answer {
    pub(crate) status: StatusCode,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Bytes,
}

impl Answer {
    pub(crate) fn json(&self) -> Json {
        serde_json::from_slice(&self.body).unwrap_or(Json::Null)
    }

    /// The start of the body, for a log line.
    pub(crate) fn excerpt(&self) -> String {
        String::from_utf8_lossy(&self.body[..self.body.len().min(200)]).into_owned()
    }

    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

/// Where an absolute `https://host[:port]/path?query` points.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) path: String,
}

pub(crate) fn target(url: &str) -> anyhow::Result<Target> {
    let rest = url
        .strip_prefix("https://")
        .with_context(|| format!("not an https address: {url}"))?;
    let (authority, path) = rest.find('/').map_or((rest, "/"), |i| rest.split_at(i));
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().context("bad port")?),
        None => (authority, 443),
    };
    if host.is_empty() {
        bail!("no host in {url}");
    }
    Ok(Target {
        host: host.to_owned(),
        port,
        path: path.to_owned(),
    })
}

/// A body and its type.
pub(crate) enum Payload {
    None,
    Json(String),
    Form(String),
}

pub(crate) async fn send(
    method: Method,
    url: &str,
    headers: &[(&str, String)],
    payload: Payload,
    limit: Duration,
) -> anyhow::Result<Answer> {
    let Target { host, port, path } = target(url)?;
    let mut builder = Request::builder().method(method).uri(path);
    let named = |name: &str| headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name));
    if !named("host") {
        let host_header = if port == 443 {
            host.clone()
        } else {
            format!("{host}:{port}")
        };
        builder = builder.header("host", host_header);
    }
    for (name, value) in headers {
        builder = builder.header(*name, value.as_str());
    }
    let (kind, raw) = match payload {
        Payload::None => (None, Vec::new()),
        Payload::Json(text) => (Some("application/json"), text.into_bytes()),
        Payload::Form(text) => (Some("application/x-www-form-urlencoded"), text.into_bytes()),
    };
    if let Some(kind) = kind
        && !named("content-type")
    {
        builder = builder.header("content-type", kind);
    }
    builder = builder.header("content-length", raw.len().to_string());
    let request = builder.body(Full::new(Bytes::from(raw)))?;
    let (status, headers, body) =
        moli_net::web_with_headers(&host, port, true, request, limit, MAX_BODY).await?;
    Ok(Answer {
        status,
        headers,
        body,
    })
}

/// `application/x-www-form-urlencoded` (and query strings).
pub(crate) fn form_encode(pairs: &[(&str, &str)]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        out.push_str(k);
        out.push('=');
        for b in v.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                out.push(char::from(b));
            } else {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

/// The value of `name` in a URL's query, decoded.
pub(crate) fn query_value(url: &str, name: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    let query = query.split('#').next().unwrap_or(query);
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (k == name).then(|| percent_decode(v))
    })
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                if let Some(b) = std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
                {
                    out.push(b);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The cookies one host set, sent back to it (the login's web pages).
#[derive(Debug, Default)]
pub(crate) struct Jar(Vec<(String, String)>);

impl Jar {
    pub(crate) fn take(&mut self, headers: &HeaderMap) {
        for value in headers.get_all("set-cookie") {
            let Ok(text) = value.to_str() else { continue };
            let pair = text.split(';').next().unwrap_or("");
            let Some((name, value)) = pair.split_once('=') else {
                continue;
            };
            let name = name.trim().to_owned();
            self.0.retain(|(n, _)| *n != name);
            self.0.push((name, value.trim().to_owned()));
        }
    }

    pub(crate) fn header(&self) -> Option<String> {
        (!self.0.is_empty()).then(|| {
            self.0
                .iter()
                .map(|(n, v)| format!("{n}={v}"))
                .collect::<Vec<_>>()
                .join("; ")
        })
    }
}
