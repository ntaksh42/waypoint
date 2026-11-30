//! スタートメニューのショートカット (`.lnk`) を列挙する (FR-9.14)。
//!
//! ファイルシステムの全件走査はしない。
//! ユーザー用・全ユーザー用の 2 つのスタートメニューフォルダだけを
//! 再帰的に見る (Windows のスタートメニュー自体がこの 2 箇所の合成)。
//!
//! `scan()` は `.lnk` の実体解決に COM (`IShellLinkW`) を使うため、
//! 呼び出し前に STA COM が初期化されている必要がある
//! (`main.rs` の `shell::ComGuard`) 。未初期化のまま呼ぶと
//! `CoCreateInstance` が静かに失敗し、全件が壊れたリンク扱いで
//! 除外される (実測で確認済み)。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    ShellLink,
};
use windows::core::{Interface, PCWSTR};

/// 起動可能な 1 アプリ (スタートメニューのショートカット 1 件)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    /// ショートカットのファイル名 (拡張子抜き)。
    pub name: String,
    /// ショートカット自体のパス。起動はこれを `ShellExecuteW` に渡す
    /// (リンク先の exe を直接叩くと、アプリが期待する作業ディレクトリや
    /// 引数を失うことがあるため)。
    pub shortcut_path: String,
}

/// 2 つのスタートメニューを合わせて列挙する。
/// アンインストール後も残った壊れたショートカットは除く。
pub fn scan() -> Vec<App> {
    scan_roots(&start_menu_roots(), target_exists)
}

fn scan_roots(roots: &[PathBuf], exists: impl Fn(&str) -> bool + Sync) -> Vec<App> {
    let mut apps = Vec::new();
    for root in roots {
        collect_shortcuts(root, &mut apps);
    }
    let mut apps = retain_existing(apps, exists);
    let mut seen = HashSet::new();
    // 同名の実行可能な候補では、先に列挙したユーザー用を優先する。
    apps.retain(|app| seen.insert(app.name.to_lowercase()));
    apps
}

/// 解決に使うスレッド数。`.lnk` の `IPersistFile::Load` が 1 件ずつ I/O を
/// 待つため、複数スレッドで重ねると待ちが隠れる。
const RESOLVE_WORKERS: usize = 4;

/// 実体のあるショートカットだけを、元の順序を保って残す。
///
/// `IShellLinkW` は STA 前提なので、各スレッドが自前で COM を初期化する。
fn retain_existing(apps: Vec<App>, exists: impl Fn(&str) -> bool + Sync) -> Vec<App> {
    let chunk = apps.len().div_ceil(RESOLVE_WORKERS).max(1);
    std::thread::scope(|scope| {
        let workers: Vec<_> = apps
            .chunks(chunk)
            .map(|part| {
                let exists = &exists;
                scope.spawn(move || {
                    let _com = crate::shell::ComGuard::new();
                    part.iter()
                        .filter(|app| exists(&app.shortcut_path))
                        .cloned()
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap_or_default())
            .collect()
    })
}

fn start_menu_roots() -> Vec<PathBuf> {
    [
        known_folder_path(&FOLDERID_Programs),
        known_folder_path(&FOLDERID_CommonPrograms),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn known_folder_path(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        // to_string() が失敗しても COM が確保したバッファは解放する。
        // `?` で早期リターンすると CoTaskMemFree に到達せずリークする
        let path = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0.cast()));
        path.map(PathBuf::from)
    }
}

pub fn collect(dir: &Path, out: &mut Vec<App>, seen: &mut HashSet<String>) {
    let mut shortcuts = Vec::new();
    collect_shortcuts(dir, &mut shortcuts);
    out.extend(
        shortcuts
            .into_iter()
            .filter(|app| seen.insert(app.name.to_lowercase())),
    );
}

fn collect_shortcuts(dir: &Path, out: &mut Vec<App>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() && !file_type.is_symlink() {
            collect_shortcuts(&path, out);
            continue;
        }
        if !path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
        {
            continue;
        }
        let Some(name) = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
        else {
            continue;
        };
        out.push(App {
            name,
            shortcut_path: path.to_string_lossy().into_owned(),
        });
    }
}

/// ショートカットの実体を持っているか (壊れたリンクの除外に使う)。
///
/// スタートメニューにはアンインストール後も残った `.lnk` が紛れることが
/// あるため、選択時ではなく列挙時に軽く弾く。`IShellLinkW::GetPath` は
/// ファイル I/O を伴うため、この確認自体は起動時 1 回だけ行う
/// (`dynamic::refresh` と同じ非表示経路)。
fn target_exists(shortcut_path: &str) -> bool {
    let Ok(modified) = fs::metadata(shortcut_path).and_then(|m| m.modified()) else {
        return false;
    };
    match resolve_target_cached(shortcut_path, modified) {
        Some(LinkTarget::Filesystem(path)) => Path::new(&path).exists(),
        Some(LinkTarget::Shell) => true,
        None => false,
    }
}

#[derive(Clone)]
enum LinkTarget {
    Filesystem(String),
    Shell,
}

type TargetCache = Mutex<HashMap<String, (SystemTime, LinkTarget)>>;

/// 解決結果の記憶。設定の再読み込みのたびに全 `.lnk` を `IPersistFile::Load`
/// し直さないための物 (実測で warm 時も 83 件で約 20ms)。リンク先が消えたかは
/// 呼び出し側が毎回 `exists` で見るので、記憶するのは解決結果だけ。
/// 失敗 (COM 未初期化・読み込み失敗) は記憶しない。居座らないように。
static TARGETS: LazyLock<TargetCache> = LazyLock::new(Mutex::default);

/// ファイルシステム上にあるリンク先だけを返す。
/// ディレクトリ列挙で得た更新日時を渡せば、リンクごとの stat を省ける。
pub(crate) fn resolve_target_at(shortcut_path: &str, modified: SystemTime) -> Option<String> {
    match resolve_target_cached(shortcut_path, modified)? {
        LinkTarget::Filesystem(path) => Some(path),
        LinkTarget::Shell => None,
    }
}

/// 更新日時が前回と同じなら記憶したリンク先を返し、変わっていれば解決し直す。
fn resolve_target_cached(shortcut_path: &str, modified: SystemTime) -> Option<LinkTarget> {
    let cached = TARGETS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(shortcut_path)
        .filter(|(at, _)| *at == modified)
        .map(|(_, target)| target.clone());
    if cached.is_some() {
        return cached;
    }
    let target = resolve_target(shortcut_path)?;
    TARGETS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(shortcut_path.to_string(), (modified, target.clone()));
    Some(target)
}

fn resolve_target(shortcut_path: &str) -> Option<LinkTarget> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist = link.cast::<IPersistFile>().ok()?;
        let wide: Vec<u16> = Path::new(shortcut_path)
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        persist.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
        let mut target = vec![0u16; 32768];
        link.GetPath(&mut target, std::ptr::null_mut(), 0).ok()?;
        let len = target.iter().position(|ch| *ch == 0)?;
        if len != 0 {
            return Some(LinkTarget::Filesystem(String::from_utf16_lossy(
                &target[..len],
            )));
        }
        // ファイルパスが無いときは、PIDL を持つシェル項目だけを候補に残す。
        let pidl = link.GetIDList().ok()?;
        if pidl.is_null() {
            return None;
        }
        CoTaskMemFree(Some(pidl.cast()));
        Some(LinkTarget::Shell)
    }
}

#[cfg(test)]
mod scan_tests {
    use super::*;

    #[test]
    fn a_control_panel_shortcut_can_be_launched_without_a_filesystem_target() {
        use windows::Win32::UI::Shell::SHParseDisplayName;
        use windows::core::{HSTRING, w};

        let _com = crate::shell::ComGuard::new();
        let id = windows::core::GUID::new().unwrap().to_u128();
        let shortcut = std::env::temp_dir().join(format!("waypoint-control-panel-{id:x}.lnk"));
        let shortcut = shortcut.to_str().unwrap();
        unsafe {
            let mut pidl = std::ptr::null_mut();
            SHParseDisplayName(w!("shell:ControlPanelFolder"), None, &mut pidl, 0, None).unwrap();
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let set = link.SetIDList(pidl);
            CoTaskMemFree(Some(pidl.cast()));
            set.unwrap();
            link.cast::<IPersistFile>()
                .unwrap()
                .Save(&HSTRING::from(shortcut), true)
                .unwrap();
        }

        let modified = fs::metadata(shortcut).unwrap().modified().unwrap();
        let exists = target_exists(shortcut);
        let filesystem_target = resolve_target_at(shortcut, modified);
        fs::remove_file(shortcut).unwrap();

        assert!(exists);
        assert_eq!(filesystem_target, None);
    }

    #[test]
    fn a_broken_user_shortcut_does_not_hide_a_working_global_shortcut() {
        let id = windows::core::GUID::new().unwrap().to_u128();
        let root = std::env::temp_dir().join(format!("waypoint-apps-{id:x}"));
        let user = root.join("user");
        let shared = root.join("shared");
        fs::create_dir_all(&user).unwrap();
        fs::create_dir_all(&shared).unwrap();
        fs::write(user.join("App.lnk"), []).unwrap();
        let valid = shared.join("App.lnk");
        fs::write(&valid, []).unwrap();

        let apps = scan_roots(&[user, shared], |path| Path::new(path) == valid);
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(apps.len(), 1);
        assert_eq!(Path::new(&apps[0].shortcut_path), valid);
    }
}
