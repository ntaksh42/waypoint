using System.Windows.Controls;
using System.Windows.Data;
using System.Windows.Input;
using Waypoint.Bookmarks.Core.Bookmarks;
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

    [Theory]
    [InlineData(Key.Delete, ModifierKeys.None, false, true)]
    [InlineData(Key.Delete, ModifierKeys.None, true, false)]
    [InlineData(Key.Delete, ModifierKeys.Control, false, false)]
    [InlineData(Key.Back, ModifierKeys.None, false, false)]
    public void Delete_key_only_deletes_rows_outside_text_box_editing(Key key, ModifierKeys modifiers,
        bool editingTextBox, bool expected)
    {
        Assert.Equal(expected, BookmarkEditorWindow.ShouldHandleDeleteKey(key, modifiers, editingTextBox));
    }

    [Fact]
    public void Folder_picker_preserves_distinct_folders_that_share_the_same_path()
    {
        var first = new BookmarkNode("f1", "Same", null, "1", 0, Array.Empty<BookmarkNode>());
        var second = new BookmarkNode("f2", "Same", null, "1", 1, Array.Empty<BookmarkNode>());
        var root = new BookmarkNode("1", "Bar", null, "0", 0, new[] { first, second });
        var tree = new BookmarkTree(new[] { root });

        var items = FolderPickerDialog.BuildItems(tree);
        var duplicates = FolderPickerDialog.FilterItems(items, "Bar / Same");

        Assert.Equal(2, duplicates.Count);
        Assert.Equal("f1", FolderPickerDialog.SelectedFolderOf(duplicates[0])!.Id);
        Assert.Equal("f2", FolderPickerDialog.SelectedFolderOf(duplicates[1])!.Id);
    }
}
