//! Edge のお気に入り編集 (FR-6.17) 用の Native Messaging host。
//!
//! 標準入出力のフレーム (4 バイト長 + JSON) を、編集画面 (`waypoint-settings.exe
//! --bookmarks`) が待ち受ける名前付きパイプへ中継するだけで、中身は解釈しない。
//! 編集画面が閉じている間は 1 秒ごとに接続を試み、届いたフレームは捨てる
//! (編集画面は接続のたびにスナップショットを頼み直すため、取りこぼしても困らない)。
//!
//! パイプは 1 本を両方向に使う。同期ハンドルだと同じハンドルへの読みと書きが
//! 直列になり、編集画面からの読み待ちの間はブラウザからの書き込みが止まるため、
//! overlapped I/O で開いて読みと書きを別スレッドで同時に走らせる。

use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use waypoint::bookmark_editor::{MAX_FRAME_BYTES, pipe_path};

/// 編集画面との現在の接続。`PIPE` ロックは `Arc` の複製・差し替えの間だけ持ち、
/// ブロッキングな読み書き中は保持しない。
static PIPE: Mutex<Option<Arc<PipeConnection>>> = Mutex::new(None);

struct PipeConnection {
    handle: isize,
    closed: AtomicBool,
    // ヘッダと本文の書き込みが別スレッドから混ざらないようにする (切断処理は取らない)
    write_lock: Mutex<()>,
}

impl PipeConnection {
    fn new(handle: isize) -> Self {
        Self {
            handle,
            closed: AtomicBool::new(false),
            write_lock: Mutex::new(()),
        }
    }

    fn write_frame(&self, body: &[u8]) -> io::Result<()> {
        let _guard = self.write_lock.lock().expect("pipe write lock poisoned");
        if self.closed.load(Ordering::Acquire) {
            return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        }
        let header = (body.len() as u32).to_le_bytes();
        // 小さいフレームは 1 回の書き込みにまとめ、大きいフレームは 64MB の再確保を避けて分けて送る
        if body.len() <= 4096 {
            let mut stack = [0u8; 4100];
            stack[..4].copy_from_slice(&header);
            stack[4..4 + body.len()].copy_from_slice(body);
            pipe::write_all(self.handle, &stack[..4 + body.len()])
        } else {
            pipe::write_all(self.handle, &header)?;
            pipe::write_all(self.handle, body)
        }
    }

    fn cancel(&self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            pipe::cancel_io(self.handle);
        }
    }
}

impl Drop for PipeConnection {
    fn drop(&mut self) {
        pipe::close(self.handle);
    }
}

fn disconnect(conn: &Arc<PipeConnection>) {
    {
        let mut slot = PIPE.lock().expect("pipe lock poisoned");
        if slot
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, conn))
        {
            *slot = None;
        }
    }
    conn.cancel();
}

fn main() {
    let Ok(target_pipe) = pipe_path() else {
        return;
    };
    std::thread::spawn(move || relay_editor_to_browser(&target_pipe));

    let mut input = io::stdin().lock();
    // stdin が閉じた (ブラウザが拡張を止めた) ら終わる
    while let Ok(Some(frame)) = read_frame(&mut input) {
        let current = PIPE.lock().expect("pipe lock poisoned").clone();
        if let Some(conn) = current
            && conn.write_frame(&frame).is_err()
        {
            disconnect(&conn);
        }
    }
}

/// 編集画面への接続を保ち、編集画面から来たフレームを stdout へ流す。
fn relay_editor_to_browser(target_pipe: &str) {
    let stdout = io::stdout();
    loop {
        let Ok(handle) = pipe::connect(target_pipe) else {
            std::thread::sleep(Duration::from_secs(1));
            continue;
        };
        let conn = Arc::new(PipeConnection::new(handle));
        *PIPE.lock().expect("pipe lock poisoned") = Some(Arc::clone(&conn));

        while let Ok(frame) = read_pipe_frame(conn.handle) {
            let mut out = stdout.lock();
            let header = (frame.len() as u32).to_le_bytes();
            if out
                .write_all(&header)
                .and_then(|_| out.write_all(&frame))
                .and_then(|_| out.flush())
                .is_err()
            {
                // ブラウザ側が閉じた。main スレッドも stdin の EOF で終わる
                std::process::exit(0);
            }
        }

        disconnect(&conn);
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn read_frame(input: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0u8; 4];
    match input.read_exact(&mut length) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let length = checked_length(length)?;
    let mut frame = vec![0; length];
    input.read_exact(&mut frame)?;
    Ok(Some(frame))
}

fn read_pipe_frame(handle: isize) -> io::Result<Vec<u8>> {
    let mut length = [0u8; 4];
    pipe::read_exact(handle, &mut length)?;
    let mut frame = vec![0; checked_length(length)?];
    pipe::read_exact(handle, &mut frame)?;
    Ok(frame)
}

fn checked_length(header: [u8; 4]) -> io::Result<usize> {
    let length = u32::from_le_bytes(header) as usize;
    if length > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame exceeds limit",
        ));
    }
    Ok(length)
}

/// overlapped I/O で開いた名前付きパイプの読み書き。
mod pipe {
    use std::ffi::c_void;
    use std::io;

    use windows::Win32::Foundation::{
        CloseHandle, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING, ReadFile,
        SECURITY_ANONYMOUS, SECURITY_SQOS_PRESENT, WriteFile,
    };
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows::Win32::System::Threading::CreateEventW;
    use windows::core::{HSTRING, PCWSTR};

    fn handle(raw: isize) -> HANDLE {
        HANDLE(raw as *mut c_void)
    }

    pub fn connect(path: &str) -> io::Result<isize> {
        let path = HSTRING::from(path);
        let opened = unsafe {
            CreateFileW(
                &path,
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                // サーバー側による偽装を防ぐため SECURITY_ANONYMOUS を付ける
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
                None,
            )
        };
        opened.map(|h| h.0 as isize).map_err(io::Error::other)
    }

    pub fn cancel_io(raw: isize) {
        unsafe {
            let _ = CancelIoEx(handle(raw), None);
        }
    }

    pub fn close(raw: isize) {
        unsafe {
            let _ = CloseHandle(handle(raw));
        }
    }

    pub fn read_exact(raw: isize, buffer: &mut [u8]) -> io::Result<()> {
        let mut offset = 0;
        while offset < buffer.len() {
            let read = transfer(raw, |overlapped| unsafe {
                ReadFile(
                    handle(raw),
                    Some(&mut buffer[offset..]),
                    None,
                    Some(overlapped),
                )
            })?;
            if read == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            offset += read;
        }
        Ok(())
    }

    pub fn write_all(raw: isize, buffer: &[u8]) -> io::Result<()> {
        let mut offset = 0;
        while offset < buffer.len() {
            let written = transfer(raw, |overlapped| unsafe {
                WriteFile(handle(raw), Some(&buffer[offset..]), None, Some(overlapped))
            })?;
            if written == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            offset += written;
        }
        Ok(())
    }

    /// overlapped の読み書きを 1 回発行し、完了まで待って転送バイト数を返す。
    fn transfer(
        raw: isize,
        start: impl FnOnce(*mut OVERLAPPED) -> windows::core::Result<()>,
    ) -> io::Result<usize> {
        let event =
            unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.map_err(io::Error::other)?;
        let mut overlapped = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };
        let result = match start(&mut overlapped) {
            Ok(()) => Ok(()),
            Err(error) if error.code() == ERROR_IO_PENDING.to_hresult() => Ok(()),
            Err(error) => Err(io::Error::other(error)),
        }
        .and_then(|()| {
            let mut transferred = 0u32;
            unsafe { GetOverlappedResult(handle(raw), &overlapped, &mut transferred, true) }
                .map(|()| transferred as usize)
                .map_err(io::Error::other)
        });
        unsafe {
            let _ = CloseHandle(event);
        }
        result
    }
}
