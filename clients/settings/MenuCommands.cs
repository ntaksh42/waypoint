using System.Text.Json.Nodes;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace Waypoint.Settings;

public partial class MainWindow
{
    private readonly List<JsonObject> _clipboard = [];
    private Point? _dragStart;

    private static IEnumerable<ItemRow> FindItems(JsonArray items, List<int> path, string menu, string query)
    {
        for (var index = 0; index < items.Count; index++)
        {
            if (items[index] is not JsonObject item) continue;
            var row = new ItemRow(item, index) { MenuPath = new List<int>(path), MenuName = menu };
            if (row.Name.Contains(query, StringComparison.OrdinalIgnoreCase) || row.Target.Contains(query, StringComparison.OrdinalIgnoreCase)) yield return row;
            if (Text(item, "type") != "submenu") continue;
            var childPath = new List<int>(path) { index };
            foreach (var child in FindItems(Array(item, "items"), childPath, row.Name, query)) yield return child;
        }
    }

    private IEnumerable<MenuChoice> MenuChoices()
    {
        return CollectMenus(_store.Items, [], "Main");
    }

    private static IEnumerable<MenuChoice> CollectMenus(JsonArray items, List<int> path, string label)
    {
        yield return new MenuChoice(label, new List<int>(path));
        for (var index = 0; index < items.Count; index++)
        {
            if (items[index] is not JsonObject item || Text(item, "type") != "submenu") continue;
            var childPath = new List<int>(path) { index };
            foreach (var child in CollectMenus(Array(item, "items"), childPath, label == "Main" ? Text(item, "name") : $"{label} > {Text(item, "name")}")) yield return child;
        }
    }

    private void SelectMenu(IReadOnlyList<int> path)
    {
        var node = new MenuNode("Main", [], _store.Items);
        AddSubmenus(node);
        foreach (var index in path)
        {
            node = node.Children.FirstOrDefault(child => child.Path.Count > 0 && child.Path[^1] == index) ?? node;
        }
        _selectedMenu = node;
        RebuildTree();
        var treeItem = FindTreeItem(MenuTree.Items, path);
        if (treeItem is not null)
        {
            SelectTreeItem(treeItem);
            // 作り直した直後は先頭までスクロールが戻るので、配置が済んでから見える位置へ戻す。
            Dispatcher.BeginInvoke((Action)treeItem.BringIntoView, System.Windows.Threading.DispatcherPriority.Loaded);
        }
        else
        {
            // ツリーの絞り込みで隠れているグループは選べないので、編集中のグループとして直接保持する。
            // 作り直したときに選ばれた Main は、開いているグループと違うので選択を外す。
            if (MenuTree.SelectedItem is TreeViewItem other) other.IsSelected = false;
            _selectedMenu = node;
        }
        RefreshItems();
    }

    /// <summary>項目を変えた後に呼ぶ。ツリーは作成時の項目配列と位置を持つので、開いているグループを保って作り直す。</summary>
    private void ItemsChanged()
    {
        Changed();
        SelectMenu(_selectedMenu?.Path ?? []);
    }

    private static TreeViewItem? FindTreeItem(ItemCollection items, IReadOnlyList<int> path)
    {
        foreach (var item in items.OfType<TreeViewItem>())
        {
            if (item.Tag is MenuNode node && node.Path.SequenceEqual(path)) return item;
            if (FindTreeItem(item.Items, path) is { } child) return child;
        }
        return null;
    }

    private void Copy_Click(object sender, RoutedEventArgs e)
    {
        if (!string.IsNullOrWhiteSpace(ItemSearch.Text)) return;
        _clipboard.Clear();
        _clipboard.AddRange(SelectedRows().Select(row => row.Item.DeepClone().AsObject()));
        StatusText.Text = _clipboard.Count == 0 ? "Nothing selected" : $"Copied {_clipboard.Count} item(s)";
    }

    private void Paste_Click(object sender, RoutedEventArgs e)
    {
        if (_selectedMenu is null || _clipboard.Count == 0 || !string.IsNullOrWhiteSpace(ItemSearch.Text)) return;
        foreach (var item in _clipboard) _selectedMenu.Items.Add(item.DeepClone());
        ItemsChanged();
    }

    private void MoveToMenu_Click(object sender, RoutedEventArgs e)
    {
        if (_selectedMenu is null || !string.IsNullOrWhiteSpace(ItemSearch.Text)) return;
        var rows = SelectedRows();
        if (rows.Count == 0) return;
        var picker = new MoveItemsWindow(MenuChoices()) { Owner = this };
        if (picker.ShowDialog() != true || picker.Selected is null) return;
        var target = picker.Selected.Path.ToList();
        if (target.SequenceEqual(_selectedMenu.Path) || IsInsideSelection(target, rows)) return;
        var moving = rows.Select(row => row.Item.DeepClone()).ToList();
        // 同じ親の後ろにあるサブメニューへ移す場合、削除でその添字がずれる。
        if (target.Count > _selectedMenu.Path.Count && _selectedMenu.Path.SequenceEqual(target.Take(_selectedMenu.Path.Count)))
        {
            var level = _selectedMenu.Path.Count;
            target[level] -= rows.Count(row => row.Index < target[level]);
        }
        foreach (var row in rows.OrderByDescending(row => row.Index)) _selectedMenu.Items.RemoveAt(row.Index);
        var destination = ItemsAt(target);
        if (destination is not null) foreach (var item in moving) destination.Add(item);
        ItemsChanged();
    }

    private bool IsInsideSelection(IReadOnlyList<int> target, IReadOnlyList<ItemRow> rows)
    {
        if (_selectedMenu is null || target.Count <= _selectedMenu.Path.Count) return false;
        if (!_selectedMenu.Path.SequenceEqual(target.Take(_selectedMenu.Path.Count))) return false;
        return rows.Any(row => row.Index == target[_selectedMenu.Path.Count]);
    }

    private JsonArray? ItemsAt(IReadOnlyList<int> path)
    {
        JsonArray items = _store.Items;
        foreach (var index in path)
        {
            if (items[index] is not JsonObject item || Text(item, "type") != "submenu") return null;
            items = Array(item, "items");
        }
        return items;
    }

    private void SpecialFolders_Click(object sender, RoutedEventArgs e)
    {
        if (_selectedMenu is null || !string.IsNullOrWhiteSpace(ItemSearch.Text)) return;
        _selectedMenu.Items.Add(MySpecialFolders());
        ItemsChanged();
    }

    private static JsonObject MySpecialFolders() => JsonNode.Parse("""
    {"type":"submenu","name":"My Special Folders","items":[{"type":"specialFolder","name":"Desktop","knownFolder":"Desktop"},{"type":"specialFolder","name":"Documents","knownFolder":"Documents"},{"type":"specialFolder","name":"Pictures","knownFolder":"Pictures"},{"type":"specialFolder","name":"Downloads","knownFolder":"Downloads"},{"type":"separator"},{"type":"shell","name":"This PC","target":"shell:MyComputerFolder"},{"type":"shell","name":"Network","target":"shell:NetworkPlacesFolder"},{"type":"shell","name":"All Control Panel Items","target":"shell:ControlPanelFolder"},{"type":"shell","name":"Recycle Bin","target":"shell:RecycleBinFolder"}]}
    """)!.AsObject();

    private void Import_Click(object sender, RoutedEventArgs e)
    {
        if (_selectedMenu is null || !string.IsNullOrWhiteSpace(ItemSearch.Text)) return;
        var dialog = new FolderImportWindow { Owner = this };
        if (dialog.ShowDialog() != true || dialog.ResultItem is null) return;
        _selectedMenu.Items.Add(dialog.ResultItem);
        ItemsChanged();
    }

    private void ItemsGrid_PreviewMouseRightButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (FindAncestor<DataGridRow>(e.OriginalSource as DependencyObject) is { } row) row.IsSelected = true;
    }

    private static T? FindAncestor<T>(DependencyObject? current) where T : DependencyObject
    {
        while (current is not null)
        {
            if (current is T match) return match;
            current = VisualTreeHelper.GetParent(current);
        }
        return null;
    }

    private void ItemsGrid_ContextMenuOpening(object sender, ContextMenuEventArgs e)
    {
        if (_selectedMenu is null || !string.IsNullOrWhiteSpace(ItemSearch.Text) || ItemsGrid.SelectedItem is not ItemRow { Type: "folder" }) e.Handled = true;
    }

    private void ImportSubfolders_Click(object sender, RoutedEventArgs e)
    {
        if (_selectedMenu is null || ItemsGrid.SelectedItem is not ItemRow row || row.Type != "folder") return;
        var path = row.Item["path"]?.GetValue<string>() ?? "";
        var dialog = new FolderImportWindow(path, name => _variables.FirstOrDefault(row => row.Name == name)?.Value) { Owner = this };
        if (dialog.ShowDialog() != true || dialog.ResultChildren is not { Count: > 0 } children) return;
        ConvertFolderToSubmenu(row.Item, children);
        ItemsChanged();
    }

    internal static void ConvertFolderToSubmenu(JsonObject folder, IReadOnlyList<JsonObject> children)
    {
        var name = folder["name"]?.GetValue<string>() ?? "";
        // 元のフォルダの開き方や表示設定は、グループの先頭項目に引き継ぐ。
        var items = new JsonArray(folder.DeepClone());
        foreach (var child in children) items.Add(child);
        folder.Clear();
        folder["type"] = "submenu";
        folder["name"] = name;
        folder["items"] = items;
    }

    private void ItemsGrid_PreviewMouseMove(object sender, MouseEventArgs e)
    {
        if (e.LeftButton != MouseButtonState.Pressed || ItemsGrid.SelectedItem is not ItemRow row || row.MenuPath is not null) return;
        var now = e.GetPosition(ItemsGrid);
        if (_dragStart is null) { _dragStart = now; return; }
        if (Math.Abs(now.X - _dragStart.Value.X) < SystemParameters.MinimumHorizontalDragDistance && Math.Abs(now.Y - _dragStart.Value.Y) < SystemParameters.MinimumVerticalDragDistance) return;
        DragDrop.DoDragDrop(ItemsGrid, new DataObject(typeof(ItemRow), row), DragDropEffects.Move);
        _dragStart = null;
    }

    private void ItemsGrid_Drop(object sender, DragEventArgs e)
    {
        if (_selectedMenu is null || !e.Data.GetDataPresent(typeof(ItemRow))) return;
        if (e.Data.GetData(typeof(ItemRow)) is not ItemRow source || source.MenuPath is not null) return;
        var target = ((e.OriginalSource as FrameworkElement)?.DataContext as ItemRow)?.Index ?? _selectedMenu.Items.Count;
        if (source.Index == target || source.Index + 1 == target) return;
        var item = _selectedMenu.Items[source.Index];
        _selectedMenu.Items.RemoveAt(source.Index);
        if (target > source.Index) target--;
        _selectedMenu.Items.Insert(target, item);
        ItemsChanged();
    }

    private void Window_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (Keyboard.FocusedElement is TextBox or PasswordBox && e.Key != Key.Escape) return;
        e.Handled = HandleShortcut(PressedKey(e.Key, e.SystemKey), Keyboard.Modifiers);
    }

    // Alt を押している間、WPF は Key に System を入れ、実際のキーを SystemKey で渡す。
    internal static Key PressedKey(Key key, Key systemKey) => key == Key.System ? systemKey : key;

    internal bool HandleShortcut(Key key, ModifierKeys modifiers)
    {
        var control = modifiers == ModifierKeys.Control;
        var alt = modifiers == ModifierKeys.Alt;
        if (control && key == Key.F) { RootTabs.SelectedIndex = 0; ItemSearch.Focus(); return true; }
        // 以降は Favorites の項目への操作。見えていないタブの項目を変えない。
        if (RootTabs.SelectedIndex != 0) return false;

        var e = new RoutedEventArgs();
        if (control && key == Key.A && string.IsNullOrWhiteSpace(ItemSearch.Text)) ItemsGrid.SelectAll();
        else if (control && key == Key.C) Copy_Click(this, e);
        else if (control && key == Key.V) Paste_Click(this, e);
        else if (control && key == Key.D) Duplicate_Click(this, e);
        else if (alt && key == Key.Up) MoveSelected(-1);
        else if (alt && key == Key.Down) MoveSelected(1);
        else if (key == Key.Delete) Remove_Click(this, e);
        else if (key == Key.Escape && ItemSearch.Text.Length > 0) ItemSearch.Clear();
        else return false;
        return true;
    }
}
