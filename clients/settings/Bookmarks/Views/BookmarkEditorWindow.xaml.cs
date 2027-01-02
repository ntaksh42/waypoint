using System.Windows;
using System.Windows.Controls;
using System.Windows.Data;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using Waypoint.Settings.Bookmarks.ViewModels;

namespace Waypoint.Settings.Bookmarks.Views;

/// <summary>メイン画面。表示と操作は ViewModel に任せ、ここには WPF の部品に直接触れる処理 (ドラッグ、フォーカス、検索 debounce、セル編集の受け渡し) だけを置く。</summary>
internal sealed partial class BookmarkEditorWindow : Window
{
    private const string RowsDragFormat = "favorites-editor/rows";
    private const string FolderDragFormat = "favorites-editor/folder";
    private static readonly TimeSpan _searchDebounceDelay = TimeSpan.FromMilliseconds(120);

    private readonly BookmarkEditorViewModel _viewModel;
    private readonly DispatcherTimer _searchTimer;

    private Point _dragOrigin;
    private int _dragOriginEpoch;
    private int? _activeDragEpoch;
    private bool _rowDragPending;
    private FolderViewModel? _folderDragCandidate;
    private int _editVersion;
    private bool _syncingSearchBox;

    public BookmarkEditorWindow(BookmarkEditorViewModel viewModel)
    {
        InitializeComponent();
        DataContext = _viewModel = viewModel;
        _searchTimer = new DispatcherTimer(DispatcherPriority.Background, Dispatcher) { Interval = _searchDebounceDelay };
        _searchTimer.Tick += (_, _) =>
        {
            _searchTimer.Stop();
            _viewModel.SearchText = SearchBox.Text;
        };
        viewModel.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName != nameof(BookmarkEditorViewModel.SearchText)) return;
            if (SearchBox.Text == _viewModel.SearchText) return;
            _syncingSearchBox = true;
            try
            {
                _searchTimer.Stop();
                SearchBox.Text = _viewModel.SearchText;
            }
            finally { _syncingSearchBox = false; }
        };
        PreviewKeyDown += OnPreviewKeyDown;
        Deactivated += (_, _) => ClearPendingDrag();
        LostMouseCapture += (_, _) => ClearPendingDrag();
        Closed += (_, _) => _searchTimer.Stop();
    }

    private void ClearPendingDrag()
    {
        _folderDragCandidate = null;
        _rowDragPending = false;
    }

    private void OnPreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key != Key.F || Keyboard.Modifiers != ModifierKeys.Control) return;
        SearchBox.Focus();
        SearchBox.SelectAll();
        e.Handled = true;
    }

    // ---- 検索 (debounce) ----

    private void SearchBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncingSearchBox) return;
        _searchTimer.Stop();
        _searchTimer.Start();
    }

    private void SearchBox_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key != Key.Escape) return;
        ClearFilterAndFocusList();
        e.Handled = true;
    }

    private void ClearFilter_Click(object sender, RoutedEventArgs e) => ClearFilterAndFocusList();

    private void ClearFilterAndFocusList()
    {
        _searchTimer.Stop();
        _syncingSearchBox = true;
        try { SearchBox.Text = ""; }
        finally { _syncingSearchBox = false; }
        _viewModel.ClearFilterCommand.Execute(null);
    }

    // ---- キーボード操作 ----

    internal static bool ShouldHandleDeleteKey(Key key, ModifierKeys modifiers, bool editingTextBox) =>
        key == Key.Delete && modifiers == ModifierKeys.None && !editingTextBox;

    private void FolderTree_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (Keyboard.Modifiers != ModifierKeys.None) return;
        if (e.Key == Key.F2 && _viewModel.RenameFolderCommand.CanExecute(null))
        {
            _viewModel.RenameFolderCommand.Execute(null);
            e.Handled = true;
        }
        else if (e.Key == Key.Delete && _viewModel.DeleteFolderCommand.CanExecute(null))
        {
            _viewModel.DeleteFolderCommand.Execute(null);
            e.Handled = true;
        }
    }

    private void RowList_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        var editingTextBox = FindAncestor<TextBox>(e.OriginalSource as DependencyObject) is not null
            || Keyboard.FocusedElement is TextBox;
        if (ShouldHandleDeleteKey(e.Key, Keyboard.Modifiers, editingTextBox))
        {
            if (!_viewModel.DeleteRowsCommand.CanExecute(null)) return;
            _viewModel.DeleteRowsCommand.Execute(null);
            e.Handled = true;
            return;
        }
        if (editingTextBox) return;

        if (e.Key == Key.Enter && Keyboard.Modifiers == ModifierKeys.None && _viewModel.OpenUrlsCommand.CanExecute(null))
        {
            _viewModel.OpenUrlsCommand.Execute(null);
            e.Handled = true;
        }
        else if (e.Key == Key.Escape && Keyboard.Modifiers == ModifierKeys.None
                 && (SearchBox.Text.Length > 0 || _viewModel.DuplicatesOnly))
        {
            ClearFilterAndFocusList();
            e.Handled = true;
        }
        else if (e.Key == Key.Up && Keyboard.Modifiers == ModifierKeys.Control && _viewModel.MoveUpCommand.CanExecute(null))
        {
            _viewModel.MoveUpCommand.Execute(null);
            e.Handled = true;
        }
        else if (e.Key == Key.Down && Keyboard.Modifiers == ModifierKeys.Control && _viewModel.MoveDownCommand.CanExecute(null))
        {
            _viewModel.MoveDownCommand.Execute(null);
            e.Handled = true;
        }
    }

    // ---- セルの編集 ----

    private void RowList_BeginningEdit(object? sender, DataGridBeginningEditEventArgs e)
    {
        _editVersion++;
        _viewModel.BeginCellEdit();
    }

    private async void RowList_CellEditEnding(object? sender, DataGridCellEditEndingEventArgs e)
    {
        var version = _editVersion;
        if (e.EditAction != DataGridEditAction.Commit || e.Row.Item is not RowViewModel row || e.EditingElement is not TextBox box)
        {
            await Task.Yield();
            if (version == _editVersion) _viewModel.EndCellEdit();
            return;
        }

        if (ColumnEditsTitle(e.Column) is not { } isTitleColumn)
        {
            await Task.Yield();
            if (version == _editVersion) _viewModel.EndCellEdit();
            return;
        }
        var text = box.Text;
        if (!_viewModel.TryValidateEdit(isTitleColumn, text))
        {
            e.Cancel = true;
            return;
        }

        // 編集の確定処理が終わってから、保留中のスナップショット反映と読み取り専用の切り替えを伴う書き込みを始める
        await Task.Yield();
        if (version == _editVersion) _viewModel.EndCellEdit();
        await _viewModel.CommitEditAsync(row, isTitleColumn, text);
    }

    internal static bool? ColumnEditsTitle(DataGridColumn column) => column switch
    {
        DataGridBoundColumn { Binding: Binding { Path.Path: nameof(RowViewModel.Title) } } => true,
        DataGridBoundColumn { Binding: Binding { Path.Path: nameof(RowViewModel.Url) } } => false,
        _ => null,
    };

    // ---- 一覧からのドラッグ ----

    private void RowList_PreviewMouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        _dragOrigin = e.GetPosition(null);
        _dragOriginEpoch = _viewModel.DragConnectionEpoch;
        _rowDragPending = false;

        var row = FindAncestor<DataGridRow>(e.OriginalSource as DependencyObject);
        if (row is null || FindAncestor<TextBox>(e.OriginalSource as DependencyObject) is not null) return;

        _rowDragPending = true;
        // 複数選択のまま掴めるよう、選択済みの行を押したときは選択を崩さない (離したときに 1 件へ絞る)
        if (row.IsSelected && RowList.SelectedItems.Count > 1 && Keyboard.Modifiers == ModifierKeys.None) e.Handled = true;
    }

    private void RowList_PreviewMouseLeftButtonUp(object sender, MouseButtonEventArgs e)
    {
        if (!_rowDragPending) return;
        _rowDragPending = false;

        var row = FindAncestor<DataGridRow>(e.OriginalSource as DependencyObject);
        if (row is null || !row.IsSelected || RowList.SelectedItems.Count <= 1 || Keyboard.Modifiers != ModifierKeys.None) return;

        var item = row.Item;
        RowList.SelectedItems.Clear();
        RowList.SelectedItems.Add(item);
    }

    private void RowList_PreviewMouseMove(object sender, MouseEventArgs e)
    {
        if (!_rowDragPending || e.LeftButton != MouseButtonState.Pressed || !_viewModel.CanDragRows() || !MovedFarEnough(e)) return;

        _rowDragPending = false;
        var ids = _viewModel.SelectedRowIds().ToArray();
        if (ids.Length > 0) StartDrag(RowList, new DataObject(RowsDragFormat, ids));
    }

    // ---- フォルダツリー (ドラッグ元 / ドロップ先) ----

    private void FolderTree_PreviewMouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        _dragOrigin = e.GetPosition(null);
        _dragOriginEpoch = _viewModel.DragConnectionEpoch;
        _folderDragCandidate = FolderAt(e.OriginalSource);
    }

    private void FolderTree_PreviewMouseLeftButtonUp(object sender, MouseButtonEventArgs e) =>
        _folderDragCandidate = null;

    private void FolderTree_PreviewMouseMove(object sender, MouseEventArgs e)
    {
        if (e.LeftButton != MouseButtonState.Pressed || _folderDragCandidate is not { Id: { } id } folder
            || !_viewModel.CanDragFolder(folder) || !MovedFarEnough(e)) return;

        _folderDragCandidate = null;
        StartDrag(FolderTree, new DataObject(FolderDragFormat, id));
    }

    private void FolderTree_DragOver(object sender, DragEventArgs e)
    {
        e.Effects = FolderAt(e.OriginalSource) is { } target && CanDrop(e, target) ? DragDropEffects.Move : DragDropEffects.None;
        e.Handled = true;
    }

    private async void FolderTree_Drop(object sender, DragEventArgs e)
    {
        e.Handled = true;
        if (_activeDragEpoch is not { } epoch || FolderAt(e.OriginalSource) is not { } target || !CanDrop(e, target)) return;

        if (e.Data.GetData(RowsDragFormat) is string[] rowIds)
            await _viewModel.DropRowsAsync(epoch, rowIds, target);
        else if (e.Data.GetData(FolderDragFormat) is string folderId)
            await _viewModel.DropFolderAsync(epoch, folderId, target);
    }

    private bool CanDrop(DragEventArgs e, FolderViewModel target) =>
        _activeDragEpoch is { } epoch && (e.Data.GetData(FolderDragFormat) is string folderId
            ? _viewModel.CanDropFolder(epoch, folderId, target)
            : e.Data.GetDataPresent(RowsDragFormat) && _viewModel.CanDropRows(epoch, target));

    // ---- 共通 ----

    private void StartDrag(DependencyObject source, DataObject data)
    {
        if (_dragOriginEpoch != _viewModel.DragConnectionEpoch) return;
        _activeDragEpoch = _dragOriginEpoch;
        try { DragDrop.DoDragDrop(source, data, DragDropEffects.Move); }
        finally { _activeDragEpoch = null; }
    }

    private static FolderViewModel? FolderAt(object source) =>
        FindAncestor<TreeViewItem>(source as DependencyObject)?.DataContext as FolderViewModel;

    private bool MovedFarEnough(MouseEventArgs e)
    {
        var d = e.GetPosition(null) - _dragOrigin;
        return Math.Abs(d.X) >= SystemParameters.MinimumHorizontalDragDistance
               || Math.Abs(d.Y) >= SystemParameters.MinimumVerticalDragDistance;
    }

    private static T? FindAncestor<T>(DependencyObject? element) where T : DependencyObject
    {
        while (element is not null)
        {
            if (element is T match) return match;
            element = element is Visual or System.Windows.Media.Media3D.Visual3D
                ? VisualTreeHelper.GetParent(element)
                : LogicalTreeHelper.GetParent(element);
        }
        return null;
    }
}
