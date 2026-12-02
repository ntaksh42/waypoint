using System.Text.Json.Nodes;
using System.Windows;
using System.Windows.Controls;
using Waypoint.Settings;

namespace Waypoint.Bookmarks.Tests.ViewModels;

public class FolderImportWindowTests
{
    [Fact]
    public void Importing_subfolders_preserves_the_original_folders_settings()
    {
        var folder = JsonNode.Parse("""
            {
              "type": "folder",
              "name": "Project",
              "path": "{Workspace}",
              "open": "reuse",
              "icon": "%TEMP%\\project.ico",
              "showBranch": true,
              "futureOption": true
            }
            """)!.AsObject();
        var original = folder.DeepClone();
        var child = new JsonObject { ["type"] = "folder", ["name"] = "Child", ["path"] = @"C:\child" };

        MainWindow.ConvertFolderToSubmenu(folder, [child]);

        Assert.Equal("submenu", folder["type"]!.GetValue<string>());
        Assert.Equal("Project", folder["name"]!.GetValue<string>());
        var items = folder["items"]!.AsArray();
        Assert.True(JsonNode.DeepEquals(original, items[0]));
        Assert.Same(child, items[1]);
        Assert.False(folder.ContainsKey("showBranch"));
    }

    [Fact]
    public async Task Subfolders_dialog_resolves_environment_variables_in_a_saved_path()
    {
        var complete = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var thread = new Thread(() =>
        {
            try
            {
                var window = new FolderImportWindow("%TEMP%");
                try
                {
                    var input = (TextBox)window.FindName("RootPath");
                    Assert.Equal(Environment.GetEnvironmentVariable("TEMP"), input.Text);
                }
                finally { window.Close(); }
                complete.TrySetResult();
            }
            catch (Exception error) { complete.TrySetException(error); }
        }) { IsBackground = true };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        await complete.Task.WaitAsync(TimeSpan.FromSeconds(10));
    }

    [Fact]
    public void Resolving_a_saved_import_path_uses_user_variables_before_environment_variables()
    {
        static string? FindVariable(string name) => name == "Workspace" ? @"%TEMP%\Project 90%%" : null;
        Assert.Equal(
            $@"{Environment.GetEnvironmentVariable("TEMP")}\Project 90%\Child",
            FolderImportWindow.ResolveConfiguredPath(@"{Workspace}\Child", FindVariable));
        Assert.Null(FolderImportWindow.ResolveConfiguredPath(@"{Missing}\Child", FindVariable));
        Assert.Null(FolderImportWindow.ResolveConfiguredPath(@"C:\Incomplete%", FindVariable));
    }

    [Fact]
    public void Importing_folder_names_with_percent_signs_preserves_the_literal_paths()
    {
        var root = new FolderImportNode("Coverage", @"C:\Coverage 90%");
        var child = new FolderImportNode("Literal", @"C:\Coverage 90%\%TEMP%");
        root.Children.Add(child);

        var items = root.ToItem()!["items"]!.AsArray();
        Assert.Equal(root.Path, FolderImportWindow.ResolveConfiguredPath(items[0]!["path"]!.GetValue<string>(), null));
        Assert.Equal(child.Path, FolderImportWindow.ResolveConfiguredPath(items[1]!["path"]!.GetValue<string>(), null));
    }

    [Fact]
    public void Importing_folders_keeps_literal_braces_instead_of_resolving_them_as_variables()
    {
        var folder = new FolderImportNode("Draft", @"C:\{Project}\Draft{ 90%");
        var saved = folder.ToItem()!["path"]!.GetValue<string>();

        Assert.Equal(folder.Path, FolderImportWindow.ResolveConfiguredPath(saved, name => name == "Project" ? "Another folder" : null));
    }

    [Fact]
    public void Importing_a_relative_folder_saves_absolute_paths()
    {
        var relative = $"waypoint-import-{Guid.NewGuid():N}";
        var root = Path.GetFullPath(relative);
        var child = Path.Combine(root, "Child");
        Directory.CreateDirectory(child);
        try
        {
            var items = FolderImportNode.Scan(relative, 1).ToItem()!["items"]!.AsArray();

            Assert.Equal(root, items[0]!["path"]!.GetValue<string>());
            Assert.Equal(child, items[1]!["path"]!.GetValue<string>());
        }
        finally
        {
            Directory.Delete(child);
            Directory.Delete(root);
        }
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task Changing_the_import_parameters_invalidates_the_preview(bool changePath)
    {
        var root = Directory.CreateTempSubdirectory("waypoint-import-");
        var another = root.CreateSubdirectory("another");
        try
        {
            var complete = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            var thread = new Thread(() =>
            {
                try
                {
                    var window = new FolderImportWindow();
                    var path = (TextBox)window.FindName("RootPath");
                    var depth = (ComboBox)window.FindName("Depth");
                    var preview = (Button)window.FindName("PreviewButton");
                    var import = (Button)window.FindName("ImportButton");
                    var tree = (TreeView)window.FindName("PreviewTree");
                    try
                    {
                        path.Text = root.FullName;
                        preview.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
                        Assert.True(import.IsEnabled);
                        Assert.NotNull(tree.ItemsSource);

                        if (changePath) path.Text = another.FullName;
                        else depth.SelectedIndex++;

                        Assert.False(import.IsEnabled);
                        Assert.Null(tree.ItemsSource);
                    }
                    finally
                    {
                        window.Close();
                    }
                    complete.TrySetResult();
                }
                catch (Exception e) { complete.TrySetException(e); }
            }) { IsBackground = true };
            thread.SetApartmentState(ApartmentState.STA);
            thread.Start();
            await complete.Task.WaitAsync(TimeSpan.FromSeconds(10));
        }
        finally
        {
            root.Delete(recursive: true);
        }
    }
}
