//! 空欄の Quick Launch に出す区分見出し付き一覧 (FR-9.1.1)。

use super::rank::search_entries_cached;
use super::{Entry, Index};
use crate::config::ListSection;

impl Index {
    /// 絞り込みなし (空クエリ) のときに、Spotlight 風の区分見出し付き一覧を返す。
    /// 区分と順序は設定 (`list_sections`、FR-9.1.1) に従う。区分ごとに上位
    /// `SECTION_LIMIT` 件だけを載せ、一覧が縦に伸びすぎないようにする。
    /// 空の区分は含めない。
    pub fn sections(&self) -> Vec<(&'static str, Vec<&Entry>)> {
        const SECTION_LIMIT: usize = 6;
        self.list_sections
            .iter()
            .filter_map(|section| {
                let (label, top) = match section {
                    ListSection::Recent => ("Recent", self.recent_entries(SECTION_LIMIT)),
                    ListSection::Unknown => return None,
                    _ => {
                        let (label, source, lower) = match section {
                            ListSection::Folders => ("Folders", &self.entries, &self.entries_lower),
                            ListSection::OpenWindows => {
                                ("Open Windows", &self.windows, &self.windows_lower)
                            }
                            ListSection::Bookmarks => {
                                ("Bookmarks", &self.bookmarks, &self.bookmarks_lower)
                            }
                            ListSection::History => ("History", &self.history, &self.history_lower),
                            _ => ("Apps", &self.apps, &self.apps_lower),
                        };
                        let top = search_entries_cached(
                            source,
                            lower,
                            "",
                            self.search_paths,
                            &self.ranking,
                        )
                        .into_iter()
                        .take(SECTION_LIMIT)
                        .collect::<Vec<_>>();
                        (label, top)
                    }
                };
                (!top.is_empty()).then_some((label, top))
            })
            .collect()
    }

    /// Quick Launch で最後に選んだのが新しい順の候補 (Recent 区分)。
    /// 使用履歴 (`history.json`) にある候補だけを、由来を問わず集める。
    /// ブラウザタブは履歴に記録しないため対象外。Windows 設定は有効時のみ
    /// 静的テーブルから加える。
    fn recent_entries(&self, limit: usize) -> Vec<&Entry> {
        let settings = self
            .windows_settings
            .then(super::windows_setting_entries)
            .map(|(entries, _, name_keys)| (entries, name_keys));
        let sources = [
            (self.entries.as_slice(), self.entries_lower.as_slice()),
            (
                self.terminal_folders.as_slice(),
                self.terminal_folders_lower.as_slice(),
            ),
            (
                self.editor_folders.as_slice(),
                self.editor_folders_lower.as_slice(),
            ),
            (self.bookmarks.as_slice(), self.bookmarks_lower.as_slice()),
            (self.history.as_slice(), self.history_lower.as_slice()),
            (self.apps.as_slice(), self.apps_lower.as_slice()),
        ];
        let mut recent = sources
            .into_iter()
            .chain(settings)
            .flat_map(|(source, lower)| source.iter().zip(lower))
            .filter_map(|(entry, lower)| {
                let (count, last_used) = self.ranking.rank_lower(entry, &lower.path);
                (count != u64::MAX).then_some((last_used, entry))
            })
            .collect::<Vec<_>>();
        recent.sort_by_key(|(last_used, _)| *last_used);
        let mut seen = std::collections::HashSet::new();
        recent
            .into_iter()
            .filter(|(_, entry)| {
                // 履歴と同じキー (種別付き、URL は大小文字を保持) で重複を除く
                crate::quick_launch_history::key_for(entry).is_some_and(|key| seen.insert(key))
            })
            .map(|(_, entry)| entry)
            .take(limit)
            .collect()
    }
}
