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
