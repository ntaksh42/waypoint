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
    fn recent_entries(&self, limit: usize) -> Vec<&Entry> {
        let mut recent = [
            (&self.entries, &self.entries_lower),
            (&self.tabs, &self.tabs_lower),
            (&self.bookmarks, &self.bookmarks_lower),
            (&self.history, &self.history_lower),
            (&self.apps, &self.apps_lower),
        ]
        .into_iter()
        .flat_map(|(source, lower)| source.iter().zip(lower))
        .filter_map(|(entry, lower)| {
            let (count, last_used) = self.ranking.rank_lower(entry, &lower.path);
            (count != u64::MAX).then_some((last_used, entry))
        })
        .collect::<Vec<_>>();
        // 同じ候補が複数の由来 (登録項目と Recent Folders など) に居ることがある
        recent.sort_by_key(|(last_used, _)| *last_used);
        let mut seen = std::collections::HashSet::new();
        recent
            .into_iter()
            .filter(|(_, entry)| seen.insert((entry.path.to_lowercase(), entry.name.as_str())))
            .map(|(_, entry)| entry)
            .take(limit)
            .collect()
    }
}
