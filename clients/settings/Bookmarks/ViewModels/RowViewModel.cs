using Waypoint.Bookmarks.Core.Bookmarks;
using Waypoint.Bookmarks.Core.Editing;

namespace Waypoint.Settings.Bookmarks.ViewModels;

/// <summary>右の一覧の 1 行 (お気に入り 1 件)。</summary>
internal sealed class RowViewModel : ViewModelBase
{
    private readonly Action _onSelectionChanged;
    private string _title;
    private string _url;
    private bool _isSelected;

    public RowViewModel(BookmarkNode node, int connectionEpoch, BookmarkSnapshot? snapshot, bool isDuplicate,
        Action onSelectionChanged)
    {
        Node = node;
        ConnectionEpoch = connectionEpoch;
        Snapshot = snapshot;
        _title = node.Title;
        _url = node.Url ?? "";
        FolderPath = node.FolderPath;
        IsDuplicate = isDuplicate;
        DuplicateMark = isDuplicate ? "Dup" : "";
        _onSelectionChanged = onSelectionChanged;
    }

    public BookmarkNode Node { get; }
    public int ConnectionEpoch { get; }
    public BookmarkSnapshot? Snapshot { get; }

    /// <summary>セルの編集中の値。確定すると、Edge から届く新しいスナップショットで作り直される。</summary>
    public string Title
    {
        get => _title;
        set => SetProperty(ref _title, value);
    }

    public string Url
    {
        get => _url;
        set => SetProperty(ref _url, value);
    }

    public string FolderPath { get; }
    public bool IsDuplicate { get; }
    public string DuplicateMark { get; }

    public bool IsSelected
    {
        get => _isSelected;
        set
        {
            if (SetProperty(ref _isSelected, value)) _onSelectionChanged();
        }
    }
}
