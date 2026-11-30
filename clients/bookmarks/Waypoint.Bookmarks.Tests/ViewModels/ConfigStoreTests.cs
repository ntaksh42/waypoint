using Waypoint.Settings;

namespace Waypoint.Bookmarks.Tests.ViewModels;

public class ConfigStoreTests
{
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
}
