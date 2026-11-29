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
