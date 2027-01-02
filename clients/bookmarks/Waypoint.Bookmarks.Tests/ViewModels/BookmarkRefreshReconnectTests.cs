using System.ComponentModel;
using Waypoint.Bookmarks.Core.Bookmarks;
using Waypoint.Bookmarks.Core.Diagnostics;
using Waypoint.Bookmarks.Core.Editing;
using Waypoint.Bookmarks.Tests.Fakes;
using Waypoint.Settings.Bookmarks.Services;
using Waypoint.Settings.Bookmarks.ViewModels;

namespace Waypoint.Bookmarks.Tests.ViewModels;

public class BookmarkRefreshReconnectTests
{
    [Fact]
    public async Task An_edit_started_before_reconnecting_cannot_change_the_new_profiles_bookmark()
    {
        var store = new FakeBookmarkGateway();
        var id = store.AddBookmark(FakeBookmarkGateway.BarId, "Old bookmark", "https://old.example.test/");
        var connection = new FakeConnection(store);
        var vm = new BookmarkEditorViewModel(connection, new FakeDialogs(), new FakeBackupService(),
            new FakeEdgeLauncher(), new ImmediateDispatcher(), NullLog.Instance);
        connection.Connect();
        var oldRow = Assert.Single(vm.Rows);

        connection.Disconnect();
        await store.UpdateAsync(id, "New bookmark", "https://new.example.test/");
        connection.Connect();
        await vm.CommitEditAsync(oldRow, isTitleColumn: true, "Old edit");

        var current = Assert.Single(store.ToTree().Bookmarks);
        Assert.Equal("New bookmark", current.Title);
        Assert.Equal("https://new.example.test/", current.Url);
    }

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

    [Fact]
    public void Confirming_delete_after_snapshot_change_on_same_connection_aborts_with_info()
    {
        var store = new FakeBookmarkGateway();
        var id = store.AddBookmark(FakeBookmarkGateway.BarId, "Target", "https://target.example.test/");
        var connection = new FakeConnection(store);
        var dialogs = new FakeDialogs();
        var vm = new BookmarkEditorViewModel(connection, dialogs, new FakeBackupService(),
            new FakeEdgeLauncher(), new ImmediateDispatcher(), NullLog.Instance);
        connection.Connect();
        vm.Rows.Single().IsSelected = true;

        dialogs.ConfirmCallback = () =>
        {
            store.AddBookmark(FakeBookmarkGateway.BarId, "Added externally", "https://added.example.test/");
            connection.Publish();
            return true;
        };

        vm.DeleteRowsCommand.Execute(null);

        Assert.Equal(0, connection.CommandCount);
        Assert.NotNull(store.ToTree().Find(id));
        Assert.Single(dialogs.Infos);
    }

    [Fact]
    public async Task Committing_edit_after_snapshot_change_on_same_connection_aborts_with_info()
    {
        var store = new FakeBookmarkGateway();
        var id = store.AddBookmark(FakeBookmarkGateway.BarId, "Original", "https://orig.example.test/");
        var connection = new FakeConnection(store);
        var dialogs = new FakeDialogs();
        var vm = new BookmarkEditorViewModel(connection, dialogs, new FakeBackupService(),
            new FakeEdgeLauncher(), new ImmediateDispatcher(), NullLog.Instance);
        connection.Connect();
        var oldRow = vm.Rows.Single();

        await store.UpdateAsync(id, "Changed externally", "https://changed.example.test/");
        connection.Publish();
        await vm.CommitEditAsync(oldRow, isTitleColumn: true, "Stale edit");

        Assert.Equal("Changed externally", store.ToTree().Find(id)!.Title);
        Assert.Single(dialogs.Infos);
    }

    [Fact]
    public void Reconnecting_saves_a_new_initial_backup_and_expands_new_root_folders()
    {
        var store = new FakeBookmarkGateway();
        store.AddBookmark(FakeBookmarkGateway.BarId, "First", "https://first.example.test/");
        var connection = new SwappableConnection(store.ToSnapshot());
        var backups = new FakeBackupService();
        var vm = new BookmarkEditorViewModel(connection, new FakeDialogs(), backups,
            new FakeEdgeLauncher(), new ImmediateDispatcher(), NullLog.Instance);
        connection.Connect();
        Assert.Single(backups.Saved);

        connection.Disconnect();
        var newRoot = new BookmarkNode("new-root", "Profile 2 Bar", null, "0", 0, Array.Empty<BookmarkNode>());
        connection.SetSnapshot(new BookmarkSnapshot(new BookmarkTree(new[] { newRoot }), "[]"));
        connection.Connect();

        Assert.Equal(2, backups.Saved.Count);
        var rootVm = vm.FolderRoots.Single().Children.Single();
        Assert.Equal("new-root", rootVm.Id);
        Assert.True(rootVm.IsExpanded);
    }

    private sealed class SwappableConnection(BookmarkSnapshot initial) : IBookmarkConnection
    {
        private BookmarkSnapshot _snapshot = initial;
        public bool IsConnected { get; private set; }
        public BookmarkSnapshot? LatestSnapshot => _snapshot;
        public int CommandCount => 0;
        public event Action<bool>? ConnectionChanged;
        public event Action<BookmarkSnapshot>? SnapshotReceived;
        public void SetSnapshot(BookmarkSnapshot snapshot) => _snapshot = snapshot;
        public void Connect()
        {
            IsConnected = true;
            ConnectionChanged?.Invoke(true);
            SnapshotReceived?.Invoke(_snapshot);
        }
        public void Disconnect()
        {
            IsConnected = false;
            ConnectionChanged?.Invoke(false);
        }
        public Task<BookmarkSnapshot> RequestSnapshotAsync(CancellationToken ct = default) => Task.FromResult(_snapshot);
        public IBookmarkGateway OpenEditGateway() => this;
        public Task UpdateAsync(string id, string? title, string? url) => throw new NotSupportedException();
        public Task MoveAsync(string id, string parentId, int? index) => throw new NotSupportedException();
        public Task RemoveAsync(string id, bool recursive) => throw new NotSupportedException();
        public Task<string> CreateAsync(string parentId, string title, string? url, int? index) => throw new NotSupportedException();
    }

    [Fact]
    public async Task Snapshots_during_cell_edit_are_deferred_until_editing_ends()
    {
        var store = new FakeBookmarkGateway();
        var id = store.AddBookmark(FakeBookmarkGateway.BarId, "Initial", "https://initial.example.test/");
        var connection = new FakeConnection(store);
        var vm = new BookmarkEditorViewModel(connection, new FakeDialogs(), new FakeBackupService(),
            new FakeEdgeLauncher(), new ImmediateDispatcher(), NullLog.Instance);
        connection.Connect();
        var originalRow = vm.Rows.Single();

        vm.BeginCellEdit();
        await store.UpdateAsync(id, "Updated", "https://updated.example.test/");
        connection.Publish();

        Assert.Same(originalRow, vm.Rows.Single());
        Assert.Equal("Initial", vm.Rows.Single().Title);

        vm.EndCellEdit();

        Assert.Equal("Updated", vm.Rows.Single().Title);
    }

    [Fact]
    public void Failed_delete_folder_preserves_the_selected_folder_scope()
    {
        var store = new FakeBookmarkGateway();
        var folderId = store.AddFolder(FakeBookmarkGateway.BarId, "KeepMe");
        store.AddBookmark(folderId, "Item", "https://item.example.test/");
        var connection = new FailingRemoveConnection(new FakeConnection(store));
        var dialogs = new FakeDialogs();
        var vm = new BookmarkEditorViewModel(connection, dialogs, new FakeBackupService(),
            new FakeEdgeLauncher(), new ImmediateDispatcher(), NullLog.Instance);
        connection.Inner.Connect();
        var folder = vm.FolderRoots.SelectMany(r => r.SelfAndDescendants()).First(f => f.Id == folderId);
        folder.IsSelected = true;

        vm.DeleteFolderCommand.Execute(null);

        Assert.Single(dialogs.Warnings);
        Assert.Equal(folderId, vm.SelectedFolder!.Id);
    }

    [Fact]
    public void Open_folder_and_open_url_errors_are_reported_instead_of_throwing()
    {
        var store = new FakeBookmarkGateway();
        store.AddBookmark(FakeBookmarkGateway.BarId, "Site", "https://example.test/");
        var connection = new FakeConnection(store);
        var dialogs = new ThrowingOpenDialogs();
        var vm = new BookmarkEditorViewModel(connection, dialogs, new FakeBackupService(),
            new FakeEdgeLauncher(), new ImmediateDispatcher(), NullLog.Instance);
        connection.Connect();
        vm.Rows.Single().IsSelected = true;

        vm.OpenBackupFolderCommand.Execute(null);
        vm.OpenUrlsCommand.Execute(null);

        Assert.Equal(2, dialogs.Warnings.Count);
    }

    private sealed class ThrowingOpenDialogs : IDialogService
    {
        public List<string> Warnings { get; } = new();
        public bool Confirm(string title, string message) => true;
        public void ShowInfo(string title, string message) { }
        public void ShowWarning(string title, string message) => Warnings.Add(message);
        public string? Ask(string title, string label, string initial) => null;
        public BookmarkNode? PickFolder(string title, BookmarkTree tree) => null;
        public ReplaceSpec? AskReplace(IReadOnlyList<BookmarkNode> targets, string scopeLabel) => null;
        public IReadOnlyList<BookmarkNode>? ReviewDuplicates(IReadOnlyList<DuplicateGroup> groups) => null;
        public void OpenUrl(string url) => throw new Win32Exception("url failed");
        public void OpenFolder(string path) => throw new IOException("folder failed");
    }

    private sealed class FailingRemoveConnection(FakeConnection inner) : IBookmarkConnection, IBookmarkGateway
    {
        public FakeConnection Inner => inner;
        public bool IsConnected => inner.IsConnected;
        public BookmarkSnapshot? LatestSnapshot => inner.LatestSnapshot;
        public int CommandCount => inner.CommandCount;
        public event Action<bool>? ConnectionChanged { add => inner.ConnectionChanged += value; remove => inner.ConnectionChanged -= value; }
        public event Action<BookmarkSnapshot>? SnapshotReceived { add => inner.SnapshotReceived += value; remove => inner.SnapshotReceived -= value; }
        public Task<BookmarkSnapshot> RequestSnapshotAsync(CancellationToken ct = default) => inner.RequestSnapshotAsync(ct);
        public IBookmarkGateway OpenEditGateway() => this;
        public Task UpdateAsync(string id, string? title, string? url) => inner.UpdateAsync(id, title, url);
        public Task MoveAsync(string id, string parentId, int? index) => inner.MoveAsync(id, parentId, index);
        public Task RemoveAsync(string id, bool recursive) => throw new IOException("remove failed");
        public Task<string> CreateAsync(string parentId, string title, string? url, int? index) => inner.CreateAsync(parentId, title, url, index);
    }
}
