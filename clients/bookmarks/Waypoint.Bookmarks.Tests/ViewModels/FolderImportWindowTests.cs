using System.Windows;
using System.Windows.Controls;
using Waypoint.Settings;

namespace Waypoint.Bookmarks.Tests.ViewModels;

public class FolderImportWindowTests
{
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
