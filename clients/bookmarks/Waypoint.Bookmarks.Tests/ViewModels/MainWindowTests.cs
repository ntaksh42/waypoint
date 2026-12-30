using System.Text.Json.Nodes;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using Waypoint.Settings;

namespace Waypoint.Bookmarks.Tests.ViewModels;

public class MainWindowTests
{
    private const string Config = """
        {
          "variables": { "PROJECTS": "C:\\projects" },
          "items": [
            { "type": "folder", "name": "First", "path": "C:\\first" },
            { "type": "submenu", "name": "Group", "items": [] },
            { "type": "folder", "name": "Last", "path": "C:\\last" }
          ]
        }
        """;

    [Fact]
    public Task An_item_added_after_renaming_its_group_is_kept() => WithWindow((window, store) =>
    {
        var renamed = store.Items[1]!.DeepClone().AsObject();
        renamed["name"] = "Renamed";
        window.ReplaceItem(1, renamed);

        SelectGroup(window, "Renamed");
        window.AddItem(new JsonObject { ["type"] = "folder", ["name"] = "Added", ["path"] = @"C:\added" });

        Assert.Equal("Added", store.Items[1]!["items"]![0]!["name"]!.GetValue<string>());
    });

    [Fact]
    public Task An_added_group_appears_in_the_tree_and_keeps_the_open_group_selected() => WithWindow((window, _) =>
    {
        SelectGroup(window, "Group");
        window.AddItem(new JsonObject { ["type"] = "submenu", ["name"] = "Child", ["items"] = new JsonArray() });

        var group = Assert.IsType<TreeViewItem>(Find<TreeView>(window, "MenuTree").SelectedItem);
        Assert.Equal("Group", group.Header);
        Assert.Equal("Child", Assert.IsType<TreeViewItem>(Assert.Single(group.Items)).Header);
    });

    [Fact]
    public Task The_open_group_stays_open_when_an_edit_hides_it_from_the_filtered_tree() => WithWindow((window, store) =>
    {
        Find<TextBox>(window, "MenuFilter").Text = "Group";
        var renamed = store.Items[1]!.DeepClone().AsObject();
        renamed["name"] = "Renamed";
        window.ReplaceItem(1, renamed);

        Assert.Empty(Find<TreeView>(window, "MenuTree").Items);
        Assert.Equal(3, Find<DataGrid>(window, "ItemsGrid").Items.Count);
        window.AddItem(new JsonObject { ["type"] = "folder", ["name"] = "Added", ["path"] = @"C:\added" });
        Assert.Equal("Added", store.Items[3]!["name"]!.GetValue<string>());
    });

    [Fact]
    public Task Hiding_the_open_group_does_not_leave_another_group_highlighted() => WithWindow((window, store) =>
    {
        SelectGroup(window, "Group");
        window.AddItem(new JsonObject { ["type"] = "submenu", ["name"] = "Match", ["items"] = new JsonArray() });
        Find<TextBox>(window, "MenuFilter").Text = "Ma";
        SelectGroup(window, "Group");
        window.ReplaceItem(0, new JsonObject { ["type"] = "submenu", ["name"] = "Other", ["items"] = new JsonArray() });

        Assert.Single(Find<TreeView>(window, "MenuTree").Items);
        Assert.Null(Find<TreeView>(window, "MenuTree").SelectedItem);
        window.AddItem(new JsonObject { ["type"] = "folder", ["name"] = "Added", ["path"] = @"C:\added" });
        Assert.Equal("Added", store.Items[1]!["items"]![1]!["name"]!.GetValue<string>());
    });

    [Fact]
    public Task Deleting_a_variable_row_marks_the_settings_as_unsaved() => WithWindow((window, _) =>
    {
        var grid = Find<DataGrid>(window, "VariablesGrid");
        grid.SelectedIndex = 0;

        DataGrid.DeleteCommand.Execute(null, grid);

        Assert.Empty(grid.Items);
        Assert.Equal("Unsaved changes", Find<TextBlock>(window, "StatusText").Text);
    });

    [Theory]
    [InlineData("EditorWorkspaces")]
    [InlineData("Apps")]
    [InlineData("PruneMissingItems")]
    public Task Changing_a_check_box_marks_the_settings_as_unsaved(string name) => WithWindow((window, _) =>
    {
        var box = Find<CheckBox>(window, name);
        box.IsChecked = box.IsChecked != true;

        Assert.Equal("Unsaved changes", Find<TextBlock>(window, "StatusText").Text);
    });

    [Theory]
    [InlineData(null, true)]
    [InlineData(true, true)]
    [InlineData(false, false)]
    public Task Automatic_removal_shows_the_saved_choice_and_saves_a_change(bool? saved, bool shown) => WithWindow((window, store) =>
    {
        var box = Find<CheckBox>(window, "PruneMissingItems");
        Assert.Equal(shown, box.IsChecked);

        box.IsChecked = !shown;
        window.ApplyControls();

        Assert.Equal(!shown, store.Settings["pruneMissingItems"]!.GetValue<bool>());
    }, saved is null ? "{}" : $$"""{ "pruneMissingItems": {{(saved.Value ? "true" : "false")}} }""");

    [Fact]
    public Task Item_shortcuts_do_nothing_on_other_tabs() => WithWindow((window, store) =>
    {
        Find<DataGrid>(window, "ItemsGrid").SelectedIndex = 0;
        Find<TabControl>(window, "RootTabs").SelectedIndex = 1;

        Assert.False(window.HandleShortcut(Key.D, ModifierKeys.Control));
        Assert.False(window.HandleShortcut(Key.C, ModifierKeys.Control));
        Assert.False(window.HandleShortcut(Key.V, ModifierKeys.Control));
        Assert.False(window.HandleShortcut(Key.Down, ModifierKeys.Alt));
        Assert.False(window.HandleShortcut(Key.Delete, ModifierKeys.None));

        Assert.Equal(3, store.Items.Count);
        Assert.Equal("First", store.Items[0]!["name"]!.GetValue<string>());
    });

    [Fact]
    public Task Search_shortcut_opens_the_favorites_tab_from_another_tab() => WithWindow((window, _) =>
    {
        var tabs = Find<TabControl>(window, "RootTabs");
        tabs.SelectedIndex = 1;

        Assert.True(window.HandleShortcut(Key.F, ModifierKeys.Control));
        Assert.Equal(0, tabs.SelectedIndex);
    });

    [Fact]
    public Task Alt_arrow_key_events_move_the_selected_item() => WithWindow((window, store) =>
    {
        Find<DataGrid>(window, "ItemsGrid").SelectedIndex = 0;

        // Alt を押している間、WPF は Key に System、SystemKey に実際のキーを入れる
        Assert.True(window.HandleShortcut(MainWindow.PressedKey(Key.System, Key.Down), ModifierKeys.Alt));

        Assert.Equal("First", store.Items[1]!["name"]!.GetValue<string>());
    });

    [Theory]
    [InlineData(Key.Down, new[] { 0, 1 }, "Last,First,Group")]
    [InlineData(Key.Up, new[] { 1, 2 }, "Group,Last,First")]
    public Task Moving_several_items_keeps_their_order_and_selection(Key key, int[] selected, string expected) => WithWindow((window, store) =>
    {
        var grid = Find<DataGrid>(window, "ItemsGrid");
        foreach (var index in selected) grid.SelectedItems.Add(grid.Items[index]);

        window.HandleShortcut(key, ModifierKeys.Alt);

        Assert.Equal(expected, string.Join(',', store.Items.Select(item => item!["name"]!.GetValue<string>())));
        Assert.Equal(["First", "Group", "Last"], grid.SelectedItems.Cast<ItemRow>().Select(row => row.Name)
            .Append(expected.Split(',')[key == Key.Down ? 0 : 2]).Order());
    });

    private static T Find<T>(Window window, string name) where T : class => Assert.IsAssignableFrom<T>(window.FindName(name));

    private static void SelectGroup(Window window, string name)
    {
        var root = Assert.IsType<TreeViewItem>(Assert.Single(Find<TreeView>(window, "MenuTree").Items));
        root.Items.OfType<TreeViewItem>().Single(item => Equals(item.Header, name)).IsSelected = true;
    }

    private static async Task WithWindow(Action<MainWindow, ConfigStore> test, string settings = "{}")
    {
        var root = Directory.CreateTempSubdirectory("waypoint-settings-");
        try
        {
            var path = Path.Combine(root.FullName, "config.json");
            File.WriteAllText(path, Config);
            File.WriteAllText(Path.Combine(root.FullName, "shared.json"), settings);
            var complete = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            var thread = new Thread(() =>
            {
                try
                {
                    // 閉じると未保存の確認が出るので、表示も Close もしない
                    var store = new ConfigStore(path);
                    var window = new MainWindow(store);
                    // 表示していない TabControl は先頭のタブを自動では選ばない
                    Find<TabControl>(window, "RootTabs").SelectedIndex = 0;
                    test(window, store);
                    complete.TrySetResult();
                }
                catch (Exception error) { complete.TrySetException(error); }
            }) { IsBackground = true };
            thread.SetApartmentState(ApartmentState.STA);
            thread.Start();
            await complete.Task.WaitAsync(TimeSpan.FromSeconds(30));
        }
        finally
        {
            root.Delete(recursive: true);
        }
    }
}
