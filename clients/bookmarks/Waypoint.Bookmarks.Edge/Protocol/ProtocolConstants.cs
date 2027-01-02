using System.Runtime.InteropServices;

namespace Waypoint.Bookmarks.Edge.Protocol;

public static class ProtocolConstants
{
    /// <summary>
    /// 編集画面 (サーバー) と Native Messaging host (`waypoint-bookmark-host.exe`、クライアント) を結ぶ
    /// 名前付きパイプ名の接頭辞。Rust 側の `bookmark_editor::PIPE_NAME_PREFIX` と揃える。
    /// </summary>
    public const string PipeNamePrefix = "waypoint-bookmarks";

    /// <summary>Edge に登録する Native Messaging host の名前。拡張の bookmarks.js と Rust 側の定数と揃える。</summary>
    public const string NativeHostName = "com.ntaksh42.waypoint.bookmarks";

    /// <summary>指定した SID に対応するパイプ名。Rust 側の `bookmark_editor::pipe_path_for_sid` と揃える。</summary>
    public static string PipeNameForSid(string sid) => $"{PipeNamePrefix}-{sid}";

    /// <summary>現在のユーザー専用の名前付きパイプ名を返す。</summary>
    public static string CurrentUserPipeName() => PipeNameForSid(GetCurrentUserSid());

    private const uint TokenQuery = 0x0008;
    private const int TokenUserClass = 1;
    private const int ErrorInsufficientBuffer = 122;

    [StructLayout(LayoutKind.Sequential)]
    private struct SidAndAttributes
    {
        public nint Sid;
        public uint Attributes;
    }

    [DllImport("kernel32.dll")]
    private static extern nint GetCurrentProcess();

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CloseHandle(nint handle);

    [DllImport("kernel32.dll")]
    private static extern nint LocalFree(nint memory);

    [DllImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool OpenProcessToken(nint processHandle, uint desiredAccess, out nint tokenHandle);

    [DllImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetTokenInformation(nint tokenHandle, int tokenInformationClass,
        nint tokenInformation, uint tokenInformationLength, out uint returnLength);

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool ConvertSidToStringSidW(nint sid, out nint stringSid);

    private static string GetCurrentUserSid()
    {
        if (!OpenProcessToken(GetCurrentProcess(), TokenQuery, out var token))
            throw new InvalidOperationException("Failed to open the current process token.");
        try
        {
            if (!GetTokenInformation(token, TokenUserClass, 0, 0, out var needed)
                && Marshal.GetLastWin32Error() != ErrorInsufficientBuffer)
                throw new InvalidOperationException("Failed to query the token user size.");

            var buffer = Marshal.AllocHGlobal((int)needed);
            try
            {
                if (!GetTokenInformation(token, TokenUserClass, buffer, needed, out _))
                    throw new InvalidOperationException("Failed to read the token user SID.");

                var sid = Marshal.PtrToStructure<SidAndAttributes>(buffer).Sid;
                if (!ConvertSidToStringSidW(sid, out var stringSid))
                    throw new InvalidOperationException("Failed to convert the user SID to text.");
                try { return Marshal.PtrToStringUni(stringSid) ?? throw new InvalidOperationException("User SID was empty."); }
                finally { LocalFree(stringSid); }
            }
            finally { Marshal.FreeHGlobal(buffer); }
        }
        finally { CloseHandle(token); }
    }
}
