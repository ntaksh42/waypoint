using System.IO;
using System.Collections.ObjectModel;
using Waypoint.Bookmarks.Core.Bookmarks;
using Waypoint.Bookmarks.Core.Diagnostics;
using Waypoint.Bookmarks.Core.Editing;
using Waypoint.Settings.Bookmarks.Services;

namespace Waypoint.Settings.Bookmarks.ViewModels;

/// <summary>メイン画面の状態と操作。WPF の型には依存しない (UI スレッドへの受け渡しは <see cref="IUiDispatcher"/> 経由)。</summary>
internal sealed partial class BookmarkEditorViewModel : ViewModelBase
{
    private const string AppTitle = "Edit Bookmarks";
    private const int MaxUndoEntries = 30;
    private const int MaxOpenUrls = 10;
    private static readonly TimeSpan _snapshotWait = TimeSpan.FromSeconds(3);

    private readonly IBookmarkConnection _connection;
    private readonly IDialogService _dialogs;
    private readonly IBackupService _backups;
    private readonly IEdgeLauncher _launcher;
    private readonly IUiDispatcher _ui;
    private readonly ILog _log;

    private readonly HashSet<string> _expandedFolderIds = new();
    private readonly List<UndoEntry> _undoStack = new();
    private Dictionary<string, string> _restoredIds = new();
    private readonly List<CommandBase> _commands = new();

    private BookmarkTree _tree = BookmarkTree.Empty;
    private BookmarkSnapshot? _displayedSnapshot;
    private BookmarkSnapshot? _pendingSnapshot;
    private bool _hasConnectionSnapshot;
    private bool _initialSnapshotHandled;
    private bool _isEditingCell;
    private int _connectionEpoch;
    private int _snapshotConnectionEpoch;
    private bool _isConnected;
    private bool _isBusy;
    private bool _isRebuilding;
    private bool _selectionUpdatePending;
    private int _selectedRowCount;
    private string? _scopeFolderId;
    private FolderViewModel? _selectedFolder;
    private string _searchText = "";
    private bool _duplicatesOnly;
    private bool _includeSubFolders = true;
    private string _statusText = "";
    private int _duplicateGroupCount;
    private int _totalBookmarkCount;
    private bool _showEmptyState;
    private string _emptyStateTitle = "";
    private string _emptyStateDetail = "";
    private bool _showLaunchEdgeInEmptyState;
    private bool _showClearFilterInEmptyState;

    public BookmarkEditorViewModel(IBookmarkConnection connection, IDialogService dialogs, IBackupService backups,
        IEdgeLauncher launcher, IUiDispatcher ui, ILog log)
    {
        _connection = connection;
        _dialogs = dialogs;
        _backups = backups;
        _launcher = launcher;
        _ui = ui;
        _log = log;

        LaunchEdgeCommand = Add(new RelayCommand(LaunchEdge, () => !IsConnected));
        RefreshCommand = AddAsync(
            () => RunExclusiveAsync(RefreshSnapshotAsync, requiresSnapshot: false),
            () => IsConnected && !IsBusy);
        UndoCommand = AddAsync(UndoAsync, () => CanEdit && _undoStack.Count > 0);
        NewFolderCommand = AddAsync(NewFolderAsync, () => CanEdit);
        RenameFolderCommand = AddAsync(RenameFolderAsync, () => CanEdit && SelectedFolder?.Node is { IsRoot: false });
        DeleteFolderCommand = AddAsync(DeleteFolderAsync, () => CanEdit && SelectedFolder?.Node is { IsRoot: false });
        SortFolderCommand = AddAsync(SortFolderAsync, () => CanEdit && SelectedFolder?.Node is not null);
        MoveRowsCommand = AddAsync(MoveSelectedRowsAsync, () => CanEdit && _selectedRowCount > 0);
        ReplaceCommand = AddAsync(ReplaceAsync, () => CanEdit && Rows.Count > 0);
        DeleteRowsCommand = AddAsync(DeleteSelectedRowsAsync, () => CanEdit && _selectedRowCount > 0);
        MoveUpCommand = AddAsync(() => NudgeAsync(-1), () => CanEdit && _selectedRowCount > 0);
        MoveDownCommand = AddAsync(() => NudgeAsync(1), () => CanEdit && _selectedRowCount > 0);
        RemoveDuplicatesCommand = AddAsync(RemoveDuplicatesAsync, () => CanEdit);
        OpenUrlsCommand = Add(new RelayCommand(OpenSelectedUrls, () => _selectedRowCount > 0));
        OpenBackupFolderCommand = Add(new RelayCommand(OpenBackupFolder));
        ClearFilterCommand = Add(new RelayCommand(ClearFilter));

        connection.ConnectionChanged += connected => ui.Post(() => OnConnectionChanged(connected));
        connection.SnapshotReceived += snapshot => ui.Post(() => OnSnapshot(snapshot));
        UpdateStatus();
    }

    // ---- 画面に出す状態 ----

    public ObservableCollection<FolderViewModel> FolderRoots { get; } = new();
    public ObservableCollection<RowViewModel> Rows { get; } = new();

    public bool IsConnected
    {
        get => _isConnected;
        private set
        {
            if (!SetProperty(ref _isConnected, value)) return;
            Raise(nameof(ConnectionText));
            OnEditabilityChanged();
        }
    }

    public string ConnectionText => IsConnected ? "● Connected to Edge" : "○ Not connected";

    public int DuplicateGroupCount
    {
        get => _duplicateGroupCount;
        private set
        {
            if (!SetProperty(ref _duplicateGroupCount, value)) return;
            Raise(nameof(HasDuplicates));
            Raise(nameof(DuplicatesButtonLabel));
        }
    }

    public bool HasDuplicates => _duplicateGroupCount > 0;

    public string DuplicatesButtonLabel => _duplicateGroupCount > 0
        ? $"Duplicates ({_duplicateGroupCount})"
        : "Duplicates";

    public int TotalBookmarkCount
    {
        get => _totalBookmarkCount;
        private set => SetProperty(ref _totalBookmarkCount, value);
    }

    public bool ShowEmptyState
    {
        get => _showEmptyState;
        private set => SetProperty(ref _showEmptyState, value);
    }

    public string EmptyStateTitle
    {
        get => _emptyStateTitle;
        private set => SetProperty(ref _emptyStateTitle, value);
    }

    public string EmptyStateDetail
    {
        get => _emptyStateDetail;
        private set => SetProperty(ref _emptyStateDetail, value);
    }

    public bool ShowLaunchEdgeInEmptyState
    {
        get => _showLaunchEdgeInEmptyState;
        private set => SetProperty(ref _showLaunchEdgeInEmptyState, value);
    }

    public bool ShowClearFilterInEmptyState
    {
        get => _showClearFilterInEmptyState;
        private set => SetProperty(ref _showClearFilterInEmptyState, value);
    }

    private bool IsBusy
    {
        get => _isBusy;
        set
        {
            if (!SetProperty(ref _isBusy, value)) return;
            OnEditabilityChanged();
        }
    }

    private bool CanEdit => IsConnected && !IsBusy && _hasConnectionSnapshot;

    /// <summary>一覧のセル編集を止めるとき true。</summary>
    public bool IsReadOnly => !CanEdit;

    public string StatusText
    {
        get => _statusText;
        private set => SetProperty(ref _statusText, value);
    }

    public string UndoLabel => _undoStack.Count > 0 ? $"Undo ({_undoStack[^1].Label})" : "Undo";

    public FolderViewModel? SelectedFolder
    {
        get => _selectedFolder;
        private set
        {
            if (!SetProperty(ref _selectedFolder, value)) return;
            RefreshCommands();
        }
    }

    public string SearchText
    {
        get => _searchText;
        set
        {
            if (SetProperty(ref _searchText, value)) RebuildRows();
        }
    }

    public bool DuplicatesOnly
    {
        get => _duplicatesOnly;
        set
        {
            if (SetProperty(ref _duplicatesOnly, value)) RebuildRows();
        }
    }

    public bool IncludeSubFolders
    {
        get => _includeSubFolders;
        set
        {
            if (SetProperty(ref _includeSubFolders, value)) RebuildRows();
        }
    }

    // ---- コマンド ----

    public CommandBase LaunchEdgeCommand { get; }
    public CommandBase RefreshCommand { get; }
    public CommandBase UndoCommand { get; }
    public CommandBase NewFolderCommand { get; }
    public CommandBase RenameFolderCommand { get; }
    public CommandBase DeleteFolderCommand { get; }
    public CommandBase SortFolderCommand { get; }
    public CommandBase MoveRowsCommand { get; }
    public CommandBase ReplaceCommand { get; }
    public CommandBase DeleteRowsCommand { get; }
    public CommandBase MoveUpCommand { get; }
    public CommandBase MoveDownCommand { get; }
    public CommandBase RemoveDuplicatesCommand { get; }
    public CommandBase OpenUrlsCommand { get; }
    public CommandBase OpenBackupFolderCommand { get; }
    public CommandBase ClearFilterCommand { get; }

    private T Add<T>(T command) where T : CommandBase
    {
        _commands.Add(command);
        return command;
    }

    private AsyncRelayCommand AddAsync(Func<Task> execute, Func<bool> canExecute) =>
        Add(new AsyncRelayCommand(execute, canExecute, e =>
        {
            _log.Error(e.ToString());
            _dialogs.ShowWarning(AppTitle, e.Message);
        }));

    private void RefreshCommands()
    {
        foreach (var c in _commands) c.NotifyCanExecuteChanged();
        Raise(nameof(UndoLabel));
    }

    private void OnEditabilityChanged()
    {
        Raise(nameof(IsReadOnly));
        RefreshCommands();
    }

    // ---- Edge からの通知 ----

    private void OnConnectionChanged(bool connected)
    {
        if (!connected)
        {
            _connectionEpoch++;
            _hasConnectionSnapshot = false;
            _initialSnapshotHandled = false;
            _isEditingCell = false;
            _pendingSnapshot = null;
            // 次の接続は別の Edge プロファイルかもしれない。
            _undoStack.Clear();
            _restoredIds = new();
        }
        IsConnected = connected;
        UpdateStatus();
    }

    public void BeginCellEdit() => _isEditingCell = true;

    public void EndCellEdit()
    {
        if (!_isEditingCell) return;
        _isEditingCell = false;
        if (_pendingSnapshot is not { } pending) return;
        _pendingSnapshot = null;
        if (!ReferenceEquals(_displayedSnapshot, pending)) ApplySnapshot(pending);
    }

    private void OnSnapshot(BookmarkSnapshot snapshot)
    {
        if (_isEditingCell)
        {
            _pendingSnapshot = snapshot;
            return;
        }
        if (ReferenceEquals(_displayedSnapshot, snapshot)) return;
        ApplySnapshot(snapshot);
    }

    private void ApplySnapshot(BookmarkSnapshot snapshot)
    {
        var firstForConnection = !_initialSnapshotHandled;
        _initialSnapshotHandled = true;
        _displayedSnapshot = snapshot;
        _snapshotConnectionEpoch = _connectionEpoch;
        _tree = snapshot.Tree;
        if (firstForConnection)
        {
            _backups.Save(snapshot.RawJson);
            foreach (var root in _tree.Roots) _expandedFolderIds.Add(root.Id);
        }
        RebuildFolders();
        if (!_hasConnectionSnapshot)
        {
            _hasConnectionSnapshot = true;
            UpdateStatus();
            OnEditabilityChanged();
        }
    }

    // ---- 実行の枠組み ----

    private List<RowViewModel> SelectedRows() => Rows.Where(r => r.IsSelected).ToList();

    /// <summary>同時に 1 つの操作だけ実行する。失敗は通知し、書き込みがあれば最新のスナップショットが届くまで待つ。</summary>
    private async Task RunExclusiveAsync(Func<Task> action, bool requiresSnapshot = true)
    {
        if (IsBusy || !IsConnected || (requiresSnapshot && !_hasConnectionSnapshot)) return;
        IsBusy = true;
        var epoch = _connectionEpoch;
        var commandsBefore = _connection.CommandCount;
        try
        {
            await action();
        }
        catch (Exception e)
        {
            _log.Error(e.ToString());
            _dialogs.ShowWarning(AppTitle, e.Message);
        }
        finally
        {
            // 一括処理の途中に届いた一覧で、次の編集を始めないようにする
            if (_connectionEpoch == epoch && _connection.CommandCount != commandsBefore)
            {
                try { await RefreshSnapshotAsync(); }
                catch (Exception e)
                {
                    _log.Error(e.ToString());
                    _dialogs.ShowWarning(AppTitle, e.Message);
                }
            }
            IsBusy = false;
        }
    }

    private async Task RefreshSnapshotAsync()
    {
        var epoch = _connectionEpoch;
        using var timeout = new System.Threading.CancellationTokenSource(_snapshotWait);
        try
        {
            var received = await _connection.RequestSnapshotAsync(timeout.Token);
            if (_connectionEpoch == epoch) OnSnapshot(_connection.LatestSnapshot ?? received);
        }
        catch (Exception e)
        {
            if (_connectionEpoch != epoch) return;
            _hasConnectionSnapshot = false;
            UpdateStatus();
            OnEditabilityChanged();
            if (e is OperationCanceledException && timeout.IsCancellationRequested)
                throw new TimeoutException("Edge did not send a fresh bookmark list. Try Refresh.", e);
            throw;
        }
    }

    /// <summary>お気に入りを書き換える操作。成功した分は、元に戻せるよう記録する。</summary>
    private Task EditAsync(string label, Func<EditSession, Task> body, bool backupFirst = false) => RunExclusiveAsync(async () =>
    {
        if (backupFirst && _connection.LatestSnapshot is { } snapshot) _backups.Save(snapshot.RawJson);

        var epoch = _connectionEpoch;
        var session = new EditSession(_connection.OpenEditGateway(), _tree, _restoredIds);
        try
        {
            await body(session);
        }
        finally
        {
            if (_connectionEpoch == epoch && session.ToUndoEntry(label) is { } entry)
            {
                _undoStack.Add(entry);
                if (_undoStack.Count > MaxUndoEntries) _undoStack.RemoveAt(0);
            }
        }
    });

    private Task UndoAsync()
    {
        if (_undoStack.Count == 0) return Task.CompletedTask;
        var entry = _undoStack[^1];
        var epoch = _connectionEpoch;
        return RunExclusiveAsync(async () =>
        {
            await entry.ApplyAsync();
            if (_connectionEpoch != epoch) return;
            _undoStack.RemoveAt(_undoStack.Count - 1);
            if (_undoStack.Count == 0) _restoredIds.Clear();
            _log.Info($"undo: {entry.Label}");
        });
    }

    // ---- Edge の起動 ----

    private void LaunchEdge()
    {
        try
        {
            switch (_launcher.Launch())
            {
                case EdgeLaunchResult.EdgeAlreadyRunning:
                    _dialogs.ShowInfo("Launch Edge",
                        "Edge is already running, so the extension cannot be loaded with it." + Environment.NewLine +
                        "Close every Edge window and try again." + Environment.NewLine +
                        "(If the extension is already loaded in Edge, you do not need this.)");
                    break;
                case EdgeLaunchResult.ExtensionNotFound:
                    _dialogs.ShowWarning(AppTitle, "The browser extension folder was not found.");
                    break;
            }
        }
        catch (FileNotFoundException e)
        {
            _dialogs.ShowWarning(AppTitle, e.Message);
        }
    }
}
