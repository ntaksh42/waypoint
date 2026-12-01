using Waypoint.Bookmarks.Core.Diagnostics;
using Waypoint.Bookmarks.Core.Editing;
using Waypoint.Bookmarks.Tests.Fakes;
using Waypoint.Settings.Bookmarks.ViewModels;

namespace Waypoint.Bookmarks.Tests.ViewModels;

public class BookmarkRefreshReconnectTests
{
    [Fact]
    public async Task A_failed_refresh_from_the_old_connection_does_not_disable_the_new_connection()
    {
        var connection = new FakeConnection(new FakeBookmarkGateway());
        var dialogs = new FakeDialogs();
        var vm = new BookmarkEditorViewModel(connection, dialogs, new FakeBackupService(),
            new FakeEdgeLauncher(), new ImmediateDispatcher(), NullLog.Instance);
        connection.Connect();

        var pendingRefresh = new TaskCompletionSource<BookmarkSnapshot>(TaskCreationOptions.RunContinuationsAsynchronously);
        connection.SnapshotRequest = _ => pendingRefresh.Task;
        var idle = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        vm.RefreshCommand.CanExecuteChanged += (_, _) =>
        {
            if (vm.RefreshCommand.CanExecute(null)) idle.TrySetResult();
        };

        Assert.True(vm.RefreshCommand.CanExecute(null));
        vm.RefreshCommand.Execute(null);
        Assert.False(vm.RefreshCommand.CanExecute(null));
        connection.Disconnect();
        connection.Connect();
        pendingRefresh.SetException(new IOException("The previous connection was closed."));
        await idle.Task.WaitAsync(TimeSpan.FromSeconds(5));

        Assert.True(vm.IsConnected);
        Assert.False(vm.IsReadOnly);
        Assert.Empty(dialogs.Warnings);
    }
}
