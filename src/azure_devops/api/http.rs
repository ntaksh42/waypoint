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
                last_error = Some(format!("Azure DevOps request returned HTTP {status}"));
                if !retryable_status(status.as_u16()) || attempt == REQUEST_RETRIES {
                    break;
                }
                defer_next_request(&key, delay);
            }
            Err(error) => {
                last_error = Some(format!("Azure DevOps request failed: {error}"));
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

fn authorization(pat: &str) -> String {
    if pat.starts_with(super::super::credential::BEARER_PREFIX) {
        return pat.to_string();
    }
    format!("Basic {}", STANDARD.encode(format!(":{pat}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::time::Instant;

    #[test]
    fn only_transient_http_statuses_are_retried() {
        assert!(retryable_status(429));
        assert!(retryable_status(503));
        assert!(!retryable_status(401));
        assert!(!retryable_status(404));
    }

    #[test]
    fn retry_after_header_overrides_the_local_backoff() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(reqwest::header::RETRY_AFTER, "3".parse().unwrap());
        assert_eq!(response_retry_delay(&headers, 0), Duration::from_secs(3));
    }

    #[test]
    fn retry_after_is_capped_at_max_retry_after() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(reqwest::header::RETRY_AFTER, "3600".parse().unwrap());
        assert_eq!(retry_after_delay(&headers), Some(MAX_RETRY_AFTER));
    }

    #[test]
    fn backoff_key_scopes_dev_azure_com_by_organization() {
        assert_eq!(
            backoff_key("https://dev.azure.com/OrgA/proj/_apis/git/pullrequests"),
            "dev.azure.com/orga"
        );
        assert_eq!(
            backoff_key("https://dev.azure.com/OrgB/proj/_apis/git/pullrequests"),
            "dev.azure.com/orgb"
        );
        assert_eq!(
            backoff_key("https://almsearch.dev.azure.com/OrgA/_apis/search/workitemsearchresults"),
            "almsearch.dev.azure.com/orga"
        );
        assert_eq!(backoff_key("http://127.0.0.1:8080/test"), "127.0.0.1:8080");
    }

    #[test]
    fn non_json_content_type_is_detected() {
        let mut headers = HeaderMap::new();
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            "text/html; charset=utf-8".parse().unwrap(),
        );
        assert!(non_json_content_type(&headers).is_some());

        headers.insert(
            reqwest::header::CONTENT_TYPE,
            "application/json; charset=utf-8".parse().unwrap(),
        );
        assert!(non_json_content_type(&headers).is_none());

        headers.insert(
            reqwest::header::CONTENT_TYPE,
            "application/problem+json".parse().unwrap(),
        );
        assert!(non_json_content_type(&headers).is_none());

        assert!(non_json_content_type(&HeaderMap::new()).is_none());
    }

    #[test]
    fn http_203_and_html_200_return_authentication_errors() {
        for raw_response in [
            "HTTP/1.1 203 Non-Authoritative Information\r\nContent-Type: text/html\r\nContent-Length: 13\r\nConnection: close\r\n\r\n<html></html>",
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: 13\r\nConnection: close\r\n\r\n<html></html>",
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let body = raw_response.to_string();
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                read_request_headers(&mut stream);
                stream.write_all(body.as_bytes()).unwrap();
            });

            let client = http_client().unwrap();
            let error = get_json(&client, &format!("http://{address}"), "pat").unwrap_err();
            server.join().unwrap();
            assert!(
                error.to_ascii_lowercase().contains("authentication"),
                "unexpected error: {error}"
            );
        }
    }

    #[test]
    fn retry_after_on_one_key_does_not_block_another_key() {
        let key_a = "test-org-a.invalid/a";
        let key_b = "test-org-b.invalid/b";
        defer_next_request(key_a, Duration::from_secs(5));
        let started = Instant::now();
        wait_for_request_slot(key_b);
        assert!(started.elapsed() < Duration::from_millis(200));
        NEXT_REQUEST_AT
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap()
            .remove(key_a);
    }

    #[test]
    fn missing_retry_after_uses_incremental_local_backoff() {
        assert_eq!(
            response_retry_delay(&reqwest::header::HeaderMap::new(), 1),
            Duration::from_millis(700)
        );
    }

    #[test]
    fn azure_cli_token_is_sent_as_bearer_and_pat_as_basic() {
        assert_eq!(authorization("Bearer abc"), "Bearer abc");
        assert_eq!(authorization("pat"), "Basic OnBhdA==");
    }

    #[test]
    fn oversized_response_body_is_rejected_before_json_parsing() {
        assert!(parse_response_bytes(&vec![b' '; MAX_RESPONSE_BYTES + 1]).is_err());
    }

    #[test]
    fn successful_retry_after_delays_next_request_not_current_result() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let started = Instant::now();
            let (mut first, _) = listener.accept().unwrap();
            read_request_headers(&mut first);
            first
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nRetry-After: 1\r\nConnection: close\r\n\r\n{}",
                )
                .unwrap();
            drop(first);

            let (mut second, _) = listener.accept().unwrap();
            let second_accepted_after = started.elapsed();
            read_request_headers(&mut second);
            second
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                .unwrap();
            second_accepted_after
        });

        let client = http_client().unwrap();
        let url = format!("http://{address}");
        let started = Instant::now();
        assert_eq!(
            get_json(&client, &url, "pat").unwrap(),
            serde_json::json!({})
        );
        let first_returned_after = started.elapsed();
        assert_eq!(
            get_json(&client, &url, "pat").unwrap(),
            serde_json::json!({})
        );
        let second_accepted_after = server.join().unwrap();

        assert!(
            first_returned_after < Duration::from_millis(500),
            "successful response was delayed for {first_returned_after:?}"
        );
        assert!(
            second_accepted_after >= Duration::from_millis(900),
            "next request was sent after only {second_accepted_after:?}"
        );
    }

    fn read_request_headers(stream: &mut std::net::TcpStream) {
        let mut request = Vec::new();
        let mut byte = [0_u8; 1];
        while !request.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
    }
}
