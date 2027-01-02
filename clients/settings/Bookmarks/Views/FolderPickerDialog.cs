using System.Windows;
using System.Windows.Controls;
using Waypoint.Bookmarks.Core.Bookmarks;

namespace Waypoint.Settings.Bookmarks.Views;

/// <summary>フォルダを階層ツリーから選ぶダイアログ。語で絞り込むと一致するフォルダと親経路を残す。</summary>
internal sealed class FolderPickerDialog : Window
{
    internal sealed record FolderItem(BookmarkNode Folder, string Path)
    {
        public override string ToString() => Path;
    }

    private readonly BookmarkTree _tree;
    private readonly TreeView _treeView = new() { BorderThickness = new Thickness(0), Background = System.Windows.Media.Brushes.Transparent };
    private readonly TextBox _filter = DialogLayout.InputBox(margin: new Thickness(0, 0, 0, 10));
    private readonly Button _ok = DialogLayout.StyledButton("Move");

    private FolderPickerDialog(Window owner, string title, BookmarkTree tree)
    {
        DialogLayout.Configure(this, owner, title, 520, 500);
        _tree = tree;
        _ok.IsEnabled = false;

        var header = new StackPanel
        {
            Children = { DialogLayout.FieldLabel("Filter folders"), _filter },
        };
        var buttons = DialogLayout.Buttons(this, _ok);
        buttons.Margin = new Thickness(0, 12, 0, 0);
        DockPanel.SetDock(header, Dock.Top);
        DockPanel.SetDock(buttons, Dock.Bottom);

        var treeCard = DialogLayout.Card(_treeView, new Thickness(8));
        Content = new DockPanel { Margin = new Thickness(14), Children = { header, buttons, treeCard } };

        _filter.TextChanged += (_, _) => RebuildTree(_filter.Text);
        _treeView.SelectedItemChanged += (_, _) => _ok.IsEnabled = SelectedFolder() is not null;
        _treeView.MouseDoubleClick += (_, _) => { if (SelectedFolder() is not null) DialogResult = true; };
        Loaded += (_, _) =>
        {
            RebuildTree("");
            _filter.Focus();
        };
    }

    private void RebuildTree(string query)
    {
        var trimmed = query.Trim();
        _treeView.Items.Clear();
        foreach (var root in _tree.Roots)
        {
            if (BuildTreeItem(root, "", trimmed) is { } item)
                _treeView.Items.Add(item);
        }
        _ok.IsEnabled = SelectedFolder() is not null;
    }

    private static TreeViewItem? BuildTreeItem(BookmarkNode node, string parentPath, string query)
    {
        var path = string.IsNullOrEmpty(parentPath) ? node.Title : parentPath + " / " + node.Title;
        var matchedChildren = new List<TreeViewItem>();
        foreach (var child in node.Children.Where(c => c.IsFolder))
        {
            if (BuildTreeItem(child, path, query) is { } childItem)
                matchedChildren.Add(childItem);
        }

        var selfMatches = query.Length == 0
            || path.Contains(query, StringComparison.CurrentCultureIgnoreCase);
        if (!selfMatches && matchedChildren.Count == 0) return null;

        var row = new DockPanel { Margin = new Thickness(0, 2, 4, 2) };
        var icon = new System.Windows.Shapes.Path
        {
            Width = 14,
            Height = 12,
            Stretch = System.Windows.Media.Stretch.Uniform,
            Stroke = DialogLayout.TextMuted,
            StrokeThickness = 1.3,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(0, 0, 6, 0),
            Data = System.Windows.Media.Geometry.Parse("M1,2 L6,2 L7.5,4 L14,4 L14,12 L1,12 Z"),
        };
        var count = new TextBlock
        {
            Text = node.BookmarkCount.ToString(),
            Foreground = DialogLayout.TextMuted,
            FontSize = 11.5,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(8, 0, 0, 0),
        };
        var label = new TextBlock
        {
            Text = node.Title,
            VerticalAlignment = VerticalAlignment.Center,
            FontWeight = selfMatches && query.Length > 0 ? FontWeights.SemiBold : FontWeights.Normal,
        };
        DockPanel.SetDock(icon, Dock.Left);
        DockPanel.SetDock(count, Dock.Right);
        row.Children.Add(icon);
        row.Children.Add(count);
        row.Children.Add(label);

        var item = new TreeViewItem
        {
            Header = row,
            Tag = new FolderItem(node, path),
            IsExpanded = query.Length > 0 || node.IsRoot,
            Padding = new Thickness(2, 1, 2, 1),
        };
        foreach (var child in matchedChildren) item.Items.Add(child);
        return item;
    }

    private BookmarkNode? SelectedFolder() =>
        SelectedFolderOf((_treeView.SelectedItem as TreeViewItem)?.Tag);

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
        return dialog.ShowDialog() == true ? dialog.SelectedFolder() : null;
    }
}
