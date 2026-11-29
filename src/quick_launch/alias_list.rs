//! `al ` で出す別名の一覧 (FR-9.30.1)。

use super::{Action, Entry, Index};

/// 別名の一覧の 1 件。表示用の行と、別名を付けた候補そのものを対で持つ。
///
/// 表示用の行は breadcrumb に別名を足しているので、そのまま `F2` の対象にすると
/// 足した文字列が `aliases.json` に保存される。編集には `target` を使う。
pub(crate) struct AliasRow {
    pub(crate) display: Entry,
    pub(crate) target: Entry,
}

impl Index {
    /// 別名を付けた候補を別名順に返す。`filter` の全語が別名か名前に含まれるものに絞る。
    /// 閉じたウィンドウ・タブは出さない (呼び出し側が先に `prune_live_aliases` する)。
    pub(crate) fn alias_rows(&self, filter: &str) -> Vec<AliasRow> {
        let mut targets: Vec<(Vec<String>, Entry)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for record in self.aliases.records() {
            if !seen.insert(record.key.as_str()) {
                continue;
            }
            let Some(target) = self.resolve_alias(record) else {
                continue;
            };
            let names = self
                .aliases
                .records()
                .iter()
                .filter(|other| other.key == record.key)
                .map(|other| other.alias.clone())
                .collect();
            targets.push((names, target));
        }
        for (key, names) in self.aliases.live.iter() {
            let Some(mut target) = self.live_alias_entry(key).cloned() else {
                continue;
            };
            if let Action::FocusBrowserTab(tab) = &mut target.action {
                tab.focus_only = true;
            }
            targets.push((names.to_vec(), target));
        }
        let terms: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
        targets.retain(|(names, target)| {
            let name = target.name.to_lowercase();
            terms
                .iter()
                .all(|term| name.contains(term) || names.iter().any(|alias| alias.contains(term)))
        });
        targets.sort_by(|a, b| a.0.cmp(&b.0));
        targets
            .into_iter()
            .map(|(names, target)| {
                let mut display = target.clone();
                let label = format!("Alias: {}", names.join(", "));
                display.breadcrumb = if target.breadcrumb.is_empty() {
                    label
                } else {
                    format!("{label} \u{2014} {}", target.breadcrumb)
                };
                // Azure の詳細行は breadcrumb を使わないので、別名が見える通常の描画にする
                display.azure = None;
                AliasRow { display, target }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::OpenMode;

    fn folder(name: &str, path: &str) -> Entry {
        Entry {
            name: name.into(),
            breadcrumb: "Dev".into(),
            path: path.into(),
            action: Action::OpenFolder(OpenMode::Reuse),
            branch: None,
            azure: None,
        }
    }

    #[test]
    fn lists_one_row_per_target_and_keeps_the_target_unchanged() {
        let mut index = Index::default();
        index.aliases.set(
            &folder("waypoint", r"E:\waypoint"),
            vec!["wp".into(), "way".into()],
        );
        index
            .aliases
            .set(&folder("notes", r"E:\notes"), vec!["nt".into()]);

        let rows = index.alias_rows("");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].display.breadcrumb, "Alias: nt \u{2014} Dev");
        assert_eq!(rows[1].display.breadcrumb, "Alias: wp, way \u{2014} Dev");
        assert_eq!(rows[1].target.breadcrumb, "Dev");
    }

    #[test]
    fn filters_by_alias_or_name() {
        let mut index = Index::default();
        index
            .aliases
            .set(&folder("waypoint", r"E:\waypoint"), vec!["wp".into()]);
        index
            .aliases
            .set(&folder("notes", r"E:\notes"), vec!["nt".into()]);

        let names = |filter: &str| -> Vec<String> {
            index
                .alias_rows(filter)
                .into_iter()
                .map(|row| row.target.name)
                .collect()
        };
        assert_eq!(names("WP"), ["waypoint"]);
        assert_eq!(names("note"), ["notes"]);
        assert!(names("wp note").is_empty());
    }
}
