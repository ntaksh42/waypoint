using System.Globalization;
using System.IO;
using Waypoint.Bookmarks.Core.Diagnostics;
using Waypoint.Settings.Bookmarks.Services;

namespace Waypoint.Bookmarks.Tests.Services;

public sealed class FileBackupServiceTests
{
    [Fact]
    public void Snapshots_written_at_the_same_time_keep_the_newest_thirty()
    {
        var directory = Directory.CreateTempSubdirectory("waypoint-bookmark-collision-");
        try
        {
            var clock = new FixedClock(new DateTimeOffset(2026, 12, 2, 13, 1, 2, TimeSpan.Zero));
            var service = new FileBackupService(directory.FullName, NullLog.Instance, clock);
            for (var index = 1; index <= 32; index++)
                service.Save($"{{\"snapshot\":{index}}}");

            var payloads = directory.GetFiles("*.json").Select(file => File.ReadAllText(file.FullName)).Order();
            var expected = Enumerable.Range(3, 30).Select(index => $"{{\"snapshot\":{index}}}").Order();
            Assert.Equal(expected, payloads);
        }
        finally
        {
            foreach (var file in directory.GetFiles()) file.Delete();
            directory.Delete();
        }
    }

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

    [Fact]
    public void Rotation_keeps_the_new_backup_when_daylight_saving_time_ends()
    {
        var directory = Directory.CreateTempSubdirectory("waypoint-bookmark-dst-");
        try
        {
            var timeZone = TimeZoneInfo.FindSystemTimeZoneById("Eastern Standard Time");
            var before = new FixedClock(new DateTimeOffset(2026, 11, 1, 5, 59, 0, TimeSpan.Zero), timeZone);
            var after = new FixedClock(new DateTimeOffset(2026, 11, 1, 6, 0, 0, TimeSpan.Zero), timeZone);
            Assert.True(before.GetLocalNow().DateTime > after.GetLocalNow().DateTime);

            var service = new FileBackupService(directory.FullName, NullLog.Instance, before);
            for (var index = 1; index <= 30; index++)
                service.Save($"{{\"snapshot\":{index}}}");
            foreach (var previous in directory.GetFiles("*.json"))
                previous.CreationTimeUtc = directory.CreationTimeUtc.AddSeconds(-1);
            new FileBackupService(directory.FullName, NullLog.Instance, after).Save("{\"snapshot\":31}");

            var payloads = directory.GetFiles("*.json").Select(file => File.ReadAllText(file.FullName)).ToList();
            Assert.Equal(30, payloads.Count);
            Assert.Contains("{\"snapshot\":31}", payloads);
            Assert.DoesNotContain("{\"snapshot\":1}", payloads);
        }
        finally
        {
            foreach (var file in directory.GetFiles()) file.Delete();
            directory.Delete();
        }
    }

    [Fact]
    public void Snapshot_filenames_use_the_same_calendar_as_rotation()
    {
        var directory = Directory.CreateTempSubdirectory("waypoint-bookmark-culture-");
        var previousCulture = CultureInfo.CurrentCulture;
        try
        {
            var hebrew = (CultureInfo)CultureInfo.GetCultureInfo("he-IL").Clone();
            hebrew.DateTimeFormat.Calendar = new HebrewCalendar();
            CultureInfo.CurrentCulture = hebrew;
            var clock = new FixedClock(new DateTimeOffset(2026, 12, 2, 13, 1, 2, TimeSpan.Zero));
            new FileBackupService(directory.FullName, NullLog.Instance, clock).Save("{\"saved\":true}");

            var backup = Assert.Single(directory.GetFiles("*.json"));
            Assert.Equal("20261202-130102-000.json", backup.Name);
            Assert.Equal("{\"saved\":true}", File.ReadAllText(backup.FullName));
        }
        finally
        {
            CultureInfo.CurrentCulture = previousCulture;
            foreach (var file in directory.GetFiles()) file.Delete();
            directory.Delete();
        }
    }

    private sealed class FixedClock(DateTimeOffset now, TimeZoneInfo? timeZone = null) : TimeProvider
    {
        public override DateTimeOffset GetUtcNow() => now;
        public override TimeZoneInfo LocalTimeZone => timeZone ?? TimeZoneInfo.Utc;
    }
}
