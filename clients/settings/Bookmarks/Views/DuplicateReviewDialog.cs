using System.Windows;
using System.Windows.Controls;
using Waypoint.Bookmarks.Core.Bookmarks;
using Waypoint.Bookmarks.Core.Editing;

namespace Waypoint.Settings.Bookmarks.Views;

/// <summary>同じ URL を持つお気に入りをグループで見比べ、残す項目と削除する項目を個別に選ぶダイアログ。</summary>
internal sealed class DuplicateReviewDialog : Window
{
    private sealed class GroupItemEntry
    {
        public GroupItemEntry(BookmarkNode node, CheckBox checkBox, Border rowBorder)
        {
            Node = node;
            CheckBox = checkBox;
            RowBorder = rowBorder;
        }

        public BookmarkNode Node { get; }
        public CheckBox CheckBox { get; }
        public Border RowBorder { get; }
    }

    private readonly List<List<GroupItemEntry>> _groupEntries = new();
    private readonly TextBlock _summary = new() { FontWeight = FontWeights.SemiBold, Foreground = DialogLayout.TextPrimary, VerticalAlignment = VerticalAlignment.Center };
    private readonly TextBlock _warning = new() { Foreground = DialogLayout.DangerBrush, FontSize = 12, Margin = new Thickness(0, 2, 0, 0) };
    private readonly Button _delete = DialogLayout.StyledButton("Delete selected", danger: true);

    private DuplicateReviewDialog(Window owner, IReadOnlyList<DuplicateGroup> groups)
    {
        DialogLayout.Configure(this, owner, $"Review duplicates ({groups.Count} URLs)", 740, 580);

        var keepFirst = DialogLayout.StyledButton("Keep first in each");
        keepFirst.Margin = new Thickness(0, 0, 6, 0);
        keepFirst.Click += (_, _) => ApplyKeepFirst();

        var uncheckAll = DialogLayout.StyledButton("Uncheck all");
        uncheckAll.Click += (_, _) => SetAll(false);

        var toolbar = new DockPanel { Margin = new Thickness(0, 0, 0, 10) };
        var helpers = new StackPanel { Orientation = Orientation.Horizontal, Children = { keepFirst, uncheckAll } };
        DockPanel.SetDock(helpers, Dock.Right);
        toolbar.Children.Add(helpers);
        toolbar.Children.Add(new StackPanel { Children = { _summary, _warning } });

        var listPanel = new StackPanel();
        foreach (var group in groups)
        {
            listPanel.Children.Add(BuildGroupCard(group));
        }
        var scroller = new ScrollViewer
        {
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            Content = listPanel,
            Padding = new Thickness(0, 0, 4, 0),
        };

        var buttons = DialogLayout.Buttons(this, _delete);
        buttons.Margin = new Thickness(0, 12, 0, 0);

        DockPanel.SetDock(toolbar, Dock.Top);
        DockPanel.SetDock(buttons, Dock.Bottom);
        Content = new DockPanel { Margin = new Thickness(14), Children = { toolbar, buttons, scroller } };

        UpdateSummary();
    }

    private Border BuildGroupCard(DuplicateGroup group)
    {
        var panel = new StackPanel();
        panel.Children.Add(new TextBlock
        {
            Text = group.DisplayUrl,
            FontWeight = FontWeights.SemiBold,
            Foreground = DialogLayout.TextPrimary,
            TextTrimming = TextTrimming.CharacterEllipsis,
            ToolTip = group.DisplayUrl,
            Margin = new Thickness(0, 0, 0, 6),
        });

        var entries = new List<GroupItemEntry>();
        for (var i = 0; i < group.Items.Count; i++)
        {
            var node = group.Items[i];
            var deleteDefault = i > 0;
            var check = new CheckBox
            {
                IsChecked = deleteDefault,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(0, 0, 10, 0),
                Content = deleteDefault ? "Delete" : "Keep",
                FontSize = 12,
                Foreground = deleteDefault ? DialogLayout.DangerBrush : DialogLayout.TextMuted,
            };
            var title = new TextBlock
            {
                Text = string.IsNullOrEmpty(node.Title) ? "(Untitled)" : node.Title,
                FontWeight = FontWeights.SemiBold,
                Foreground = DialogLayout.TextPrimary,
                TextTrimming = TextTrimming.CharacterEllipsis,
            };
            var folder = new TextBlock
            {
                Text = string.IsNullOrEmpty(node.FolderPath) ? "(Root)" : node.FolderPath,
                Foreground = DialogLayout.TextMuted,
                FontSize = 12,
                TextTrimming = TextTrimming.CharacterEllipsis,
            };

            var grid = new Grid();
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(82) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            Grid.SetColumn(check, 0);
            Grid.SetColumn(title, 1);
            Grid.SetColumn(folder, 2);
            title.Margin = new Thickness(0, 0, 10, 0);
            grid.Children.Add(check);
            grid.Children.Add(title);
            grid.Children.Add(folder);

            var rowBorder = new Border
            {
                Background = deleteDefault ? DialogLayout.DangerBackground : DialogLayout.SubtleBackground,
                BorderBrush = deleteDefault ? DialogLayout.DangerBorder : DialogLayout.CardBorderBrush,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(3),
                Padding = new Thickness(10, 6, 10, 6),
                Margin = new Thickness(0, 0, 0, i == group.Items.Count - 1 ? 0 : 4),
                Child = grid,
            };

            var entry = new GroupItemEntry(node, check, rowBorder);
            check.Checked += (_, _) => { ApplyRowStyle(entry, true); UpdateSummary(); };
            check.Unchecked += (_, _) => { ApplyRowStyle(entry, false); UpdateSummary(); };
            entries.Add(entry);
            panel.Children.Add(rowBorder);
        }

        _groupEntries.Add(entries);
        var card = DialogLayout.Card(panel, new Thickness(12, 10, 12, 10));
        card.Margin = new Thickness(0, 0, 0, 10);
        return card;
    }

    private static void ApplyRowStyle(GroupItemEntry entry, bool deleteSelected)
    {
        entry.CheckBox.Content = deleteSelected ? "Delete" : "Keep";
        entry.CheckBox.Foreground = deleteSelected ? DialogLayout.DangerBrush : DialogLayout.TextMuted;
        entry.RowBorder.Background = deleteSelected ? DialogLayout.DangerBackground : DialogLayout.SubtleBackground;
        entry.RowBorder.BorderBrush = deleteSelected ? DialogLayout.DangerBorder : DialogLayout.CardBorderBrush;
    }

    private void ApplyKeepFirst()
    {
        foreach (var entries in _groupEntries)
        {
            for (var i = 0; i < entries.Count; i++)
                entries[i].CheckBox.IsChecked = i > 0;
        }
        UpdateSummary();
    }

    private void SetAll(bool check)
    {
        foreach (var entry in _groupEntries.SelectMany(g => g))
            entry.CheckBox.IsChecked = check;
        UpdateSummary();
    }

    private void UpdateSummary()
    {
        var selectedCount = _groupEntries.SelectMany(g => g).Count(e => e.CheckBox.IsChecked == true);
        var allDeletedGroups = _groupEntries.Count(g => g.All(e => e.CheckBox.IsChecked == true));
        _summary.Text = $"Checked items will be deleted ({selectedCount} selected)";
        _warning.Text = allDeletedGroups > 0
            ? $"Warning: all copies are marked for deletion in {allDeletedGroups} URL group(s)."
            : "Uncheck items you want to keep.";
        _warning.Foreground = allDeletedGroups > 0 ? DialogLayout.DangerBrush : DialogLayout.TextMuted;
        _delete.Content = selectedCount > 0 ? $"Delete {selectedCount} selected" : "Delete selected";
        _delete.IsEnabled = selectedCount > 0;
    }

    private IReadOnlyList<BookmarkNode> SelectedToDelete() =>
        _groupEntries.SelectMany(g => g).Where(e => e.CheckBox.IsChecked == true).Select(e => e.Node).ToList();

    internal static IReadOnlyList<BookmarkNode> DefaultSelection(IReadOnlyList<DuplicateGroup> groups) =>
        groups.SelectMany(g => g.Items.Skip(1)).ToList();

    /// <returns>削除するお気に入り。キャンセルなら null。</returns>
    public static IReadOnlyList<BookmarkNode>? Show(Window owner, IReadOnlyList<DuplicateGroup> groups)
    {
        var dialog = new DuplicateReviewDialog(owner, groups);
        return dialog.ShowDialog() == true ? dialog.SelectedToDelete() : null;
    }
}
