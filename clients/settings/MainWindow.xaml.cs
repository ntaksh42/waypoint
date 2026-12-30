using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Text.Json.Nodes;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;

namespace Waypoint.Settings;

public partial class MainWindow : Window
{
    private readonly ConfigStore _store;
    private readonly ObservableCollection<ItemRow> _rows = [];
    private readonly ObservableCollection<VariableRow> _variables = [];
    private readonly ObservableCollection<AzureProjectRow> _azureProjects = [];
    private MenuNode? _selectedMenu;
    private AzureProjectRow? _selectedAzureProject;
    private bool _dirty;
    private bool _loading;

    public MainWindow() : this(new ConfigStore()) { }

    internal MainWindow(ConfigStore store)
    {
        _store = store;
        InitializeComponent();
        ItemsGrid.ItemsSource = _rows;
        VariablesGrid.ItemsSource = _variables;
        try
        {
            _store.Load();
            LoadControls();
            RebuildTree();
            if (Environment.GetCommandLineArgs().Contains("--azure-suggest")) RootTabs.SelectedIndex = 3;
            TrackPersistentControls();
        }
        catch (Exception error)
        {
            MessageBox.Show(this, $"Could not read the configuration. It was not changed.\n\n{error.Message}", "Waypoint", MessageBoxButton.OK, MessageBoxImage.Error);
            Close();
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
    private static void SelectByTag(ComboBox box, string tag)
        => box.SelectedIndex = Math.Max(0, box.Items.OfType<ComboBoxItem>().ToList()
            .FindIndex(item => string.Equals((string?)item.Tag, tag, StringComparison.OrdinalIgnoreCase)));
    private static string TagOf(ComboBox box, string fallback)
        => (box.SelectedItem as ComboBoxItem)?.Tag as string ?? fallback;

    private void LoadControls()
    {
        _loading = true;
        var settings = _store.Settings;
        var quick = Object(settings, "quickLaunch");
        PruneMissingItems.IsChecked = Bool(settings, "pruneMissingItems", true);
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
        SelectByTag(WebSearchEngine, Text(quick, "webSearchEngine", "google"));
        EditorCommand.Text = Text(quick, "editorCommand", "code");
        VisibleResults.Text = (quick["visibleResults"]?.GetValue<int?>() ?? 12).ToString();
        SelectByTag(MonitorChoice, Text(quick, "monitor", "primary"));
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
        foreach (var box in new[] { PruneMissingItems, RecentFolders, FrequentFolders, OpenWindows, Bookmarks, BrowserHistory, EditorWorkspaces, Apps, Everything, SearchPaths, WebSearch, WindowsSettings, AzureRecent, AzureEnabled, AzurePullRequests, AzurePipelines, AzureWorkItems })
        {
            box.Checked += (_, _) => Changed();
            box.Unchecked += (_, _) => Changed();
        }
        VariablesGrid.CellEditEnding += (_, _) => Changed();
        // ボタンのほか、DataGrid 標準の Delete でも行が消える。
        _variables.CollectionChanged += (_, _) => Changed();
    }

    private void RebuildTree()
    {
        var root = new MenuNode("Main", [], _store.Items);
        AddSubmenus(root);
        MenuTree.Items.Clear();
        var item = CreateTreeItem(root, MenuFilter.Text.Trim());
        if (item is not null) MenuTree.Items.Add(item);
        if (_selectedMenu is null) SelectTreeItem(item);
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

    private static void SelectTreeItem(TreeViewItem? item)
    {
        if (item is null) return;
        item.IsSelected = true;
        item.Focus();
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
        _selectedMenu = (e.NewValue as TreeViewItem)?.Tag as MenuNode;
        RefreshItems();
    }

    private void MenuFilter_Changed(object sender, TextChangedEventArgs e) => RebuildTree();
    private void ItemSearch_Changed(object sender, TextChangedEventArgs e) => RefreshItems();
    private void ItemsGrid_DoubleClick(object sender, MouseButtonEventArgs e) => EditSelected();

    private void Add_Click(object sender, RoutedEventArgs e)
    {
        if (_selectedMenu is null || !string.IsNullOrWhiteSpace(ItemSearch.Text)) return;
        var kind = ((AddKind.SelectedItem as ComboBoxItem)?.Content as string) ?? "Folder";
        var editor = new ItemEditorWindow(kind, null) { Owner = this };
        if (editor.ShowDialog() != true || editor.Result is null) return;
        AddItem(editor.Result);
    }

    internal void AddItem(JsonObject item)
    {
        if (_selectedMenu is null) return;
        _selectedMenu.Items.Add(item);
        ItemsChanged();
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
            ItemsGrid.SelectedItem = _rows.FirstOrDefault(candidate => candidate.Index == row.Index);
            return;
        }
        var editor = new ItemEditorWindow(row.Type, row.Item) { Owner = this };
        if (editor.ShowDialog() != true || editor.Result is null || _selectedMenu is null) return;
        ReplaceItem(row.Index, editor.Result);
    }

    internal void ReplaceItem(int index, JsonObject item)
    {
        if (_selectedMenu is null) return;
        _selectedMenu.Items[index] = item;
        ItemsChanged();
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
        ItemsChanged();
    }

    private void Duplicate_Click(object sender, RoutedEventArgs e)
    {
        if (_selectedMenu is null || !string.IsNullOrWhiteSpace(ItemSearch.Text)) return;
        var rows = SelectedRows();
        foreach (var row in rows.OrderByDescending(row => row.Index)) _selectedMenu.Items.Insert(row.Index + 1, row.Item.DeepClone());
        if (rows.Count > 0) ItemsChanged();
    }

    private void Up_Click(object sender, RoutedEventArgs e) => MoveSelected(-1);
    private void Down_Click(object sender, RoutedEventArgs e) => MoveSelected(1);
    private void MoveSelected(int delta)
    {
        if (_selectedMenu is null || !string.IsNullOrWhiteSpace(ItemSearch.Text)) return;
        var rows = SelectedRows();
        if (rows.Count == 0 || (delta < 0 && rows[0].Index == 0) || (delta > 0 && rows[^1].Index == _selectedMenu.Items.Count - 1)) return;
        foreach (var row in delta < 0 ? rows : rows.AsEnumerable().Reverse())
        {
            // JsonArray は親を持つ要素を代入できないので、外してから入れ直す。
            _selectedMenu.Items.RemoveAt(row.Index);
            _selectedMenu.Items.Insert(row.Index + delta, row.Item);
        }
        ItemsChanged();
        // 続けて動かせるように、動かした項目を選び直す。
        var moved = rows.Select(row => row.Index + delta).ToHashSet();
        foreach (var row in _rows.Where(row => moved.Contains(row.Index))) ItemsGrid.SelectedItems.Add(row);
    }

    private void AddVariable_Click(object sender, RoutedEventArgs e) => _variables.Add(new VariableRow("", ""));
    private void RemoveVariable_Click(object sender, RoutedEventArgs e)
    {
        if (VariablesGrid.SelectedItem is VariableRow row) _variables.Remove(row);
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

    private static JsonArray LinesToArray(string value) => new(value
        .Split(['\r', '\n', ','], StringSplitOptions.RemoveEmptyEntries)
        .Select(line => (JsonNode?)line.Trim()).ToArray());

    private void CommitAzureProject()
    {
        if (_loading || _selectedAzureProject is null) return;
        var project = _selectedAzureProject.ProjectNode;
        project["organization"] = AzureOrganization.Text.Trim();
        project["project"] = AzureProject.Text.Trim();
        project["aliases"] = LinesToArray(AzureAliases.Text);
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

    internal void ApplyControls()
    {
        var settings = _store.Settings;
        var quick = Object(settings, "quickLaunch");
        CommitAzureProject();
        if (AzurePat.Password.Length > 0)
        {
            CredentialStore.Save(AzureConnectionOrganization.Text, AzurePat.Password);
            AzurePat.Clear();
            AzureConnectionStatus.Text = "PAT saved to Credential Manager.";
        }
        if (string.IsNullOrWhiteSpace(QuickLaunchHotkey.Text)) throw new InvalidDataException("Quick Launch hotkey is required.");
        if (string.IsNullOrWhiteSpace(EditorCommand.Text)) throw new InvalidDataException("Editor command is required.");
        if (!int.TryParse(VisibleResults.Text, out var visible) || visible is < 12 or > 24) throw new InvalidDataException("Visible results must be between 12 and 24.");
        settings.Remove("trigger");
        settings.Remove("menu");
        settings["pruneMissingItems"] = PruneMissingItems.IsChecked == true;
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
        foreach (var row in _variables)
        {
            if (string.IsNullOrWhiteSpace(row.Name)) throw new InvalidDataException("Variable name is required.");
            if (variables.ContainsKey(row.Name)) throw new InvalidDataException($"Variable name is duplicated: {row.Name}");
            variables[row.Name] = row.Value;
        }
    }

    private void Window_Drop(object sender, System.Windows.DragEventArgs e)
    {
        if (_selectedMenu is null || !string.IsNullOrWhiteSpace(ItemSearch.Text) || !e.Data.GetDataPresent(DataFormats.FileDrop)) return;
        foreach (var path in (string[])e.Data.GetData(DataFormats.FileDrop))
        {
            var info = new FileInfo(path);
            var isFolder = Directory.Exists(path);
            if (!isFolder && !info.Exists) continue;
            _selectedMenu.Items.Add(new JsonObject { ["type"] = isFolder ? "folder" : "file", ["name"] = Path.GetFileName(path), ["path"] = ConfigStore.EscapeLiteralPath(path) });
        }
        Changed();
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
