use super::super::*;
use super::fixture::index;
use crate::config::ListSection;

fn labels(index: &Index) -> Vec<&'static str> {
    index.sections().iter().map(|(label, _)| *label).collect()
}

/// 設定の並びがそのまま表示順になり、含まれない区分は出さない。
#[test]
fn sections_follow_the_configured_order_and_hide_omitted_ones() {
    let mut index = index();
    index.list_sections = vec![ListSection::Apps, ListSection::Folders];
    assert_eq!(labels(&index), ["Apps", "Folders"]);
}

/// Recent は Quick Launch で選んだ候補だけを、最後に選んだのが新しい順に出す。
#[test]
fn recent_lists_selected_entries_newest_first() {
    let mut index = index();
    let older = index.entries[0].clone();
    let newer = index.apps[0].clone();
    index.ranking = index
        .ranking
        .clone()
        .with_selection(&older, 9, 100)
        .with_selection(&newer, 1, 200);
    let sections = index.sections();
    let (label, recent) = &sections[0];
    assert_eq!(*label, "Recent");
    assert_eq!(
        recent.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        [newer.name.as_str(), older.name.as_str()]
    );
}

/// 履歴が無ければ Recent 区分は出さない。
#[test]
fn recent_is_skipped_without_history() {
    assert!(!labels(&index()).contains(&"Recent"));
}
