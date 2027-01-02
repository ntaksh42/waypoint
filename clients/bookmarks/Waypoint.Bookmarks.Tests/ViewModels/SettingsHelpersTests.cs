using System.Text.Json.Nodes;
using Waypoint.Settings;

namespace Waypoint.Bookmarks.Tests.ViewModels;

public class SettingsHelpersTests
{
    [Fact]
    public void LinesToArray_splits_commas_only_when_requested_and_drops_empty_entries()
    {
        var aliases = MainWindow.LinesToArray(" api,  web \r\n , \n mobile ", splitCommas: true);
        Assert.Equal(["api", "web", "mobile"], aliases.Select(node => node!.GetValue<string>()));

        var repos = MainWindow.LinesToArray("Repo, One\r\n   \nRepo, Two\n", splitCommas: false);
        Assert.Equal(["Repo, One", "Repo, Two"], repos.Select(node => node!.GetValue<string>()));
    }

    [Theory]
    [InlineData(null, "Desktop")]
    [InlineData("", "Desktop")]
    [InlineData("  downloads ", "Downloads")]
    [InlineData("appdata", "RoamingAppData")]
    [InlineData("APPDATA", "RoamingAppData")]
    [InlineData("SavedGames", "SavedGames")]
    public void NormalizeKnownFolder_matches_case_insensitively_maps_appdata_and_preserves_unknown(string? raw, string expected)
    {
        Assert.Equal(expected, ItemEditorWindow.NormalizeKnownFolder(raw));
    }

    [Fact]
    public void ItemsAt_validates_bounds_and_submenu_type()
    {
        var root = JsonNode.Parse("""
            [
              {"type":"folder","name":"Docs","path":"C:\\Docs"},
              {"type":"submenu","name":"Group","items":[{"type":"folder","name":"Nested","path":"C:\\Nested"}]}
            ]
            """)!.AsArray();

        Assert.Same(root, MainWindow.ItemsAt(root, []));
        Assert.Same(root[1]!["items"]!.AsArray(), MainWindow.ItemsAt(root, [1]));
        Assert.Null(MainWindow.ItemsAt(root, [-1]));
        Assert.Null(MainWindow.ItemsAt(root, [2]));
        Assert.Null(MainWindow.ItemsAt(root, [0]));
        Assert.Null(MainWindow.ItemsAt(root, [1, 5]));
    }

    [Fact]
    public void ResolveSearchSourceOrder_preserves_unknown_entries_without_duplicates()
    {
        var saved = JsonNode.Parse("""["apps","futureSource","apps","futureSource","bookmarks"]""")!.AsArray();
        var (known, unknown) = MainWindow.ResolveSearchSourceOrder(saved);

        Assert.Equal("apps", known[0]);
        Assert.Equal("bookmarks", known[1]);
        Assert.Equal(["futureSource"], unknown);
        Assert.Contains("windows", known);
    }

    [Fact]
    public void ResolveListSections_preserves_unknown_entries_without_duplicates()
    {
        var saved = JsonNode.Parse("""["folders","futureSection","folders","futureSection"]""")!.AsArray();
        var (known, unknown) = MainWindow.ResolveListSections(saved);

        Assert.Equal(("folders", true), known[0]);
        Assert.Contains(("recent", false), known);
        Assert.Equal(["futureSection"], unknown);
    }
}
