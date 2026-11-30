using Waypoint.Settings;

namespace Waypoint.Bookmarks.Tests.ViewModels;

public class ConfigStoreTests
{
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
            var expected = store.ReadDiskText();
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
