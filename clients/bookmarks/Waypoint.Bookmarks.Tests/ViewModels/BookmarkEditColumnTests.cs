using System.Windows.Controls;
using System.Windows.Data;
using Waypoint.Settings.Bookmarks.ViewModels;
using Waypoint.Settings.Bookmarks.Views;

namespace Waypoint.Bookmarks.Tests.ViewModels;

public class BookmarkEditColumnTests
{
    [Fact]
    public async Task Reordering_columns_does_not_change_the_bookmark_field_they_edit()
    {
        var finished = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var thread = new Thread(() =>
        {
            try
            {
                var grid = new DataGrid();
                var name = new DataGridTextColumn { Binding = new Binding(nameof(RowViewModel.Title)) };
                var url = new DataGridTextColumn { Binding = new Binding(nameof(RowViewModel.Url)) };
                var folder = new DataGridTextColumn { Binding = new Binding(nameof(RowViewModel.FolderPath)), IsReadOnly = true };
                grid.Columns.Add(name);
                grid.Columns.Add(url);
                grid.Columns.Add(folder);
                Assert.True(grid.CanUserReorderColumns);
                url.DisplayIndex = 0;

                Assert.Equal(1, name.DisplayIndex);
                Assert.Equal(true, BookmarkEditorWindow.ColumnEditsTitle(name));
                Assert.Equal(false, BookmarkEditorWindow.ColumnEditsTitle(url));
                Assert.Null(BookmarkEditorWindow.ColumnEditsTitle(folder));
                finished.TrySetResult();
            }
            catch (Exception error) { finished.TrySetException(error); }
        }) { IsBackground = true };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        await finished.Task.WaitAsync(TimeSpan.FromSeconds(10));
    }
}
