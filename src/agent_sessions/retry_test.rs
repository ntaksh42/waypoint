use super::*;
use std::os::windows::fs::OpenOptionsExt;

#[test]
fn reading_the_end_of_a_growing_session_stays_within_the_chunk_limit() {
    use std::io::Write;

    let id = windows::core::GUID::new().unwrap().to_u128();
    let path = std::env::temp_dir().join(format!("waypoint-session-growing-{id:x}.jsonl"));
    std::fs::write(&path, vec![b'a'; (2 * CHUNK) as usize]).unwrap();
    let file = File::open(&path).unwrap();
    let original_len = file.metadata().unwrap().len();
    std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(&vec![b'b'; CHUNK as usize])
        .unwrap();

    let (head, tail) = read_file_ends(file, original_len).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(head.len(), CHUNK as usize);
    assert_eq!(tail.len(), CHUNK as usize);
    assert!(tail.bytes().all(|byte| byte == b'a'));
}

#[test]
fn a_temporarily_locked_session_is_read_again_without_a_timestamp_change() {
    let id = windows::core::GUID::new().unwrap().to_u128();
    let path = std::env::temp_dir().join(format!("waypoint-session-{id:x}.jsonl"));
    std::fs::write(&path, r#"{"cwd":"E:\\work","aiTitle":"Review"}"#).unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    let locked = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    let parse = |path: &Path| {
        let (head, tail) = read_ends(path)?;
        parse_claude(&head, &tail)
    };
    let mut first_scan = ParsedCache::new();
    let first = parse_cached(&path, modified, &ParsedCache::new(), &mut first_scan, parse);
    drop(locked);

    let after = std::fs::metadata(&path).unwrap().modified().unwrap();
    let retried = parse_cached(&path, after, &first_scan, &mut ParsedCache::new(), parse);
    std::fs::remove_file(path).unwrap();

    assert!(first.is_none());
    assert_eq!(after, modified);
    assert_eq!(
        retried.and_then(|parsed| parsed.title).as_deref(),
        Some("Review")
    );
}

#[test]
fn nested_json_fields_cannot_override_top_level_claude_fields() {
    let head = r#"{"type":"user","cwd":"E:\\real","sessionId":"x"}
{"type":"custom-title","customTitle":"Real Title","sessionId":"x"}"#;
    let tail = r#"{"type":"assistant","cwd":"E:\\real","message":{"content":[{"type":"tool_use","input":{"cwd":"E:\\nested","customTitle":"Fake","aiTitle":"Fake AI"}}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","input":{"cwd":"E:\\nested2","aiTitle":"Fake AI 2"}}]}}"#;
    let parsed = parse_claude(head, tail).unwrap();
    assert_eq!(parsed.cwd, r"E:\real");
    assert_eq!(parsed.title.as_deref(), Some("Real Title"));

    // 末尾が巨大な入れ子行の途中から始まっていても、先頭の完全な行を優先する。
    let truncated_tail = r#"put":{"cwd":"E:\\truncated-nested","aiTitle":"Fake"}}"#;
    let parsed = parse_claude(head, truncated_tail).unwrap();
    assert_eq!(parsed.cwd, r"E:\real");
    assert_eq!(parsed.title.as_deref(), Some("Real Title"));
}

#[test]
fn blank_custom_title_keeps_scanning_backward_for_earlier_valid_title() {
    let head = r#"{"type":"custom-title","customTitle":"Head Title"}"#;
    let tail = r#"{"type":"user","cwd":"E:\\work"}
{"type":"custom-title","customTitle":"Tail Valid"}
{"type":"custom-title","customTitle":"   "}
{"type":"ai-title","aiTitle":"AI Fallback"}"#;
    assert_eq!(
        parse_claude(head, tail).unwrap().title.as_deref(),
        Some("Tail Valid")
    );

    let blank_tail = r#"{"type":"user","cwd":"E:\\work"}
{"type":"custom-title","customTitle":"  "}
{"type":"ai-title","aiTitle":"AI Fallback"}"#;
    assert_eq!(
        parse_claude(head, blank_tail).unwrap().title.as_deref(),
        Some("Head Title")
    );
}
