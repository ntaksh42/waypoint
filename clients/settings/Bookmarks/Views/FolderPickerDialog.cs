using System.Windows;
using System.Windows.Controls;
using Waypoint.Bookmarks.Core.Bookmarks;

namespace Waypoint.Settings.Bookmarks.Views;

/// <summary>フォルダを一覧から選ぶダイアログ。語で絞り込める。</summary>
internal sealed class FolderPickerDialog : Window
{
    internal sealed record FolderItem(BookmarkNode Folder, string Path)
    {
        public override string ToString() => Path;
    }

    private readonly List<FolderItem> _folders;
    private readonly ListBox _list = new() { DisplayMemberPath = nameof(FolderItem.Path) };
    private readonly TextBox _filter = new() { Margin = new Thickness(0, 0, 0, 8) };

    private FolderPickerDialog(Window owner, string title, BookmarkTree tree)
    {
        DialogLayout.Configure(this, owner, title, 520, 480);
        _folders = BuildItems(tree);
        _list.ItemsSource = _folders;

        var ok = new Button { Content = "Move" };
        var buttons = DialogLayout.Buttons(this, ok);
        buttons.Margin = new Thickness(0, 8, 0, 0);
        DockPanel.SetDock(buttons, Dock.Bottom);
        DockPanel.SetDock(_filter, Dock.Top);
        Content = new DockPanel { Margin = new Thickness(12), Children = { buttons, _filter, _list } };

        _filter.TextChanged += (_, _) => _list.ItemsSource = FilterItems(_folders, _filter.Text);
        _list.MouseDoubleClick += (_, _) => { if (_list.SelectedItem is not null) DialogResult = true; };
        Loaded += (_, _) => _filter.Focus();
    }

    internal static List<FolderItem> BuildItems(BookmarkTree tree) =>
        tree.Folders
            .Select(f => new FolderItem(f, string.IsNullOrEmpty(f.FolderPath) ? f.Title : f.FolderPath + " / " + f.Title))
            .ToList();

    internal static List<FolderItem> FilterItems(IReadOnlyList<FolderItem> items, string query)
    {
        var trimmed = query.Trim();
        return items.Where(f => f.Path.Contains(trimmed, StringComparison.CurrentCultureIgnoreCase)).ToList();
    }

    internal static BookmarkNode? SelectedFolderOf(object? selectedItem) =>
        (selectedItem as FolderItem)?.Folder;

    /// <returns>選ばれたフォルダ。キャンセルなら null。</returns>
    public static BookmarkNode? Show(Window owner, string title, BookmarkTree tree)
    {
        var dialog = new FolderPickerDialog(owner, title, tree);
        return dialog.ShowDialog() == true ? SelectedFolderOf(dialog._list.SelectedItem) : null;
    }
}
