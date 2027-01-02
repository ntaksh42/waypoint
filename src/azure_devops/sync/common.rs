//! 同期処理の共通ヘルパーと、監視プロジェクト全体のバックグラウンド更新。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::config::AzureDevOpsSettings;

use super::super::api::{http_client, refresh_project};
use super::super::auth_cache::OrganizationValues;
use super::super::cache;
use super::super::convert::valid_project;
use super::super::credential::load_credential;
use super::super::{prune_cache, try_cached_candidate_groups};

/// poisoned でも中身を取り出してロックする。
///
/// ライブ検索の結果置き場は `thread::spawn` した先から書き、UI スレッドから
/// 読む。どこか 1 つのスレッドがロック保持中にパニックすると、以後この
/// Mutex は永久に poisoned のままになる。`expect` で落とすと以降の Azure
/// 検索がすべてパニックし、`.ok()?` で握り潰すと結果が黙って返らなくなる
/// (どちらも 1 回のパニックが恒久的な機能停止になる)。
///
/// 中身は `HashMap<u32, Reply>` で、途中まで書けた状態でも壊れているのは
/// 高々 1 件ぶん。次のリクエストで上書きされるので、回収して続ける方が
/// 実害が小さい。`dynamic.rs` の `ResultSlot` と同じ方針。
pub(super) fn lock_recovering<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// scoped worker の panic を親ワーカーへ伝播させず、通常の取得失敗へ変換する。
pub(super) fn join_worker<T>(handle: thread::ScopedJoinHandle<'_, T>) -> Result<T, String> {
    handle
        .join()
        .map_err(|_| "Azure DevOps worker panicked.".to_string())
}

/// 認証情報取得の失敗理由を落とさずに呼び出し元へ渡す。
pub(super) fn credential_error_message<T>(
    organization: &str,
    cached: Option<&Result<T, String>>,
) -> String {
    match cached {
        Some(Err(error)) => error.clone(),
        _ => format!("No PAT is saved for Azure DevOps organization \"{organization}\"."),
    }
}

/// Live 検索の `failures` 配列へ載せる短い失敗理由。
pub(super) fn format_failure(project: &crate::config::AzureDevOpsProject, error: &str) -> String {
    let reason = concise_error_reason(error);
    format!("{}/{}: {reason}", project.organization, project.project)
}

fn concise_error_reason(error: &str) -> String {
    if error.contains("HTTP 401") {
        return "HTTP 401 auth failed".to_string();
    }
    if error.contains("HTTP 403") {
        return "HTTP 403 permission denied".to_string();
    }
    if error.contains("HTTP 404") {
        return "HTTP 404 not found".to_string();
    }
    if error.contains("HTTP 429") {
        return "HTTP 429 rate limited".to_string();
    }
    if error.contains("HTTP 203") {
        return "HTTP 203 auth failed".to_string();
    }
    let first_line = error.lines().next().unwrap_or(error).trim();
    const MAX_LEN: usize = 90;
    if first_line.chars().count() <= MAX_LEN {
        first_line.to_string()
    } else {
        let truncated: String = first_line.chars().take(MAX_LEN - 1).collect();
        format!("{truncated}…")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefreshWork {
    PruneOnly,
    PruneAndSync,
}

fn refresh_work(settings: &AzureDevOpsSettings) -> RefreshWork {
    if settings.enabled && !settings.projects.is_empty() {
        RefreshWork::PruneAndSync
    } else {
        RefreshWork::PruneOnly
    }
}

/// 同期を一つに直列化する。設定保存と手動更新が重なっても API と DB を競合させない。
pub(crate) static REFRESHING: AtomicBool = AtomicBool::new(false);

/// 次に始める同期で、10 分以内の同期を理由にした省略をしない要求。
/// 実行中で受け付けられなかった要求もここに残り、終了通知の後で処理する。
static FORCE_REQUESTED: AtomicBool = AtomicBool::new(false);

/// 手動の更新と設定変更の後に、`refresh_async` より先に呼ぶ。
pub(crate) fn request_forced_refresh() {
    FORCE_REQUESTED.store(true, Ordering::Release);
}

/// まだ処理していない強制取得の要求があるか。
pub(crate) fn forced_refresh_pending() -> bool {
    FORCE_REQUESTED.load(Ordering::Acquire)
}

/// Quick Launch を開いたときに同期し直すまでの間隔。
const OPEN_REFRESH_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// 直近の同期を始めた時刻。
static LAST_STARTED: Mutex<Option<Instant>> = Mutex::new(None);

/// Quick Launch を開いたときに同期するか。表示の経路から呼ぶので時刻を比べるだけにする。
pub(crate) fn refresh_due_on_open() -> bool {
    is_due_on_open(*lock_recovering(&LAST_STARTED), Instant::now())
}

/// 一度も同期していなければ対象にしない。起動直後の同期は索引の構築完了後に
/// 始まり、先に走らせると後から届く索引が古いキャッシュで上書きするため。
fn is_due_on_open(last: Option<Instant>, now: Instant) -> bool {
    last.is_some_and(|last| now.saturating_duration_since(last) >= OPEN_REFRESH_INTERVAL)
}

/// 「実行中」フラグを、正常終了でもパニックでも必ず下ろす RAII ガード。
///
/// ワーカースレッドの末尾で `store(false)` するだけだと、途中のパニックで
/// フラグが立ったまま残り、以後の同期・最適化が恒久的に無言で弾かれる
/// (`swap(true)` が常に true を返す)。`Drop` なら unwind でも走る。
pub(crate) struct RunningFlag(&'static AtomicBool);

impl RunningFlag {
    /// 既に実行中なら `None`。取れた場合だけ処理を進める。
    pub(crate) fn acquire(flag: &'static AtomicBool) -> Option<Self> {
        if flag.swap(true, Ordering::AcqRel) {
            return None;
        }
        Some(Self(flag))
    }
}

impl Drop for RunningFlag {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// 定期同期完了時に UI スレッドへ渡す、SQLite から構築済みの Azure 候補。
pub(crate) struct RefreshReply {
    source_settings: AzureDevOpsSettings,
    pub(crate) candidates: Result<crate::quick_launch::AzureBuilt, String>,
}

impl RefreshReply {
    /// 同期開始後に設定が変わっていれば、古い候補を現在の索引へ適用しない。
    pub(crate) fn into_candidates_for(
        self,
        current_settings: &AzureDevOpsSettings,
    ) -> Option<Result<crate::quick_launch::AzureBuilt, String>> {
        (self.source_settings == *current_settings).then_some(self.candidates)
    }
}

fn refresh_replies() -> &'static Mutex<Option<RefreshReply>> {
    static REPLIES: OnceLock<Mutex<Option<RefreshReply>>> = OnceLock::new();
    REPLIES.get_or_init(|| Mutex::new(None))
}

fn store_refresh_reply(reply: RefreshReply) {
    *lock_recovering(refresh_replies()) = Some(reply);
}

/// `refresh_async` が置いた候補返信を一度だけ取り出す。
pub(crate) fn take_refresh_reply() -> Option<RefreshReply> {
    lock_recovering(refresh_replies()).take()
}

/// 起動時・設定再読み込み時に呼ぶ。ネットワークと SQLite 更新は専用スレッドで行う。
///
/// 監視プロジェクトはお互いに独立な読み取り・書き込みなので、`az wit` /
/// `az pr` のライブ検索と同じく `thread::scope` で並列に投げる (実測で
/// プロジェクト数が増えるほど直列実行の合計待ち時間が積み上がっていた)。
/// SQLite への書き込みはプロジェクトごとに別接続で行うため、同時書き込みは
/// ファイルロックにより自動的に順番待ちされるだけで安全。
pub fn refresh_async(settings: AzureDevOpsSettings, notify: HWND, message: u32) -> bool {
    let Some(running) = RunningFlag::acquire(&REFRESHING) else {
        return false;
    };
    *lock_recovering(&LAST_STARTED) = Some(Instant::now());
    // 実行権を取れた同期だけが要求を引き取る
    let force = FORCE_REQUESTED.swap(false, Ordering::AcqRel);
    let notify = notify.0 as isize;
    thread::spawn(move || {
        let running = running;
        if let Err(error) = prune_cache(&settings) {
            crate::panic_log::record(&format!("azure devops: cache prune failed: {error}"));
        }
        if refresh_work(&settings) == RefreshWork::PruneAndSync {
            match http_client() {
                Ok(client) => {
                    let targets: Vec<_> = settings
                        .projects
                        .iter()
                        .filter(|project| valid_project(project))
                        .collect();
                    let pats = OrganizationValues::new(
                        targets.iter().map(|project| project.organization.as_str()),
                    );
                    thread::scope(|scope| {
                        let handles: Vec<_> = targets
                            .iter()
                            .map(|project| {
                                let client = &client;
                                let pats = &pats;
                                scope.spawn(move || {
                                    let pat = match pats.get_or_init(&project.organization, || {
                                        load_credential(&project.organization)
                                    }) {
                                        Some(Ok(pat)) => pat,
                                        cached => {
                                            let error = credential_error_message(
                                                &project.organization,
                                                cached,
                                            );
                                            let _ = cache::record_project_error(project, &error);
                                            return;
                                        }
                                    };
                                    if let Err(error) = refresh_project(client, project, pat, force)
                                    {
                                        crate::panic_log::record(&format!(
                                            "azure devops: refresh {}/{} failed: {error}",
                                            project.organization, project.project
                                        ));
                                        let _ = cache::record_project_error(project, &error);
                                    }
                                })
                            })
                            .collect();
                        for (handle, project) in handles.into_iter().zip(targets.iter().copied()) {
                            if let Err(error) = join_worker(handle) {
                                crate::panic_log::record(&format!(
                                    "azure devops: refresh {}/{} failed: {error}",
                                    project.organization, project.project
                                ));
                                let _ = cache::record_project_error(project, &error);
                            }
                        }
                    });
                }
                Err(error) => crate::panic_log::record(&format!(
                    "azure devops: could not initialize refresh client: {error}"
                )),
            }
        }
        // 数千件の Entry / LowerKeys への変換もここ (背景) で済ませ、
        // UI スレッドは索引へ差し替えるだけにする
        let candidates = try_cached_candidate_groups(&settings)
            .map(|groups| crate::quick_launch::build_azure(&settings, groups));
        store_refresh_reply(RefreshReply {
            source_settings: settings,
            candidates,
        });
        // 完了通知より先にフラグを下ろす。受け取った側がその場で
        // 次の更新を始められるようにするため。
        drop(running);
        unsafe {
            let _ = PostMessageW(Some(HWND(notify as *mut _)), message, WPARAM(0), LPARAM(0));
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    // プロセス全体で 1 つのメールボックスをテストごとに直列化する。
    static MAILBOX_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn rejected_acquisitions_leave_the_running_worker_in_control() {
        static FLAG: AtomicBool = AtomicBool::new(false);
        let owner = RunningFlag::acquire(&FLAG).unwrap();

        assert!(RunningFlag::acquire(&FLAG).is_none());
        assert!(FLAG.load(Ordering::Acquire));
        assert!(RunningFlag::acquire(&FLAG).is_none());

        drop(owner);
        assert!(RunningFlag::acquire(&FLAG).is_some());
    }

    /// poisoned な Mutex でも中身を取り出して続行する。
    ///
    /// ライブ検索の結果置き場はワーカースレッドが書き UI スレッドが読む。
    /// 1 スレッドのパニックで以後の Azure 検索が全滅しないことを固定する。
    #[test]
    fn lock_recovering_survives_a_poisoned_mutex() {
        use std::sync::{Arc, Mutex};

        let mutex = Arc::new(Mutex::new(vec![1u32, 2, 3]));

        // ロックを保持したままパニックさせて poisoned にする
        let poisoner = Arc::clone(&mutex);
        let _ = std::thread::spawn(move || {
            let _guard = poisoner.lock().expect("最初の取得は成功する");
            panic!("ワーカーがロック保持中に落ちた");
        })
        .join();
        assert!(mutex.is_poisoned(), "前提: poisoned になっていること");

        // expect なら落ちる状況でも、中身を取り出して続けられる
        let mut guard = super::lock_recovering(&mutex);
        assert_eq!(*guard, vec![1, 2, 3], "poisoned でも中身は読める");
        guard.push(4);
        drop(guard);

        // 2 回目以降も同じく使える (恒久的な機能停止にならない)
        assert_eq!(*super::lock_recovering(&mutex), vec![1, 2, 3, 4]);
    }

    #[test]
    fn opening_refreshes_only_after_the_interval_since_a_previous_sync() {
        let now = std::time::Instant::now();
        let interval = super::OPEN_REFRESH_INTERVAL;
        let second = std::time::Duration::from_secs(1);

        assert!(!super::is_due_on_open(None, now));
        assert!(!super::is_due_on_open(Some(now), now + interval - second));
        assert!(super::is_due_on_open(Some(now), now + interval));
    }

    #[test]
    fn join_worker_reports_a_child_panic_instead_of_propagating_it() {
        let result = std::thread::scope(|scope| {
            let handle = scope.spawn(|| -> () { panic!("worker failed") });
            super::join_worker(handle)
        });

        assert_eq!(result.unwrap_err(), "Azure DevOps worker panicked.");
    }

    #[test]
    fn disabled_refresh_still_plans_background_pruning_without_remote_sync() {
        let settings = AzureDevOpsSettings {
            enabled: false,
            projects: Vec::new(),
        };

        assert_eq!(
            super::refresh_work(&settings),
            super::RefreshWork::PruneOnly
        );
    }

    #[test]
    fn enabled_refresh_with_projects_plans_pruning_and_remote_sync() {
        let settings = AzureDevOpsSettings {
            enabled: true,
            projects: vec![crate::config::AzureDevOpsProject {
                organization: "org".into(),
                project: "project".into(),
                aliases: Vec::new(),
                priority: 0,
                include_pull_requests: true,
                include_pipelines: true,
                include_work_items: true,
                interest_areas: Vec::new(),
                interest_iterations: Vec::new(),
                interest_repositories: Vec::new(),
            }],
        };

        assert_eq!(
            super::refresh_work(&settings),
            super::RefreshWork::PruneAndSync
        );
    }

    #[test]
    fn refresh_reply_mailbox_keeps_only_latest_completion() {
        let _guard = MAILBOX_TEST_LOCK.lock().unwrap();
        let _ = take_refresh_reply();
        store_refresh_reply(RefreshReply {
            source_settings: AzureDevOpsSettings::default(),
            candidates: Ok(crate::quick_launch::AzureBuilt::default()),
        });
        store_refresh_reply(RefreshReply {
            source_settings: AzureDevOpsSettings::default(),
            candidates: Err("latest".into()),
        });
        let reply = take_refresh_reply().unwrap();
        assert_eq!(reply.candidates.unwrap_err(), "latest");
    }

    #[test]
    fn taking_refresh_reply_consumes_it() {
        let _guard = MAILBOX_TEST_LOCK.lock().unwrap();
        let _ = take_refresh_reply();
        store_refresh_reply(RefreshReply {
            source_settings: AzureDevOpsSettings::default(),
            candidates: Ok(crate::quick_launch::AzureBuilt::default()),
        });
        assert!(take_refresh_reply().is_some());
        assert!(take_refresh_reply().is_none());
    }

    #[test]
    fn reply_candidates_are_available_when_settings_match() {
        let source_settings = AzureDevOpsSettings::default();
        let reply = RefreshReply {
            source_settings: source_settings.clone(),
            candidates: Ok(crate::quick_launch::AzureBuilt::default()),
        };

        assert!(reply.into_candidates_for(&source_settings).unwrap().is_ok());
    }

    #[test]
    fn reply_candidates_are_rejected_when_settings_changed() {
        let source_settings = AzureDevOpsSettings {
            enabled: false,
            projects: Vec::new(),
        };
        let reply = RefreshReply {
            source_settings,
            candidates: Ok(crate::quick_launch::AzureBuilt::default()),
        };

        assert!(
            reply
                .into_candidates_for(&AzureDevOpsSettings::default())
                .is_none()
        );
    }

    #[test]
    fn failed_reply_is_preserved_when_settings_match() {
        let source_settings = AzureDevOpsSettings::default();
        let reply = RefreshReply {
            source_settings: source_settings.clone(),
            candidates: Err("cache read failed".into()),
        };

        assert_eq!(
            reply
                .into_candidates_for(&source_settings)
                .unwrap()
                .unwrap_err(),
            "cache read failed"
        );
    }

    #[test]
    fn credential_error_message_preserves_actual_failure_reason() {
        let err: Result<String, String> =
            Err("No PAT is saved. Azure CLI timed out after 30 seconds.".into());
        assert_eq!(
            super::credential_error_message("org", Some(&err)),
            "No PAT is saved. Azure CLI timed out after 30 seconds."
        );
        assert_eq!(
            super::credential_error_message("org", None::<&Result<String, String>>),
            "No PAT is saved for Azure DevOps organization \"org\"."
        );
    }
}
