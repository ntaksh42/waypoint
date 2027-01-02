using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Text.Json.Nodes;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;

namespace Waypoint.Settings;

public partial class MainWindow : Window
{
    private readonly ConfigStore _store = new();
    private readonly ObservableCollection<ItemRow> _rows = [];
    private readonly ObservableCollection<VariableRow> _variables = [];
    private readonly ObservableCollection<AzureProjectRow> _azureProjects = [];
    private readonly Dictionary<ComboBox, ComboBoxItem> _unknownComboItems = [];
    private MenuNode? _selectedMenu;
    private AzureProjectRow? _selectedAzureProject;
    private bool _dirty;
    private bool _loading;
    private bool _rebuildingMenuTree;
    public bool LoadedSuccessfully { get; }

    public MainWindow()
    {
        InitializeComponent();
        ItemsGrid.ItemsSource = _rows;
        VariablesGrid.ItemsSource = _variables;
        try
        {
            _store.Load();
            LoadControls();
            RebuildTree(focus: true);
            if (Environment.GetCommandLineArgs().Contains("--azure-suggest")) RootTabs.SelectedIndex = 3;
            TrackPersistentControls();
            LoadedSuccessfully = true;
        }
        catch (Exception error)
        {
            // 表示前に Close() すると App.OnStartup の Show() で InvalidOperationException になる。
            MessageBox.Show($"Could not finish loading the configuration.\n\n{error.Message}", "Waypoint", MessageBoxButton.OK, MessageBoxImage.Error);
            LoadedSuccessfully = false;
        }
    }

    private static JsonObject Object(JsonObject parent, string name)
        => parent[name] as JsonObject ?? (JsonObject)(parent[name] = new JsonObject());
    private static JsonArray Array(JsonObject parent, string name)
        => parent[name] as JsonArray ?? (JsonArray)(parent[name] = new JsonArray());
    private static bool Bool(JsonObject source, string name, bool fallback = false)
        => source[name]?.GetValue<bool?>() ?? fallback;
    private static string Text(JsonObject source, string name, string fallback = "")
        => source[name]?.GetValue<string>() ?? fallback;
    private void SelectByTagPreservingUnknown(ComboBox box, string tag)
    {
        if (_unknownComboItems.Remove(box, out var previous)) box.Items.Remove(previous);
        var index = box.Items.OfType<ComboBoxItem>().ToList()
            .FindIndex(item => string.Equals((string?)item.Tag, tag, StringComparison.OrdinalIgnoreCase));
        if (index >= 0)
        {
            box.SelectedIndex = index;
            return;
        }
        if (string.IsNullOrWhiteSpace(tag))
        {
            box.SelectedIndex = 0;
            return;
        }
        // 未知の列挙値をラウンドトリップで上書きしないよう、一時項目として選択を保持する。
        var custom = new ComboBoxItem { Content = $"{tag} (preserved)", Tag = tag };
        box.Items.Add(custom);
        _unknownComboItems[box] = custom;
        box.SelectedItem = custom;
    }
    private static string TagOf(ComboBox box, string fallback)
        => (box.SelectedItem as ComboBoxItem)?.Tag as string ?? fallback;

    private void LoadControls()
    {
        _loading = true;
        var settings = _store.Settings;
        var quick = Object(settings, "quickLaunch");
        QuickLaunchHotkey.Text = Text(quick, "hotkey", "Alt+Space");
        RecentFolders.IsChecked = Bool(quick, "includeRecentFolders", true);
        FrequentFolders.IsChecked = Bool(quick, "includeFrequentFolders", true);
        OpenWindows.IsChecked = Bool(quick, "includeOpenWindows", true);
        Bookmarks.IsChecked = Bool(quick, "includeBookmarks", true);
        BrowserHistory.IsChecked = Bool(quick, "includeBrowserHistory", true);
        EditorWorkspaces.IsChecked = Bool(quick, "includeEditorWorkspaces", true);
        Apps.IsChecked = Bool(quick, "includeApps", true);
        Everything.IsChecked = Bool(quick, "includeEverything", true);
        SearchPaths.IsChecked = Bool(quick, "searchPaths");
        WebSearch.IsChecked = Bool(quick, "includeWebSearch", true);
        WindowsSettings.IsChecked = Bool(quick, "includeWindowsSettings", true);
        AzureRecent.IsChecked = Bool(quick, "includeAzureRecent", true);
        SelectByTagPreservingUnknown(WebSearchEngine, Text(quick, "webSearchEngine", "google"));
        EditorCommand.Text = Text(quick, "editorCommand", "code");
        VisibleResults.Text = (quick["visibleResults"]?.GetValue<int?>() ?? 12).ToString();
        SelectByTagPreservingUnknown(MonitorChoice, Text(quick, "monitor", "primary"));
        LoadSearchRanking(quick);
        LoadListSections(quick);
        AzureEnabled.IsChecked = Bool(AzureSettings(), "enabled", true);
        LoadAzureProjects();
        _variables.Clear();
        foreach (var pair in _store.Variables) _variables.Add(new VariableRow(pair.Key, pair.Value?.GetValue<string>() ?? ""));
        _loading = false;
    }

    private void TrackPersistentControls()
    {
        foreach (var box in new[] { QuickLaunchHotkey, EditorCommand, VisibleResults, AzureOrganization, AzureProject, AzureAliases, AzurePriority, AzureRepositories, AzureAreas, AzureIterations })
            box.TextChanged += (_, _) => Changed();
        WebSearchEngine.SelectionChanged += (_, _) => Changed();
        MonitorChoice.SelectionChanged += (_, _) => Changed();
        SearchRankingChoice.SelectionChanged += (_, _) =>
        {
            UpdateSearchRankingControls();
            Changed();
        };
        SearchSourceOrder.SelectionChanged += (_, _) => UpdateSearchRankingControls();
        ListSectionOrder.SelectionChanged += (_, _) => UpdateListSectionControls();
        foreach (var box in new[] { RecentFolders, FrequentFolders, OpenWindows, Bookmarks, BrowserHistory, EditorWorkspaces, Apps, Everything, SearchPaths, WebSearch, WindowsSettings, AzureRecent, AzureEnabled, AzurePullRequests, AzurePipelines, AzureWorkItems })
        {
            box.Checked += (_, _) => Changed();
            box.Unchecked += (_, _) => Changed();
        }
        VariablesGrid.CellEditEnding += (_, _) => Changed();
    }

    private void RebuildTree(IReadOnlyList<int>? selectPath = null, bool focus = false)
    {
        var previousMenu = _selectedMenu;
        var targetPath = selectPath ?? previousMenu?.Path.ToList();
        _rebuildingMenuTree = true;
        try
        {
            var root = new MenuNode("Main", [], _store.Items);
            AddSubmenus(root);
            MenuTree.Items.Clear();
            var item = CreateTreeItem(root, MenuFilter.Text.Trim());
            if (item is not null) MenuTree.Items.Add(item);

            var target = targetPath is not null ? FindTreeItem(MenuTree.Items, targetPath) : null;
            if (target is not null)
            {
                target.IsSelected = true;
                _selectedMenu = target.Tag as MenuNode;
                if (focus) target.Focus();
            }
            else if (previousMenu is null || selectPath is not null)
            {
                if (item is not null)
                {
                    item.IsSelected = true;
                    _selectedMenu = item.Tag as MenuNode;
                    if (focus) item.Focus();
                }
                else
                {
                    _selectedMenu = null;
                }
            }
            else
            {
                // フィルタで選択中グループが隠れている間も、そのメニューの編集対象は維持する。
                _selectedMenu = previousMenu;
            }
        }
        finally
        {
            _rebuildingMenuTree = false;
        }
    }

    private static void AddSubmenus(MenuNode parent)
    {
        for (var index = 0; index < parent.Items.Count; index++)
        {
            if (parent.Items[index] is not JsonObject { } item || Text(item, "type") != "submenu") continue;
            var path = new List<int>(parent.Path) { index };
            var child = new MenuNode(Text(item, "name", "Submenu"), path, Array(item, "items"));
            parent.Children.Add(child);
            AddSubmenus(child);
        }
    }

    private static TreeViewItem? CreateTreeItem(MenuNode node, string filter)
    {
        var children = node.Children.Select(child => CreateTreeItem(child, filter)).Where(child => child is not null).Cast<TreeViewItem>().ToList();
        if (!string.IsNullOrWhiteSpace(filter) && !node.Title.Contains(filter, StringComparison.OrdinalIgnoreCase) && children.Count == 0) return null;
        var item = new TreeViewItem { Header = node.Title, Tag = node, IsExpanded = true };
        foreach (var child in children) item.Items.Add(child);
        return item;
    }

    private void RefreshItems()
    {
        _rows.Clear();
        var query = ItemSearch.Text.Trim();
        if (query.Length > 0)
        {
            foreach (var hit in FindItems(_store.Items, [], "Main", query)) _rows.Add(hit);
            return;
        }
        if (_selectedMenu is null) return;
        for (var index = 0; index < _selectedMenu.Items.Count; index++)
        {
            if (_selectedMenu.Items[index] is not JsonObject item) continue;
            var row = new ItemRow(item, index);
            _rows.Add(row);
        }
    }

    private void MenuTree_SelectedItemChanged(object sender, RoutedPropertyChangedEventArgs<object> e)
    {
        if (_rebuildingMenuTree) return;
        _selectedMenu = (e.NewValue as TreeViewItem)?.Tag as MenuNode;
        RefreshItems();
    }

    private void MenuFilter_Changed(object sender, TextChangedEventArgs e)
    {
        if (_rebuildingMenuTree) return;
        RebuildTree();
    }
    private void ItemSearch_Changed(object sender, TextChangedEventArgs e) => RefreshItems();
    private void ItemsGrid_DoubleClick(object sender, MouseButtonEventArgs e) => EditSelected();

    private void Add_Click(object sender, RoutedEventArgs e)
    {
        if (_selectedMenu is null || !string.IsNullOrWhiteSpace(ItemSearch.Text)) return;
        var kind = ((AddKind.SelectedItem as ComboBoxItem)?.Content as string) ?? "Folder";
        var editor = new ItemEditorWindow(kind, null) { Owner = this };
        if (editor.ShowDialog() != true || editor.Result is null) return;
        _selectedMenu.Items.Add(editor.Result);
        Changed();
        RebuildTree();
        RefreshItems();
    }

    private void Edit_Click(object sender, RoutedEventArgs e) => EditSelected();
    private void EditSelected()
    {
        if (ItemsGrid.SelectedItems.Count > 1) { EditBatch(); return; }
        if (ItemsGrid.SelectedItems.Count != 1 || ItemsGrid.SelectedItem is not ItemRow row) return;
        if (row.MenuPath is not null)
        {
            SelectMenu(row.MenuPath);
            ItemSearch.Clear();
            RefreshItems();
            if (_selectedMenu is not null && _selectedMenu.Path.SequenceEqual(row.MenuPath))
                ItemsGrid.SelectedItem = _rows.FirstOrDefault(candidate => candidate.Index == row.Index);
            return;
        }
        var editor = new ItemEditorWindow(row.Type, row.Item) { Owner = this };
        if (editor.ShowDialog() != true || editor.Result is null || _selectedMenu is null) return;
        _selectedMenu.Items[row.Index] = editor.Result;
        Changed();
        RebuildTree();
        RefreshItems();
    }

    private void EditBatch()
    {
        if (_selectedMenu is null || !string.IsNullOrWhiteSpace(ItemSearch.Text)) return;
        var rows = SelectedRows();
        var editor = new BatchEditWindow(rows.Count) { Owner = this };
        if (editor.ShowDialog() != true) return;
        foreach (var row in rows)
        {
            var item = row.Item;
            if (editor.OpenMode is not null && (Text(item, "type") == "folder" || Text(item, "type") == "specialFolder")) item["open"] = editor.OpenMode;
            if (editor.ShowBranch is not null && (Text(item, "type") == "folder" || Text(item, "type") == "submenu")) item["showBranch"] = editor.ShowBranch.Value;
        }
        Changed();
        RefreshItems();
    }

    private List<ItemRow> SelectedRows() => ItemsGrid.SelectedItems.Cast<ItemRow>().OrderBy(row => row.Index).ToList();
    private void Remove_Click(object sender, RoutedEventArgs e)
    {
        if (!string.IsNullOrWhiteSpace(ItemSearch.Text)) return;
        var rows = SelectedRows();
        if (rows.Count == 0 || _selectedMenu is null || MessageBox.Show(this, $"Remove {rows.Count} selected item(s)?", "Waypoint", MessageBoxButton.YesNo, MessageBoxImage.Warning) != MessageBoxResult.Yes) return;
        foreach (var row in rows.OrderByDescending(row => row.Index)) _selectedMenu.Items.RemoveAt(row.Index);
        Changed();
        RebuildTree();
        RefreshItems();
    }

    private void Duplicate_Click(object sender, RoutedEventArgs e)
    {
        if (_selectedMenu is null || !string.IsNullOrWhiteSpace(ItemSearch.Text)) return;
        var rows = SelectedRows();
        foreach (var row in rows.OrderByDescending(row => row.Index)) _selectedMenu.Items.Insert(row.Index + 1, row.Item.DeepClone());
        if (rows.Count > 0) { Changed(); RebuildTree(); RefreshItems(); }
    }

    private void Up_Click(object sender, RoutedEventArgs e) => MoveSelected(-1);
    private void Down_Click(object sender, RoutedEventArgs e) => MoveSelected(1);
    private void MoveSelected(int delta)
    {
        if (_selectedMenu is null || !string.IsNullOrWhiteSpace(ItemSearch.Text)) return;
        var rows = SelectedRows();
        if (rows.Count == 0 || !MoveItems(_selectedMenu.Items, rows.Select(row => row.Index).ToList(), delta)) return;
        Changed(); RebuildTree(); RefreshItems();
    }

    internal static bool MoveItems(JsonArray items, IReadOnlyList<int> selectedIndices, int delta)
    {
        if (delta == 0 || selectedIndices.Count == 0 || items.Count < 2) return false;
        var ordered = selectedIndices.Where(i => i >= 0 && i < items.Count).Distinct().OrderBy(i => i).ToList();
        var blocked = new HashSet<int>();
        var moved = false;
        foreach (var index in delta < 0 ? ordered : ordered.AsEnumerable().Reverse())
        {
            var other = index + delta;
            if (other < 0 || other >= items.Count || blocked.Contains(other)) { blocked.Add(index); continue; }
            // JsonArray の要素は親を持つため、タプル代入ではなく外してから挿入する。
            var item = items[index]; items.RemoveAt(index); items.Insert(other, item); moved = true;
        }
        return moved;
    }

    private void AddVariable_Click(object sender, RoutedEventArgs e) { _variables.Add(new VariableRow("", "")); Changed(); }
    private void RemoveVariable_Click(object sender, RoutedEventArgs e)
    {
        if (VariablesGrid.SelectedItem is VariableRow row) { _variables.Remove(row); Changed(); }
    }

    private JsonObject AzureSettings()
    {
        var quick = Object(_store.Settings, "quickLaunch");
        return Object(quick, "azureDevops");
    }

    private void LoadAzureProjects()
    {
        _azureProjects.Clear();
        foreach (var project in Array(AzureSettings(), "projects").OfType<JsonObject>())
            _azureProjects.Add(new AzureProjectRow(project));
        ClearAzureDetailsPanel();
        RebuildAzureTree();
    }

    private static string Lines(JsonNode? value) => string.Join(Environment.NewLine,
        (value as JsonArray ?? []).Select(entry => entry?.GetValue<string>() ?? ""));

    internal static JsonArray LinesToArray(string value, bool splitCommas = false)
    {
        var separators = splitCommas ? new[] { '\r', '\n', ',' } : new[] { '\r', '\n' };
        return new(value
            .Split(separators, StringSplitOptions.RemoveEmptyEntries)
            .Select(line => line.Trim())
            .Where(line => line.Length > 0)
            .Select(line => (JsonNode?)line)
            .ToArray());
    }

    private void CommitAzureProject()
    {
        if (_loading || _selectedAzureProject is null) return;
        var project = _selectedAzureProject.ProjectNode;
        project["organization"] = AzureOrganization.Text.Trim();
        project["project"] = AzureProject.Text.Trim();
        project["aliases"] = LinesToArray(AzureAliases.Text, splitCommas: true);
        if (!int.TryParse(AzurePriority.Text, out var priority) || priority < 0) priority = 0;
        project["priority"] = priority;
        project["includePullRequests"] = AzurePullRequests.IsChecked == true;
        project["includePipelines"] = AzurePipelines.IsChecked == true;
        project["includeWorkItems"] = AzureWorkItems.IsChecked == true;
        project["interestRepositories"] = LinesToArray(AzureRepositories.Text);
        project["interestAreas"] = LinesToArray(AzureAreas.Text);
        project["interestIterations"] = LinesToArray(AzureIterations.Text);
    }

    private void Save_Click(object sender, RoutedEventArgs e) => Save();
    private void SaveClose_Click(object sender, RoutedEventArgs e) { if (Save()) Close(); }
    private bool Save()
    {
        try
        {
            ApplyControls();
            // 開いた後に他から変更された config.json と shared.json を検出する。
            var diskVersion = _store.ReadDiskVersion();
            if (_store.ChangedOnDisk(diskVersion) && MessageBox.Show(this,
                    "The configuration was changed outside this window after it was opened.\n\n" +
                    "Saving now overwrites those changes. Close and reopen Settings to keep them.\n\nOverwrite anyway?",
                    "Waypoint", MessageBoxButton.YesNo, MessageBoxImage.Warning, MessageBoxResult.No) != MessageBoxResult.Yes)
                return false;
            if (!_store.Save(diskVersion))
                throw new IOException("Waypoint saved config.json. It could not update shared.json. Save again to retry.");
            _dirty = false;
            StatusText.Text = "Saved and reloaded.";
            return true;
        }
        catch (Exception error)
        {
            MessageBox.Show(this, error.Message, "Save failed", MessageBoxButton.OK, MessageBoxImage.Error);
            return false;
        }
    }

    private void ApplyControls()
    {
        // 編集中セルの内容を確定させてから全項目を一時変数へ検証する。
        VariablesGrid.CommitEdit(DataGridEditingUnit.Cell, true);
        VariablesGrid.CommitEdit(DataGridEditingUnit.Row, true);
        if (string.IsNullOrWhiteSpace(QuickLaunchHotkey.Text)) throw new InvalidDataException("Quick Launch hotkey is required.");
        if (string.IsNullOrWhiteSpace(EditorCommand.Text)) throw new InvalidDataException("Editor command is required.");
        if (!int.TryParse(VisibleResults.Text, out var visible) || visible is < 12 or > 24) throw new InvalidDataException("Visible results must be between 12 and 24.");

        var nextVariables = new List<KeyValuePair<string, string>>();
        var seenVariableNames = new HashSet<string>(StringComparer.Ordinal);
        foreach (var row in _variables)
        {
            if (string.IsNullOrWhiteSpace(row.Name)) throw new InvalidDataException("Variable name is required.");
            if (!seenVariableNames.Add(row.Name)) throw new InvalidDataException($"Variable name is duplicated: {row.Name}");
            nextVariables.Add(new(row.Name, row.Value));
        }

        // 検証が通ってから資格情報と _store を更新する。
        if (AzurePat.Password.Length > 0)
        {
            CredentialStore.Save(AzureConnectionOrganization.Text, AzurePat.Password);
            AzurePat.Clear();
            AzureConnectionStatus.Text = "PAT saved to Credential Manager.";
        }
        var settings = _store.Settings;
        var quick = Object(settings, "quickLaunch");
        CommitAzureProject();
        settings.Remove("trigger");
        settings.Remove("menu");
        quick["hotkey"] = QuickLaunchHotkey.Text.Trim();
        quick["includeRecentFolders"] = RecentFolders.IsChecked == true;
        quick["includeFrequentFolders"] = FrequentFolders.IsChecked == true;
        quick["includeOpenWindows"] = OpenWindows.IsChecked == true;
        quick["includeBookmarks"] = Bookmarks.IsChecked == true;
        quick["includeBrowserHistory"] = BrowserHistory.IsChecked == true;
        quick["includeEditorWorkspaces"] = EditorWorkspaces.IsChecked == true;
        quick["includeApps"] = Apps.IsChecked == true;
        quick["includeEverything"] = Everything.IsChecked == true;
        quick["searchPaths"] = SearchPaths.IsChecked == true;
        quick["includeWebSearch"] = WebSearch.IsChecked == true;
        quick["includeWindowsSettings"] = WindowsSettings.IsChecked == true;
        quick["includeAzureRecent"] = AzureRecent.IsChecked == true;
        quick["webSearchEngine"] = TagOf(WebSearchEngine, "google");
        quick["editorCommand"] = EditorCommand.Text.Trim();
        quick["visibleResults"] = visible;
        quick["monitor"] = TagOf(MonitorChoice, "primary");
        SaveSearchRanking(quick);
        SaveListSections(quick);
        AzureSettings()["enabled"] = AzureEnabled.IsChecked == true;
        var variables = _store.Variables;
        variables.Clear();
        foreach (var pair in nextVariables) variables[pair.Key] = pair.Value;
    }

    private void Window_Drop(object sender, System.Windows.DragEventArgs e)
    {
        if (RootTabs.SelectedIndex != 0 || _selectedMenu is null || !string.IsNullOrWhiteSpace(ItemSearch.Text) || !e.Data.GetDataPresent(DataFormats.FileDrop)) return;
        var added = 0;
        foreach (var path in (string[])e.Data.GetData(DataFormats.FileDrop))
        {
            var info = new FileInfo(path);
            var isFolder = Directory.Exists(path);
            if (!isFolder && !info.Exists) continue;
            var name = Path.GetFileName(path.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar));
            if (string.IsNullOrEmpty(name)) name = path;
            _selectedMenu.Items.Add(new JsonObject { ["type"] = isFolder ? "folder" : "file", ["name"] = name, ["path"] = ConfigStore.EscapeLiteralPath(path) });
            added++;
        }
        if (added == 0) return;
        Changed();
        RebuildTree();
        RefreshItems();
    }

    private void Window_Closing(object? sender, CancelEventArgs e)
    {
        if (_dirty)
        {
            var result = MessageBox.Show(this, "Save changes before closing?", "Waypoint", MessageBoxButton.YesNoCancel, MessageBoxImage.Question);
            if (result == MessageBoxResult.Cancel) { e.Cancel = true; return; }
            if (result == MessageBoxResult.Yes && !Save()) { e.Cancel = true; return; }
        }
        _azureScopeRequestVersion++;
        _recorder?.Dispose();
    }

    private void Changed()
    {
        if (_loading) return;
        _dirty = true;
        StatusText.Text = "Unsaved changes";
    }
}
