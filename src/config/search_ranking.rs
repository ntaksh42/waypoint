use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SearchRanking {
    BestMatchFirst,
    Custom,
    #[default]
    #[serde(other)]
    OpenTargetsFirst,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchSource {
    Windows,
    Tabs,
    Folders,
    Files,
    Bookmarks,
    Apps,
    Commands,
    WindowsSettings,
    AzureDevOps,
    #[serde(other)]
    Unknown,
}

impl SearchSource {
    pub(crate) const DEFAULT_ORDER: [Self; 9] = [
        Self::Windows,
        Self::Tabs,
        Self::Folders,
        Self::Files,
        Self::Bookmarks,
        Self::Apps,
        Self::Commands,
        Self::WindowsSettings,
        Self::AzureDevOps,
    ];
}

/// 空欄の Quick Launch 一覧に出す区分 (FR-9.1.1)。設定の並びがそのまま表示順で、
/// 含まれない区分は出さない。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ListSection {
    Recent,
    Folders,
    OpenWindows,
    Bookmarks,
    History,
    Apps,
    #[serde(other)]
    Unknown,
}

impl ListSection {
    pub(crate) const DEFAULT_ORDER: [Self; 6] = [
        Self::Recent,
        Self::Folders,
        Self::OpenWindows,
        Self::Bookmarks,
        Self::History,
        Self::Apps,
    ];
}

pub(crate) fn default_list_sections() -> Vec<ListSection> {
    ListSection::DEFAULT_ORDER.to_vec()
}
