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

    [Fact]
    public void MoveItems_reorders_single_and_multiple_json_nodes_without_parent_conflicts()
    {
        var singleUp = JsonNode.Parse("""["a","b","c"]""")!.AsArray();
        MainWindow.MoveItems(singleUp, [2], -1);
        Assert.Equal(["a", "c", "b"], singleUp.Select(node => node!.GetValue<string>()));

        var singleDown = JsonNode.Parse("""["a","b","c"]""")!.AsArray();
        MainWindow.MoveItems(singleDown, [0], 1);
        Assert.Equal(["b", "a", "c"], singleDown.Select(node => node!.GetValue<string>()));

        var multiContiguousUp = JsonNode.Parse("""["a","b","c","d"]""")!.AsArray();
        MainWindow.MoveItems(multiContiguousUp, [1, 2], -1);
        Assert.Equal(["b", "c", "a", "d"], multiContiguousUp.Select(node => node!.GetValue<string>()));

        var multiContiguousDown = JsonNode.Parse("""["a","b","c","d"]""")!.AsArray();
        MainWindow.MoveItems(multiContiguousDown, [1, 2], 1);
        Assert.Equal(["a", "d", "b", "c"], multiContiguousDown.Select(node => node!.GetValue<string>()));

        var multiDisjointUp = JsonNode.Parse("""["a","b","c","d"]""")!.AsArray();
        MainWindow.MoveItems(multiDisjointUp, [1, 3], -1);
        Assert.Equal(["b", "a", "d", "c"], multiDisjointUp.Select(node => node!.GetValue<string>()));

        var multiDisjointDown = JsonNode.Parse("""["a","b","c","d"]""")!.AsArray();
        MainWindow.MoveItems(multiDisjointDown, [0, 2], 1);
        Assert.Equal(["b", "a", "d", "c"], multiDisjointDown.Select(node => node!.GetValue<string>()));
    }

    [Fact]
    public void MoveItems_skips_boundary_noops_without_colliding_indices()
    {
        var topBlocked = JsonNode.Parse("""["a","b","c"]""")!.AsArray();
        MainWindow.MoveItems(topBlocked, [0, 1], -1);
        Assert.Equal(["a", "b", "c"], topBlocked.Select(node => node!.GetValue<string>()));

        var bottomBlocked = JsonNode.Parse("""["a","b","c"]""")!.AsArray();
        MainWindow.MoveItems(bottomBlocked, [1, 2], 1);
        Assert.Equal(["a", "b", "c"], bottomBlocked.Select(node => node!.GetValue<string>()));

        var topPartial = JsonNode.Parse("""["a","b","c"]""")!.AsArray();
        MainWindow.MoveItems(topPartial, [0, 2], -1);
        Assert.Equal(["a", "c", "b"], topPartial.Select(node => node!.GetValue<string>()));

        var bottomPartial = JsonNode.Parse("""["a","b","c"]""")!.AsArray();
        MainWindow.MoveItems(bottomPartial, [0, 2], 1);
        Assert.Equal(["b", "a", "c"], bottomPartial.Select(node => node!.GetValue<string>()));
    }

    [Fact]
    public void KnownFolders_matches_rust_known_folder_names()
    {
        Assert.Equal(
            [
                "Desktop",
                "Documents",
                "Downloads",
                "Music",
                "Pictures",
                "Videos",
                "Profile",
                "Favorites",
                "Public",
                "RoamingAppData",
                "LocalAppData",
                "ProgramData",
                "ProgramFiles",
                "Windows",
            ],
            ItemEditorWindow.KnownFolders);
    }

    [Fact]
    public void BuildSeparatorItem_handles_clearing_adding_renaming_and_new_unnamed()
    {
        var named = JsonNode.Parse("""{"type":"separator","name":"Heading"}""")!.AsObject();
        var cleared = ItemEditorWindow.BuildSeparatorItem(named, "   ");
        Assert.Equal("separator", cleared["type"]?.GetValue<string>());
        Assert.False(cleared.ContainsKey("name"));
        Assert.Equal("Heading", named["name"]?.GetValue<string>());

        var clearedEmpty = ItemEditorWindow.BuildSeparatorItem(named, "");
        Assert.False(clearedEmpty.ContainsKey("name"));

        var unnamed = JsonNode.Parse("""{"type":"separator"}""")!.AsObject();
        var added = ItemEditorWindow.BuildSeparatorItem(unnamed, "  Section  ");
        Assert.Equal("Section", added["name"]?.GetValue<string>());

        var renamed = ItemEditorWindow.BuildSeparatorItem(named, "  Updated  ");
        Assert.Equal("Updated", renamed["name"]?.GetValue<string>());

        var created = ItemEditorWindow.BuildSeparatorItem(null, "  ");
        Assert.Equal("separator", created["type"]?.GetValue<string>());
        Assert.False(created.ContainsKey("name"));
    }
}
