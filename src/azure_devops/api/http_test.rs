//! `api/http.rs` のテスト。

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
fn format_http_status_error_explains_common_statuses_and_keeps_http_404() {
    let e401 = format_http_status_error(reqwest::StatusCode::UNAUTHORIZED);
    assert!(e401.contains("HTTP 401") && e401.to_ascii_lowercase().contains("pat"));

    let e403 = format_http_status_error(reqwest::StatusCode::FORBIDDEN);
    assert!(e403.contains("HTTP 403") && e403.to_ascii_lowercase().contains("permission"));

    let e404 = format_http_status_error(reqwest::StatusCode::NOT_FOUND);
    assert!(e404.contains("HTTP 404") && e404.to_ascii_lowercase().contains("not found"));

    let e429 = format_http_status_error(reqwest::StatusCode::TOO_MANY_REQUESTS);
    assert!(e429.contains("HTTP 429") && e429.to_ascii_lowercase().contains("rate limit"));

    let e500 = format_http_status_error(reqwest::StatusCode::INTERNAL_SERVER_ERROR);
    assert!(e500.contains("HTTP 500"));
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
