//! Chrome / Edge Native Messaging host。
//!
//! stdin/stdout のフレームを常駐部の `WM_COPYDATA` へ中継するだけの別プロセス。
//! 逆方向のタブ前面化要求は非表示ウィンドウで受け、同じ Native Messaging port
//! から拡張へ戻す。常駐部の表示・検索経路に stdio やブラウザ通信を持ち込まない。

use std::io::{self, Read, Write};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, FindWindowW, GetMessageW, PostMessageW, PostQuitMessage,
    RegisterClassW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_CLOSE, WM_COPYDATA, WM_DESTROY,
    WNDCLASSW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::w;

use waypoint::browser_tabs::{
    FOCUS_COPYDATA, HOST_WINDOW_CLASS, MAX_SNAPSHOT_BYTES, REFRESH_MESSAGE, RESEND_MESSAGE,
    SNAPSHOT_COPYDATA,
};
use waypoint::tray::CLASS_NAME as TRAY_WINDOW_CLASS;

static OUTPUT: OnceLock<Mutex<io::Stdout>> = OnceLock::new();
/// 拡張から最後に届いたタブ一覧。常駐部が再起動したときに送り直す (`RESEND_MESSAGE`)。
static LAST_SNAPSHOT: Mutex<Option<Vec<u8>>> = Mutex::new(None);

fn main() {
    let Ok(window) = create_window() else {
        return;
    };
    let Ok(_marker) = waypoint::window_instance::WindowMarker::attach(window) else {
        return;
    };
    // HWND は raw pointer を持つため Send ではない。値だけを整数として渡し、
    // reader スレッド側で戻す (PostMessageW にしか使わない)。
    let reader_window = window.0 as isize;
    std::thread::spawn(move || forward_snapshots(HWND(reader_window as *mut _)));

    unsafe {
        let mut message = windows::Win32::UI::WindowsAndMessaging::MSG::default();
        while GetMessageW(&mut message, Some(HWND::default()), 0, 0).0 > 0 {
            let _ = windows::Win32::UI::WindowsAndMessaging::TranslateMessage(&message);
            windows::Win32::UI::WindowsAndMessaging::DispatchMessageW(&message);
        }
    }
}

fn create_window() -> windows::core::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: HOST_WINDOW_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassW(&class);
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            HOST_WINDOW_CLASS,
            w!("waypoint tab host"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
}

/// stdin から読み取った 1 フレーム。
enum Frame {
    Message(Vec<u8>),
    /// `MAX_SNAPSHOT_BYTES` を超えたため読み捨てたフレーム。
    TooLarge,
}

/// 読み捨てを許可するフレーム長の上限 (Chromium のブラウザ → host 上限と同じ 64 MiB)。
/// これを超える値はストリーム破損とみなして終了する。
const MAX_DRAIN_BYTES: usize = 64 * 1024 * 1024;

fn forward_snapshots(window: HWND) {
    let mut input = io::stdin();
    while let Ok(Some(frame)) = read_message(&mut input) {
        let ack = match frame {
            Frame::Message(message) => {
                let forwarded = {
                    // 初回送信と再送を直列化し、古い一覧が新しい一覧の後に届かないようにする。
                    let mut last = LAST_SNAPSHOT.lock().unwrap_or_else(|e| e.into_inner());
                    let message = last.insert(message);
                    send_snapshot(window, message)
                };
                serde_json::json!({
                    "type": "ack",
                    "connected": forwarded,
                })
            }
            // 上限超過で終了するとブラウザが host を即座に再起動して同じ一覧を
            // 送り直す無限ループになるため、読み捨ててエラー応答だけ返す。
            Frame::TooLarge => serde_json::json!({
                "type": "ack",
                "connected": false,
                "error": "snapshot_too_large",
            }),
        };
        let _ = write_message(&ack);
    }
    unsafe {
        let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

fn read_message(input: &mut impl Read) -> io::Result<Option<Frame>> {
    let mut length = [0u8; 4];
    match input.read_exact(&mut length) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_DRAIN_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "native message exceeds drain limit",
        ));
    }
    if length > MAX_SNAPSHOT_BYTES {
        let mut limited = input.take(length as u64);
        let drained = io::copy(&mut limited, &mut io::sink())?;
        if drained < length as u64 {
            return Ok(None);
        }
        return Ok(Some(Frame::TooLarge));
    }
    let mut message = vec![0; length];
    input.read_exact(&mut message)?;
    Ok(Some(Frame::Message(message)))
}

fn write_message(value: &serde_json::Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let stdout = OUTPUT.get_or_init(|| Mutex::new(io::stdout()));
    let mut stdout = stdout
        .lock()
        .expect("native messaging stdout lock poisoned");
    stdout.write_all(&(bytes.len() as u32).to_le_bytes())?;
    stdout.write_all(&bytes)?;
    stdout.flush()
}

fn send_snapshot(sender: HWND, message: &[u8]) -> bool {
    let Ok(tray) = (unsafe { FindWindowW(TRAY_WINDOW_CLASS, None) }) else {
        return false;
    };
    let copy_data = COPYDATASTRUCT {
        dwData: SNAPSHOT_COPYDATA,
        cbData: message.len() as u32,
        lpData: message.as_ptr().cast_mut().cast(),
    };
    unsafe {
        SendMessageTimeoutW(
            tray,
            WM_COPYDATA,
            WPARAM(sender.0 as usize),
            LPARAM((&copy_data as *const COPYDATASTRUCT).cast::<()>() as isize),
            SMTO_ABORTIFHUNG,
            100,
            None,
        )
        .0 != 0
    }
}

fn resend_last_snapshot(sender: isize) {
    let delivered = try_resend(
        &LAST_SNAPSHOT,
        |snapshot| send_snapshot(HWND(sender as *mut _), snapshot),
        || std::thread::sleep(std::time::Duration::from_millis(200)),
    );
    if delivered.is_none() {
        // まだ一覧を受け取っていない。拡張に送り直してもらう
        let _ = write_message(&serde_json::json!({ "type": "resend" }));
    }
}

fn try_resend(
    latest: &Mutex<Option<Vec<u8>>>,
    mut send: impl FnMut(&[u8]) -> bool,
    mut wait: impl FnMut(),
) -> Option<bool> {
    for _ in 0..5 {
        let delivered = {
            let snapshot = latest.lock().ok()?;
            send(snapshot.as_deref()?)
        };
        if delivered {
            return Some(true);
        }
        wait();
    }
    Some(false)
}

extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_COPYDATA if lparam.0 != 0 => unsafe {
            let copy_data = &*(lparam.0 as *const COPYDATASTRUCT);
            if copy_data.dwData == FOCUS_COPYDATA
                && !copy_data.lpData.is_null()
                && copy_data.cbData > 0
                && copy_data.cbData as usize <= MAX_SNAPSHOT_BYTES
            {
                let message = std::slice::from_raw_parts(
                    copy_data.lpData.cast::<u8>(),
                    copy_data.cbData as usize,
                )
                .to_vec();
                std::thread::spawn(move || {
                    if let Ok(value) = serde_json::from_slice(&message) {
                        let _ = write_message(&value);
                    }
                });
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        },
        RESEND_MESSAGE => {
            // 常駐部のメッセージループが回り始める前に届くことがあるので、
            // 別スレッドで間隔を空けて数回試す
            let sender = hwnd.0 as isize;
            std::thread::spawn(move || resend_last_snapshot(sender));
            LRESULT(0)
        }
        REFRESH_MESSAGE => {
            // 拡張に `chrome.tabs.query` からやり直させる。stdout への書き込みは
            // ブラウザ側が詰まると待つことがあるので、ウィンドウプロシージャでは行わない
            std::thread::spawn(|| {
                let _ = write_message(&serde_json::json!({ "type": "resend" }));
            });
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_frame_is_drained_and_keeps_following_frames_readable() {
        let mut bytes = Vec::new();
        let oversized_len = MAX_SNAPSHOT_BYTES + 1;
        bytes.extend_from_slice(&(oversized_len as u32).to_le_bytes());
        bytes.resize(bytes.len() + oversized_len, b'a');
        let next = br#"{"type":"tabs"}"#;
        bytes.extend_from_slice(&(next.len() as u32).to_le_bytes());
        bytes.extend_from_slice(next);

        let mut cursor = io::Cursor::new(bytes);
        assert!(matches!(
            read_message(&mut cursor).unwrap(),
            Some(Frame::TooLarge)
        ));
        match read_message(&mut cursor).unwrap() {
            Some(Frame::Message(message)) => assert_eq!(message, next),
            _ => panic!("expected following frame after draining oversized payload"),
        }
        assert!(read_message(&mut cursor).unwrap().is_none());
    }

    #[test]
    fn frame_exceeding_drain_limit_errors_out() {
        let length = (MAX_DRAIN_BYTES + 1) as u32;
        let mut cursor = io::Cursor::new(length.to_le_bytes());
        assert!(read_message(&mut cursor).is_err());
    }

    #[test]
    fn resending_after_a_timeout_uses_the_newest_snapshot() {
        let latest = Mutex::new(Some(vec![1]));
        let mut sent = Vec::new();
        let delivered = try_resend(
            &latest,
            |snapshot| {
                sent.push(snapshot[0]);
                sent.len() > 1
            },
            || {
                *latest.lock().unwrap() = Some(vec![2]);
            },
        );
        assert_eq!(delivered, Some(true));
        assert_eq!(sent, [1, 2]);
    }
}
