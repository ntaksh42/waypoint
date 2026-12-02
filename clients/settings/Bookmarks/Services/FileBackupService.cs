using System.Globalization;
using System.IO;
using System.Text.RegularExpressions;
using Waypoint.Bookmarks.Core.Diagnostics;

namespace Waypoint.Settings.Bookmarks.Services;

/// <summary>スナップショットを時刻付きの JSON ファイルとして保存し、新しい <see cref="KeepCount"/> 件だけ残す。</summary>
internal sealed class FileBackupService : IBackupService
{
    private const int KeepCount = 30;
    private static readonly Regex SnapshotName = new(
        @"\A[0-9]{8}-[0-9]{6}-[0-9]{3}(?:-[0-9]{9})?\.json\z",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);

    private readonly ILog _log;
    private readonly TimeProvider _clock;

    public FileBackupService(string directory, ILog log, TimeProvider? clock = null)
    {
        Directory = directory;
        _log = log;
        _clock = clock ?? TimeProvider.System;
    }

    public string Directory { get; }

    public void Save(string json)
    {
        try
        {
            System.IO.Directory.CreateDirectory(Directory);
            WriteSnapshot(json);
            foreach (var old in new DirectoryInfo(Directory).EnumerateFiles("*.json")
                .Where(file => SnapshotName.IsMatch(file.Name))
                // ファイル名は現地時刻なので、夏時間の終了時には作成順と一致しない。
                .OrderByDescending(file => file.CreationTimeUtc)
                .ThenByDescending(file => Path.GetFileNameWithoutExtension(file.Name), StringComparer.Ordinal)
                .Skip(KeepCount))
                old.Delete();
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            _log.Error("backup failed: " + e.Message);
        }
    }

    private void WriteSnapshot(string json)
    {
        var timestamp = _clock.GetLocalNow().ToString("yyyyMMdd-HHmmss-fff", CultureInfo.InvariantCulture);
        var sequence = 0;
        // 古い連番が整理で消えていても、新しいスナップショットには続きの番号を使う。
        foreach (var previous in new DirectoryInfo(Directory).EnumerateFiles($"{timestamp}-*.json"))
        {
            if (!SnapshotName.IsMatch(previous.Name)) continue;
            var name = Path.GetFileNameWithoutExtension(previous.Name);
            if (int.TryParse(name.AsSpan(timestamp.Length + 1), NumberStyles.None, CultureInfo.InvariantCulture, out var last))
                sequence = Math.Max(sequence, last + 1);
        }

        for (; ; sequence++)
        {
            var name = sequence == 0 ? timestamp : string.Create(CultureInfo.InvariantCulture, $"{timestamp}-{sequence:D9}");
            var path = Path.Combine(Directory, name + ".json");
            FileStream stream;
            try { stream = File.Open(path, FileMode.CreateNew, FileAccess.Write); }
            catch (IOException) when (File.Exists(path)) { continue; }

            using (stream)
            using (var writer = new StreamWriter(stream))
                writer.Write(json);
            return;
        }
    }
}
