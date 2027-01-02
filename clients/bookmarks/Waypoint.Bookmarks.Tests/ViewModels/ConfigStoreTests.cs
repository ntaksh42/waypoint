using Waypoint.Settings;

namespace Waypoint.Bookmarks.Tests.ViewModels;

public class ConfigStoreTests
{
    [Fact]
    public void Saving_reports_when_shared_settings_could_not_be_written_and_can_be_retried()
    {
        var root = Directory.CreateTempSubdirectory("waypoint-settings-");
        try
        {
            var path = Path.Combine(root.FullName, "config.json");
            var shared = Path.Combine(root.FullName, "shared.json");
            File.WriteAllText(path, "{}");
            File.WriteAllText(shared, """{"quickLaunch":{"visibleResults":12}}""");
            var store = new ConfigStore(path);
            store.Load();
            using (File.Open(shared, FileMode.Open, FileAccess.Read, FileShare.Read))
            {
                Assert.True(store.Save(store.ReadDiskVersion()));
                store.Settings["quickLaunch"]!["visibleResults"] = 22;
                Assert.False(store.Save(store.ReadDiskVersion()));
                Assert.Contains("12", File.ReadAllText(shared), StringComparison.Ordinal);
            }

            Assert.False(store.ChangedOnDisk(store.ReadDiskVersion()));
            Assert.True(store.Save(store.ReadDiskVersion()));
            Assert.Contains("22", File.ReadAllText(shared), StringComparison.Ordinal);
        }
        finally
        {
            root.Delete(recursive: true);
        }
    }

    [Fact]
    public void An_external_change_to_shared_settings_is_detected_and_preserved()
    {
        var root = Directory.CreateTempSubdirectory("waypoint-settings-");
        try
        {
            var path = Path.Combine(root.FullName, "config.json");
            var shared = Path.Combine(root.FullName, "shared.json");
            File.WriteAllText(path, "{}");
            File.WriteAllText(shared, """{"quickLaunch":{"visibleResults":12}}""");
            var store = new ConfigStore(path);
            store.Load();
            var expected = store.ReadDiskVersion();
            const string newest = """{"quickLaunch":{"visibleResults":22}}""";
            File.WriteAllText(shared, newest);

            Assert.True(store.ChangedOnDisk(store.ReadDiskVersion()));
            Assert.Throws<IOException>(() => store.Save(expected));
            Assert.Equal(newest, File.ReadAllText(shared));
            Assert.Equal("{}", File.ReadAllText(path));
        }
        finally
        {
            root.Delete(recursive: true);
        }
    }

    [Fact]
    public void An_external_save_after_the_overwrite_check_is_preserved()
    {
        var root = Directory.CreateTempSubdirectory("waypoint-settings-");
        try
        {
            var path = Path.Combine(root.FullName, "config.json");
            File.WriteAllText(path, "{}");
            var store = new ConfigStore(path);
            store.Load();
            var expected = store.ReadDiskVersion();
            const string newest = """{"variables":{"Project":"new"}}""";
            File.WriteAllText(path, newest);

            Assert.Throws<IOException>(() => store.Save(expected));
            Assert.Equal(newest, File.ReadAllText(path));
        }
        finally
        {
            root.Delete(recursive: true);
        }
    }

    [Fact]
    public void Tray_is_not_notified_when_shared_settings_write_fails()
    {
        var root = Directory.CreateTempSubdirectory("waypoint-settings-");
        try
        {
            var path = Path.Combine(root.FullName, "config.json");
            var shared = Path.Combine(root.FullName, "shared.json");
            File.WriteAllText(path, "{}");
            File.WriteAllText(shared, """{"quickLaunch":{"visibleResults":12}}""");
            var notifications = 0;
            var store = new ConfigStore(path, notifyTray: true, notifyReload: () => notifications++);
            store.Load();

            using (File.Open(shared, FileMode.Open, FileAccess.Read, FileShare.Read))
            {
                store.Settings["quickLaunch"]!["visibleResults"] = 20;
                Assert.False(store.Save(store.ReadDiskVersion()));
                Assert.Equal(0, notifications);
            }

            Assert.True(store.Save(store.ReadDiskVersion()));
            Assert.Equal(1, notifications);
        }
        finally
        {
            root.Delete(recursive: true);
        }
    }

    [Fact]
    public void Load_throws_when_missing_config_reseed_cannot_update_shared_settings()
    {
        var root = Directory.CreateTempSubdirectory("waypoint-settings-");
        try
        {
            var path = Path.Combine(root.FullName, "config.json");
            var shared = Path.Combine(root.FullName, "shared.json");
            File.WriteAllText(shared, "{}");
            var store = new ConfigStore(path);

            using (File.Open(shared, FileMode.Open, FileAccess.Read, FileShare.Read))
            {
                Assert.Throws<IOException>(() => store.Load());
            }

            Assert.True(File.Exists(path));
        }
        finally
        {
            root.Delete(recursive: true);
        }
    }
}
