using Waypoint.Bookmarks.Core.Bookmarks;
using Waypoint.Bookmarks.Core.Editing;

namespace Waypoint.Settings.Bookmarks.ViewModels;

/// <summary>フォルダツリー構築・一覧絞り込み・空状態メッセージの更新。</summary>
internal sealed partial class BookmarkEditorViewModel
{
    private void RebuildFolders()
    {
        foreach (var f in FolderRoots.SelectMany(r => r.SelfAndDescendants()))
        {
            if (f.Id is null) continue;
            if (f.IsExpanded) _expandedFolderIds.Add(f.Id); else _expandedFolderIds.Remove(f.Id);
        }

        _isRebuilding = true;
        FolderRoots.Clear();
        var all = new FolderViewModel(null, "All bookmarks", _tree.Bookmarks.Count(), null, OnFolderSelected) { IsExpanded = true };
        foreach (var root in _tree.Roots) all.Children.Add(BuildFolder(root, all));
        FolderRoots.Add(all);

        var selected = all.SelfAndDescendants().FirstOrDefault(f => f.Id == _scopeFolderId) ?? all;
        _scopeFolderId = selected.Id;
        SelectedFolder = selected;
        selected.IsSelected = true;
        for (var p = selected.Parent; p is not null; p = p.Parent) p.IsExpanded = true;
        _isRebuilding = false;

        RebuildRows();
    }

    private FolderViewModel BuildFolder(BookmarkNode node, FolderViewModel parent)
    {
        var folder = new FolderViewModel(node, node.Title, node.BookmarkCount, parent, OnFolderSelected)
        {
            IsExpanded = _expandedFolderIds.Contains(node.Id),
        };
        foreach (var child in node.Children.Where(c => c.IsFolder)) folder.Children.Add(BuildFolder(child, folder));
        return folder;
    }

    private void OnFolderSelected(FolderViewModel folder)
    {
        if (_isRebuilding) return;
        _scopeFolderId = folder.Id;
        SelectedFolder = folder;
        RebuildRows();
    }

    private void RebuildRows()
    {
        var keep = Rows.Where(r => r.IsSelected).Select(r => r.Node.Id).ToHashSet();
        var scope = _scopeFolderId is null ? null : _tree.Find(_scopeFolderId);
        IEnumerable<BookmarkNode> source = scope is null ? _tree.Flatten()
            : _includeSubFolders ? scope.Descendants()
            : scope.Children;

        var urlCounts = DuplicateFinder.CountByUrl(_tree);
        DuplicateGroupCount = urlCounts.Count(kv => kv.Value > 1);
        TotalBookmarkCount = _tree.Bookmarks.Count();
        var words = _searchText.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);

        _isRebuilding = true;
        Rows.Clear();
        foreach (var node in source.Where(n => !n.IsFolder))
        {
            var isDuplicate = !string.IsNullOrWhiteSpace(node.Url) && urlCounts.GetValueOrDefault(DuplicateFinder.KeyOf(node.Url)) > 1;
            if (_duplicatesOnly && !isDuplicate) continue;
            if (words.Length > 0 && !Matches(node, words)) continue;
            Rows.Add(new RowViewModel(node, _snapshotConnectionEpoch, _displayedSnapshot, isDuplicate, OnRowSelectionChanged)
            {
                IsSelected = keep.Contains(node.Id),
            });
        }
        _isRebuilding = false;

        _selectedRowCount = Rows.Count(r => r.IsSelected);
        UpdateStatus();
        RefreshCommands();
    }

    private static bool Matches(BookmarkNode node, string[] words)
    {
        var haystack = $"{node.Title}\n{node.Url}\n{node.FolderPath}";
        return words.All(w => haystack.Contains(w, StringComparison.CurrentCultureIgnoreCase));
    }

    /// <summary>複数行の選択が一度に変わると何度も呼ばれるため、画面側の更新は 1 回にまとめる。</summary>
    private void OnRowSelectionChanged()
    {
        if (_isRebuilding || _selectionUpdatePending) return;
        _selectionUpdatePending = true;
        _ui.Post(() =>
        {
            _selectionUpdatePending = false;
            _selectedRowCount = Rows.Count(r => r.IsSelected);
            UpdateStatus();
            RefreshCommands();
        });
    }

    private void UpdateStatus()
    {
        if (_displayedSnapshot is null)
        {
            StatusText = IsConnected ? "Loading bookmarks…" : "Open Edge with the Waypoint Tab Bridge extension enabled.";
            UpdateEmptyState(disconnected: !IsConnected, loading: IsConnected, filtering: false);
            return;
        }
        if (IsConnected && !_hasConnectionSnapshot)
        {
            StatusText = "Loading bookmarks…";
            UpdateEmptyState(disconnected: false, loading: true, filtering: false);
            return;
        }
        var filtering = _searchText.Trim().Length > 0 || _duplicatesOnly;
        StatusText = $"Showing {Rows.Count} of {TotalBookmarkCount} · {_selectedRowCount} selected"
                     + (filtering ? " (filtered)" : "")
                     + (IsConnected ? "" : " · Disconnected from Edge");
        UpdateEmptyState(disconnected: !IsConnected && Rows.Count == 0, loading: false, filtering);
    }

    private void UpdateEmptyState(bool disconnected, bool loading, bool filtering)
    {
        if (disconnected)
        {
            SetEmptyState("Not connected to Edge",
                "Open Edge with the Waypoint Tab Bridge extension enabled, or launch Edge from here.",
                showLaunchEdge: true, showClearFilter: false);
            return;
        }
        if (loading)
        {
            SetEmptyState("Loading bookmarks…", "Waiting for the latest bookmark list from Edge.",
                showLaunchEdge: false, showClearFilter: false);
            return;
        }
        if (Rows.Count > 0)
        {
            SetEmptyState("", "", showLaunchEdge: false, showClearFilter: false);
            return;
        }
        if (filtering)
        {
            SetEmptyState("No matching bookmarks",
                "Try a different filter, turn off Duplicates only, or clear the current filter.",
                showLaunchEdge: false, showClearFilter: true);
            return;
        }
        SetEmptyState("No bookmarks in this folder",
            "Select another folder or create bookmarks in Edge.",
            showLaunchEdge: false, showClearFilter: false);
    }

    private void SetEmptyState(string title, string detail, bool showLaunchEdge, bool showClearFilter)
    {
        EmptyStateTitle = title;
        EmptyStateDetail = detail;
        ShowLaunchEdgeInEmptyState = showLaunchEdge;
        ShowClearFilterInEmptyState = showClearFilter;
        ShowEmptyState = title.Length > 0;
    }

    private void ClearFilter()
    {
        SearchText = "";
        DuplicatesOnly = false;
    }
}
