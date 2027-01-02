//! Azure DevOps REST API への HTTP リクエスト基盤 (リトライ・認証)。

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::header::HeaderMap;
use serde_json::Value;

pub(crate) const API_VERSION: &str = "7.1";
const REQUEST_RETRIES: usize = 2;
const RETRY_DELAY: Duration = Duration::from_millis(350);
/// `Retry-After` が極端に大きい場合に同期スレッドを長時間止めない上限。
const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);
const CONTINUATION_TOKEN_HEADER: &str = "x-ms-continuationtoken";
/// Azure DevOps の API 応答として十分な余裕を持たせつつ、壊れた中継や
/// 想定外の応答で常駐プロセスのメモリを使い切らないための上限。
const MAX_RESPONSE_BYTES: usize = 10 * 1024 * 1024;
static NEXT_REQUEST_AT: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

pub(crate) fn get_json(
    client: &reqwest::blocking::Client,
    url: &str,
    pat: &str,
) -> Result<Value, String> {
    get_json_with_continuation(client, url, pat).map(|(value, _)| value)
}

pub(crate) fn get_json_with_continuation(
    client: &reqwest::blocking::Client,
    url: &str,
    pat: &str,
) -> Result<(Value, Option<String>), String> {
    request_json(client, url, pat, None)
}

pub(crate) fn post_json(
    client: &reqwest::blocking::Client,
    url: &str,
    pat: &str,
    body: &Value,
) -> Result<Value, String> {
    request_json(client, url, pat, Some(body)).map(|(value, _)| value)
}

fn request_json(
    client: &reqwest::blocking::Client,
    url: &str,
    pat: &str,
    body: Option<&Value>,
) -> Result<(Value, Option<String>), String> {
    let key = backoff_key(url);
    let auth_header = authorization(pat);
    let is_bearer = pat.starts_with(super::super::credential::BEARER_PREFIX);
    let mut last_error = None;
    for attempt in 0..=REQUEST_RETRIES {
        wait_for_request_slot(&key);
        let builder = match body {
            Some(payload) => client.post(url).json(payload),
            None => client.get(url),
        };
        match builder.header("Authorization", &auth_header).send() {
            Ok(response) if response.status().is_success() => {
                let status = response.status();
                if status == reqwest::StatusCode::NON_AUTHORITATIVE_INFORMATION {
                    if is_bearer {
                        super::super::azure_cli::invalidate_token(pat);
                    }
                    return Err(
                        "Azure DevOps authentication failed (HTTP 203 Non-Authoritative Information). Check your PAT or Azure CLI sign-in."
                            .to_string(),
                    );
                }
                if let Some(content_type) = non_json_content_type(response.headers()) {
                    if is_bearer {
                        super::super::azure_cli::invalidate_token(pat);
                    }
                    return Err(format!(
                        "Azure DevOps authentication failed or returned non-JSON content ({content_type}). Check your PAT or Azure CLI sign-in."
                    ));
                }
                let retry_after = retry_after_delay(response.headers());
                let continuation = continuation_token(response.headers());
                let value = response_json(response)?;
                if let Some(delay) = retry_after {
                    defer_next_request(&key, delay);
                }
                return Ok((value, continuation));
            }
            Ok(response) => {
                let status = response.status();
                if is_bearer && status == reqwest::StatusCode::UNAUTHORIZED {
                    super::super::azure_cli::invalidate_token(pat);
                }
                let delay = response_retry_delay(response.headers(), attempt);
                last_error = Some(format_http_status_error(status));
                if !retryable_status(status.as_u16()) || attempt == REQUEST_RETRIES {
                    break;
                }
                defer_next_request(&key, delay);
            }
            Err(error) => {
                last_error = Some(format_network_error(&error));
                if attempt == REQUEST_RETRIES {
                    break;
                }
                thread::sleep(RETRY_DELAY * (attempt as u32 + 1));
            }
        }
    }
    Err(last_error.unwrap_or_else(|| "Azure DevOps request failed.".to_string()))
}

fn continuation_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(CONTINUATION_TOKEN_HEADER)?
        .to_str()
        .ok()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn non_json_content_type(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(reqwest::header::CONTENT_TYPE)?.to_str().ok()?;
    let media_type = raw.split(';').next().unwrap_or(raw).trim().to_lowercase();
    if media_type == "application/json"
        || media_type == "text/json"
        || media_type.ends_with("+json")
    {
        None
    } else {
        Some(raw.trim().to_string())
    }
}

/// 1 組織の `Retry-After` が別組織を止めないよう、ホストと組織単位でキーを作る。
fn backoff_key(url: &str) -> String {
    let without_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let (host, path) = without_scheme
        .split_once('/')
        .unwrap_or((without_scheme, ""));
    let host = host.to_ascii_lowercase();
    if (host == "dev.azure.com" || host.ends_with(".dev.azure.com"))
        && let Some(org) = path.split('/').find(|segment| !segment.is_empty())
    {
        return format!("{host}/{}", org.to_ascii_lowercase());
    }
    host
}

fn retry_after_delay(headers: &HeaderMap) -> Option<Duration> {
    headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(|seconds| Duration::from_secs(seconds).min(MAX_RETRY_AFTER))
}

fn response_retry_delay(headers: &HeaderMap, attempt: usize) -> Duration {
    retry_after_delay(headers).unwrap_or(RETRY_DELAY * (attempt as u32 + 1))
}

fn defer_next_request(key: &str, delay: Duration) {
    let now = Instant::now();
    let next = now + delay;
    let mut slots = NEXT_REQUEST_AT
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    slots.retain(|_, deadline| *deadline > now);
    match slots.get_mut(key) {
        Some(current) if *current < next => *current = next,
        Some(_) => {}
        None => {
            slots.insert(key.to_string(), next);
        }
    }
}

fn wait_for_request_slot(key: &str) {
    loop {
        let delay = {
            let mut slots = NEXT_REQUEST_AT
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let now = Instant::now();
            match slots.get(key).copied() {
                Some(next) if next > now => Some(next.duration_since(now)),
                Some(_) => {
                    slots.remove(key);
                    None
                }
                None => None,
            }
        };
        let Some(delay) = delay else {
            return;
        };
        thread::sleep(delay);
    }
}

pub(crate) fn retryable_status(status: u16) -> bool {
    status == 429 || (500..600).contains(&status)
}

pub(crate) fn http_client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(35))
        // PAT 付き要求を別 URL へ自動追従させない。Azure DevOps REST API は
        // 通常の取得でリダイレクトを必要としない。
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| format!("Could not initialize Azure DevOps client: {error}"))
}

/// 応答ボディを上限付きで読み、JSON として解釈する。
fn response_json(response: reqwest::blocking::Response) -> Result<Value, String> {
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err("Azure DevOps response exceeded the size limit.".to_string());
    }

    let mut bytes = Vec::new();
    response
        .take((MAX_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Failed to read Azure DevOps response: {error}"))?;
    parse_response_bytes(&bytes)
}

fn parse_response_bytes(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err("Azure DevOps response exceeded the size limit.".to_string());
    }
    serde_json::from_slice(bytes)
        .map_err(|error| format!("Azure DevOps response was invalid: {error}"))
}

fn format_http_status_error(status: reqwest::StatusCode) -> String {
    match status {
        reqwest::StatusCode::UNAUTHORIZED => {
            "Azure DevOps authentication failed (HTTP 401 Unauthorized). Your PAT may be expired or revoked, or run `az login`."
                .to_string()
        }
        reqwest::StatusCode::FORBIDDEN => {
            "Azure DevOps permission denied (HTTP 403 Forbidden). Check your PAT scopes or project access."
                .to_string()
        }
        reqwest::StatusCode::NOT_FOUND => {
            "Azure DevOps resource not found (HTTP 404 Not Found). Check the organization and project names."
                .to_string()
        }
        reqwest::StatusCode::TOO_MANY_REQUESTS => {
            "Azure DevOps rate limit exceeded (HTTP 429 Too Many Requests). Try again shortly."
                .to_string()
        }
        _ => format!("Azure DevOps request returned HTTP {status}"),
    }
}

fn format_network_error(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        format!("Azure DevOps request timed out: {error}")
    } else if error.is_connect() {
        format!("Could not connect to Azure DevOps: {error}")
    } else {
        format!("Azure DevOps request failed: {error}")
    }
}

fn authorization(pat: &str) -> String {
    if pat.starts_with(super::super::credential::BEARER_PREFIX) {
        return pat.to_string();
    }
    format!("Basic {}", STANDARD.encode(format!(":{pat}")))
}

#[cfg(test)]
#[path = "http_test.rs"]
mod tests;
