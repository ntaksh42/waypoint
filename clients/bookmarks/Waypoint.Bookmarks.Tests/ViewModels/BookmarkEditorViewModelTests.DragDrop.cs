using Waypoint.Bookmarks.Tests.Fakes;

namespace Waypoint.Bookmarks.Tests.ViewModels;

public partial class BookmarkEditorViewModelTests
{
    [Fact]
    public async Task Dropping_rows_on_a_folder_moves_them()
    {
        await _vm.DropRowsAsync(_vm.DragConnectionEpoch, new[] { _mail }, Folder(_work));

        Assert.Contains("Mail", _store.ToTree().Find(_work)!.Children.Select(c => c.Title));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task Dropping_after_reconnecting_does_not_move_items_in_the_new_connection(bool dragFolder)
    {
        var epoch = _vm.DragConnectionEpoch;
        var draggedId = dragFolder ? _work : _docs;
        _connection.Disconnect();
        _connection.Connect();
        var target = Folder(_home);

        if (dragFolder)
        {
            Assert.False(_vm.CanDropFolder(epoch, draggedId, target));
            await _vm.DropFolderAsync(epoch, draggedId, target);
        }
        else
        {
            Assert.False(_vm.CanDropRows(epoch, target));
            await _vm.DropRowsAsync(epoch, new[] { draggedId }, target);
        }

        Assert.Equal(0, _connection.CommandCount);
    }

    [Fact]
    public void A_folder_cannot_be_dropped_on_itself_or_its_descendant()
    {
        var sub = _store.AddFolder(_work, "sub");
        _connection.Publish();
        var epoch = _vm.DragConnectionEpoch;

        Assert.False(_vm.CanDropFolder(epoch, _work, Folder(_work)));
        Assert.False(_vm.CanDropFolder(epoch, _work, Folder(sub)));
        Assert.True(_vm.CanDropFolder(epoch, sub, Folder(_home)));
        Assert.False(_vm.CanDropRows(epoch, _vm.FolderRoots.Single()));
        Assert.True(_vm.CanDropRows(epoch, Folder(_home)));
    }

    [Fact]
    public void Root_folders_cannot_be_dragged()
    {
        Assert.False(_vm.CanDragFolder(Folder(FakeBookmarkGateway.BarId)));
        Assert.True(_vm.CanDragFolder(Folder(_work)));
    }
}
