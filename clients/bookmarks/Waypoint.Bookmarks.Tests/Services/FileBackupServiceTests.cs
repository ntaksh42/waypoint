using System.IO;
using Waypoint.Bookmarks.Core.Diagnostics;
using Waypoint.Settings.Bookmarks.Services;

namespace Waypoint.Bookmarks.Tests.Services;

public sealed class FileBackupServiceTests
{
    [Fact]
    public void Rotation_counts_only_waypoint_snapshots_and_keeps_other_json_files()
    {
        var directory = Directory.CreateTempSubdirectory("waypoint-bookmark-rotation-");
        try
        {
            for (var i = 0; i < 30; i++)
                File.WriteAllText(Path.Combine(directory.FullName, $"20000101-010101-{i:D3}.json"), "{}");
            var export = Path.Combine(directory.FullName, "0-manual-export.json");
            var recovery = Path.Combine(directory.FullName, "saved-for-recovery.json");
            File.WriteAllText(export, "{\"saved\":1}");
            File.WriteAllText(recovery, "{\"saved\":2}");

            new FileBackupService(directory.FullName, NullLog.Instance).Save("{\"snapshot\":true}");

            Assert.Equal("{\"saved\":1}", File.ReadAllText(export));
            Assert.Equal("{\"saved\":2}", File.ReadAllText(recovery));
            Assert.Equal(32, directory.GetFiles("*.json").Length);
            Assert.False(File.Exists(Path.Combine(directory.FullName, "20000101-010101-000.json")));
            Assert.True(File.Exists(Path.Combine(directory.FullName, "20000101-010101-001.json")));
        }
        finally
        {
            foreach (var file in directory.GetFiles()) file.Delete();
            directory.Delete();
        }
    }
}
