using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Threading;

namespace Waypoint.Settings;

/// <summary>Rust 側と共有する config.json を、未知のフィールドを失わずに扱う。</summary>
public sealed class ConfigStore
{
    private const uint WmApp = 0x8000;
    private const uint WmReloadConfig = WmApp + 3;
    private const string WriteMutexName = @"Local\waypoint_config_write";

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern nint FindWindow(string className, string? windowName);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool PostMessage(nint hwnd, uint msg, nuint wParam, nint lParam);

    public JsonObject Root { get; private set; } = new();
    public string ConfigPath { get; }
    private readonly bool _notifyTray;
    private readonly Action? _notifyReload;

    public ConfigStore() : this(Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "waypoint", "config.json"), notifyTray: true) { }

    internal ConfigStore(string configPath, bool notifyTray = false, Action? notifyReload = null)
    {
        ConfigPath = configPath;
        _notifyTray = notifyTray;
        _notifyReload = notifyReload;
    }
    private string SharedSettingsPath => Path.Combine(Path.GetDirectoryName(ConfigPath)!, "shared.json");
    internal readonly record struct DiskVersion(string? ConfigText, string? SharedSettingsText);
    // 最後に読んだ / 書いた両ファイルの内容。保存前に外部からの変更を検出する。
    private DiskVersion _diskVersion;

    public void Load()
    {
        _diskVersion = ReadDiskVersion();
        if (_diskVersion.ConfigText is { } text)
        {
            Root = JsonNode.Parse(text) as JsonObject
                ?? throw new InvalidDataException("config.json must be a JSON object.");
            EnsureShape();
            ApplySharedSettings();
            return;
        }

        // 常駐部 (config::load) と同じく、中断された保存で config.json だけが
        // 消えた場合は .bak.json から戻す。保存は shared.json も書き換えるので、
        // 既存の共有設定を取り込んでから書き出す。
        Root = TryParseObject(ReadTextOrNull(Path.ChangeExtension(ConfigPath, "bak.json"))) ?? DefaultConfig();
        EnsureShape();
        ApplySharedSettings();
        if (!Save(_diskVersion))
            throw new IOException("Waypoint saved config.json, but could not update shared.json. Save again to retry.");
    }

    private void ApplySharedSettings()
    {
        if (TryParseObject(_diskVersion.SharedSettingsText) is { } shared) Root["settings"] = shared;
    }

    private static JsonObject? TryParseObject(string? text)
    {
        try { return text is null ? null : JsonNode.Parse(text) as JsonObject; }
        catch (JsonException) { return null; }
    }

    internal bool Save(DiskVersion expectedVersion)
    {
        EnsureShape();
        var options = new JsonSerializerOptions { WriteIndented = true, Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping };
        var text = Root.ToJsonString(options);
        var sharedSaved = JsonNode.DeepEquals(TryParseObject(expectedVersion.SharedSettingsText), Settings);
        using var mutex = new Mutex(false, WriteMutexName);
        try
        {
            if (!mutex.WaitOne(TimeSpan.FromSeconds(2)))
                throw new IOException("Waypoint configuration is being saved. Try again.");
        }
        catch (AbandonedMutexException) { }
        try
        {
            if (ReadDiskVersion() != expectedVersion)
                throw new IOException("The configuration changed again before saving. Review the latest version and try again.");
            WriteAtomic(ConfigPath, text);
            _diskVersion = expectedVersion with { ConfigText = text };
            if (!sharedSaved)
            {
                try
                {
                    var sharedText = Settings.ToJsonString(options);
                    WriteAtomic(SharedSettingsPath, sharedText);
                    _diskVersion = new(text, sharedText);
                    sharedSaved = true;
                }
                catch (Exception error) when (error is IOException or UnauthorizedAccessException) { }
            }
        }
        finally
        {
            mutex.ReleaseMutex();
        }
        // shared.json の更新に失敗したときは常駐部に再読み込みを通知しない。
        if (_notifyTray && sharedSaved)
        {
            if (_notifyReload is not null)
            {
                _notifyReload();
            }
            else
            {
                var tray = FindWindow("WaypointMessageWindow", null);
                if (tray != 0) _ = PostMessage(tray, WmReloadConfig, 0, 0);
            }
        }
        return sharedSaved;
    }

    internal DiskVersion ReadDiskVersion() =>
        new(ReadTextOrNull(ConfigPath), ReadTextOrNull(SharedSettingsPath));

    private static string? ReadTextOrNull(string path)
    {
        try { return File.ReadAllText(path); }
        catch (FileNotFoundException) { return null; }
        catch (DirectoryNotFoundException) { return null; }
    }

    internal bool ChangedOnDisk(DiskVersion diskVersion) => diskVersion != _diskVersion;

    // 実ファイルのパスに含まれる % は、常駐部の環境変数展開から外す。
    internal static string EscapeLiteralPath(string path) => path.Replace("{", "{}").Replace("%", "%%");

    public JsonObject Settings => RequireObject(Root, "settings");
    public JsonObject Variables => RequireObject(Root, "variables");
    public JsonArray Items => RequireArray(Root, "items");

    private static void WriteAtomic(string path, string contents)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        var temp = path + ".tmp";
        File.WriteAllText(temp, contents, new UTF8Encoding(false));
        if (File.Exists(path))
        {
            File.Replace(temp, path, Path.ChangeExtension(path, "bak.json"), ignoreMetadataErrors: true);
        }
        else
        {
            File.Move(temp, path);
        }
    }

    private void EnsureShape()
    {
        _ = RequireObject(Root, "variables");
        _ = RequireObject(Root, "settings");
        _ = RequireArray(Root, "items");
        _ = RequireObject(Settings, "quickLaunch");
    }

    private static JsonObject RequireObject(JsonObject parent, string name)
        => parent[name] as JsonObject ?? (JsonObject)(parent[name] = new JsonObject());
    private static JsonArray RequireArray(JsonObject parent, string name)
        => parent[name] as JsonArray ?? (JsonArray)(parent[name] = new JsonArray());

    private static JsonObject DefaultConfig() => JsonNode.Parse("""
    {"version":1,"variables":{},"settings":{"quickLaunch":{"hotkey":"Alt+Space","includeRecentFolders":true,"includeFrequentFolders":true,"includeOpenWindows":true,"includeBookmarks":true,"includeBrowserHistory":true,"includeApps":true,"includeEverything":true,"searchPaths":false,"editorCommand":"code","visibleResults":12,"monitor":"primary","azureDevops":{"enabled":false,"projects":[]}},"startWithWindows":false},"items":[{"type":"submenu","name":"My Special Folders","items":[{"type":"specialFolder","name":"Desktop","knownFolder":"Desktop"},{"type":"specialFolder","name":"Documents","knownFolder":"Documents"},{"type":"specialFolder","name":"Pictures","knownFolder":"Pictures"},{"type":"specialFolder","name":"Downloads","knownFolder":"Downloads"},{"type":"separator"},{"type":"shell","name":"This PC","target":"shell:MyComputerFolder"},{"type":"shell","name":"Network","target":"shell:NetworkPlacesFolder"},{"type":"shell","name":"All Control Panel Items","target":"shell:ControlPanelFolder"},{"type":"shell","name":"Recycle Bin","target":"shell:RecycleBinFolder"}]},{"type":"separator"},{"type":"folder","name":"Profile","path":"%USERPROFILE%"}]}
    """)!.AsObject();
}
