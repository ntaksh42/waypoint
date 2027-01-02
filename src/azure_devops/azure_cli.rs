//! PAT が無い組織向けに、`az login` 済みの Azure CLI から Microsoft Entra の
//! アクセストークンを借りる (FR-9.18.2)。`az` の起動は数秒かかるので、
//! バックグラウンドの経路からだけ呼び、期限の手前までトークンを使い回す。

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::System::Threading::CREATE_NO_WINDOW;

/// Azure DevOps のリソース ID。組織を問わず共通。
const AZURE_DEVOPS_RESOURCE: &str = "499b84ac-1321-427f-aa17-267ca6975798";
/// 期限ぎりぎりのトークンで長い同期を始めないための余裕。
const EXPIRY_MARGIN: Duration = Duration::from_secs(5 * 60);
/// `az account get-access-token` の上限時間。
const AZURE_CLI_TIMEOUT: Duration = Duration::from_secs(30);
/// 失敗後に `az` を再起動しないクールダウン期間。
const NEGATIVE_CACHE_DURATION: Duration = Duration::from_secs(5 * 60);
const POLL_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug)]
struct CachedToken {
    token: String,
    expires_at: SystemTime,
}

enum CacheEntry {
    Token(CachedToken),
    Failed {
        error: String,
        retry_after: SystemTime,
    },
}

/// 保持中はロックしたまま `az` を起動するので、並列の同期スレッドが
/// 同時に何本も `az` を立ち上げることはない。
static TOKEN: Mutex<Option<CacheEntry>> = Mutex::new(None);

pub(crate) fn access_token() -> Result<String, String> {
    access_token_with(&TOKEN, SystemTime::now(), fetch_token)
}

fn access_token_with(
    cache: &Mutex<Option<CacheEntry>>,
    now: SystemTime,
    fetcher: impl FnOnce() -> Result<CachedToken, String>,
) -> Result<String, String> {
    let mut cached = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match cached.as_ref() {
        Some(CacheEntry::Token(token)) if now + EXPIRY_MARGIN < token.expires_at => {
            return Ok(token.token.clone());
        }
        Some(CacheEntry::Failed { error, retry_after }) if now < *retry_after => {
            return Err(error.clone());
        }
        _ => {}
    }
    match fetcher() {
        Ok(token) => {
            let value = token.token.clone();
            *cached = Some(CacheEntry::Token(token));
            Ok(value)
        }
        Err(error) => {
            *cached = Some(CacheEntry::Failed {
                error: error.clone(),
                retry_after: now + NEGATIVE_CACHE_DURATION,
            });
            Err(error)
        }
    }
}

/// 401 等で失効が確認されたトークン (または失敗キャッシュ) を破棄する。
/// 別スレッドが既に新しいトークンを取り直していた場合は上書きしない。
pub(crate) fn invalidate_token(token_or_bearer: &str) {
    invalidate_token_in(&TOKEN, token_or_bearer);
}

fn invalidate_token_in(cache: &Mutex<Option<CacheEntry>>, token_or_bearer: &str) {
    let token = token_or_bearer
        .strip_prefix(super::credential::BEARER_PREFIX)
        .unwrap_or(token_or_bearer);
    let mut cached = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let should_clear = match cached.as_ref() {
        Some(CacheEntry::Token(entry)) => entry.token == token,
        Some(CacheEntry::Failed { .. }) => true,
        None => false,
    };
    if should_clear {
        *cached = None;
    }
}

fn system_root() -> std::ffi::OsString {
    std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())
}

fn spawn_pipe_reader<R: Read + Send + 'static>(mut reader: R) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = reader.read_to_end(&mut buffer);
        buffer
    })
}

fn kill_process_tree(child: &mut Child) {
    let pid = child.id().to_string();
    let taskkill = std::path::PathBuf::from(system_root())
        .join("System32")
        .join("taskkill.exe");
    let killed = Command::new(taskkill)
        .args(["/T", "/F", "/PID", &pid])
        .current_dir(system_root())
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !killed {
        let _ = child.kill();
    }
    let _ = child.wait();
}

fn fetch_token() -> Result<CachedToken, String> {
    // `az` の実体は `az.cmd` で CreateProcessW が直接起動できないため cmd.exe を挟む。
    // CREATE_NO_WINDOW を付けないとコンソールが一瞬開いて閉じる
    let mut child = Command::new("cmd.exe")
        .args([
            "/c",
            "az",
            "account",
            "get-access-token",
            "--resource",
            AZURE_DEVOPS_RESOURCE,
            "--output",
            "json",
        ])
        // cmd.exe は PATH より先にカレントディレクトリを探す。ユーザー書き込み可能な
        // 場所に置かれた az.cmd を拾わないよう、作業ディレクトリをシステム領域にする
        .current_dir(system_root())
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not run Azure CLI: {error}"))?;
    // パイプの詰まりによるデッドロックを防ぐため、待機と並行して読み出す
    let stdout_handle = child.stdout.take().map(spawn_pipe_reader);
    let stderr_handle = child.stderr.take().map(spawn_pipe_reader);
    let deadline = Instant::now() + AZURE_CLI_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    kill_process_tree(&mut child);
                    return Err(format!(
                        "Azure CLI timed out after {} seconds while fetching an access token.",
                        AZURE_CLI_TIMEOUT.as_secs()
                    ));
                }
                thread::sleep(POLL_INTERVAL);
            }
            Err(error) => {
                kill_process_tree(&mut child);
                return Err(format!("Could not wait for Azure CLI: {error}"));
            }
        }
    };
    let stdout = stdout_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr);
        let reason = stderr.lines().find(|line| !line.trim().is_empty());
        return Err(match reason {
            Some(reason) => format!("Azure CLI sign-in is not available: {}", reason.trim()),
            None => "Azure CLI sign-in is not available. Run `az login`.".to_string(),
        });
    }
    parse_token(&stdout)
}

fn parse_token(stdout: &[u8]) -> Result<CachedToken, String> {
    let value: serde_json::Value = serde_json::from_slice(stdout)
        .map_err(|error| format!("Azure CLI returned an invalid token response: {error}"))?;
    let token = value["accessToken"]
        .as_str()
        .filter(|token| !token.is_empty())
        .ok_or("Azure CLI returned no access token.")?
        .to_string();
    // `expires_on` (Unix 秒) は az 2.54 以降にしかない。数値だけでなく
    // 数値文字列で返る版も受け入れる。無ければ最短の有効期間 (1 時間) と見なす
    let expires_at = value["expires_on"]
        .as_u64()
        .or_else(|| value["expires_on"].as_str()?.trim().parse::<u64>().ok())
        .map(|seconds| UNIX_EPOCH + Duration::from_secs(seconds))
        .unwrap_or_else(|| SystemTime::now() + Duration::from_secs(60 * 60));
    Ok(CachedToken { token, expires_at })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn token_and_expiry_are_read_from_cli_json() {
        let token =
            parse_token(br#"{"accessToken":"abc","expires_on":1790465797,"tokenType":"Bearer"}"#)
                .unwrap();

        assert_eq!(token.token, "abc");
        assert_eq!(
            token.expires_at,
            UNIX_EPOCH + Duration::from_secs(1_790_465_797)
        );
    }

    #[test]
    fn missing_expiry_falls_back_to_a_short_lifetime() {
        let token = parse_token(br#"{"accessToken":"abc"}"#).unwrap();

        assert!(token.expires_at <= SystemTime::now() + Duration::from_secs(60 * 60));
    }

    #[test]
    fn numeric_string_expiry_is_accepted() {
        let token =
            parse_token(br#"{"accessToken":"abc","expires_on":"1790465797","tokenType":"Bearer"}"#)
                .unwrap();

        assert_eq!(token.token, "abc");
        assert_eq!(
            token.expires_at,
            UNIX_EPOCH + Duration::from_secs(1_790_465_797)
        );
    }

    #[test]
    fn invalidate_token_clears_only_matching_cached_token() {
        let cache = Mutex::new(Some(CacheEntry::Token(CachedToken {
            token: "fresh-token".to_string(),
            expires_at: SystemTime::now() + Duration::from_secs(3600),
        })));

        invalidate_token_in(&cache, "Bearer stale-token");
        assert!(cache.lock().unwrap().is_some());

        invalidate_token_in(&cache, "Bearer fresh-token");
        assert!(cache.lock().unwrap().is_none());
    }

    #[test]
    fn negative_cache_reuses_failure_until_expiry_and_clears_on_invalidation() {
        let cache = Mutex::new(None);
        let calls = Cell::new(0);
        let base = UNIX_EPOCH + Duration::from_secs(1_800_000_000);

        let err1 = access_token_with(&cache, base, || {
            calls.set(calls.get() + 1);
            Err("Azure CLI timed out".to_string())
        })
        .unwrap_err();
        assert_eq!(err1, "Azure CLI timed out");
        assert_eq!(calls.get(), 1);

        // クールダウン中は fetcher を呼ばずに同じエラーを返す
        let err2 = access_token_with(
            &cache,
            base + NEGATIVE_CACHE_DURATION - Duration::from_secs(1),
            || {
                calls.set(calls.get() + 1);
                Ok(CachedToken {
                    token: "unexpected".to_string(),
                    expires_at: base + Duration::from_secs(3600),
                })
            },
        )
        .unwrap_err();
        assert_eq!(err2, "Azure CLI timed out");
        assert_eq!(calls.get(), 1);

        // 期限切れ後は再取得できる
        let token = access_token_with(&cache, base + NEGATIVE_CACHE_DURATION, || {
            calls.set(calls.get() + 1);
            Ok(CachedToken {
                token: "recovered".to_string(),
                expires_at: base + Duration::from_secs(3600),
            })
        })
        .unwrap();
        assert_eq!(token, "recovered");
        assert_eq!(calls.get(), 2);

        // 失敗を再度キャッシュした後、invalidate_token_in で即時に解除される
        let cache_for_invalidation = Mutex::new(None);
        let calls2 = Cell::new(0);
        let _ = access_token_with(&cache_for_invalidation, base, || {
            calls2.set(calls2.get() + 1);
            Err("boom".to_string())
        });
        invalidate_token_in(&cache_for_invalidation, "anything");
        let recovered = access_token_with(
            &cache_for_invalidation,
            base + Duration::from_secs(1),
            || {
                calls2.set(calls2.get() + 1);
                Ok(CachedToken {
                    token: "after-invalidate".to_string(),
                    expires_at: base + Duration::from_secs(3600),
                })
            },
        )
        .unwrap();
        assert_eq!(recovered, "after-invalidate");
        assert_eq!(calls2.get(), 2);
    }

    #[test]
    fn empty_token_is_rejected() {
        assert!(parse_token(br#"{"accessToken":""}"#).is_err());
        assert!(parse_token(b"not json").is_err());
    }
}
