using System.ComponentModel;
using System.Text;
using System.Text.Json.Nodes;
using System.Windows;

namespace Waypoint.Settings;

public partial class FolderImportWindow : Window
{
    private FolderImportNode? _root;
    private readonly bool _hasUnresolvedConfiguredPath;
    public JsonObject? ResultItem { get; private set; }
    public List<JsonObject>? ResultChildren { get; private set; }

    public FolderImportWindow()
    {
        InitializeComponent();
        ClearPreview();
        RootPath.TextChanged += (_, _) => ClearPreview();
        Depth.SelectionChanged += (_, _) => ClearPreview();
    }

    public FolderImportWindow(string rootPath, Func<string, string?>? findVariable = null) : this()
    {
        var resolved = ResolveConfiguredPath(rootPath, findVariable);
        _hasUnresolvedConfiguredPath = resolved is null;
        RootPath.Text = resolved ?? rootPath;
        Title = $"Import subfolders — {System.IO.Path.GetFileName(RootPath.Text.TrimEnd(System.IO.Path.DirectorySeparatorChar))}";
        RootPath.IsReadOnly = true;
        BrowseButton.IsEnabled = false;
        Loaded += (_, _) => Preview_Click(this, new RoutedEventArgs());
    }

    internal static string? ResolveConfiguredPath(string path, Func<string, string?>? findVariable)
    {
        // 常駐部と同じく、ユーザー変数を展開した後で環境変数を展開する。
        var withUserVariables = ExpandTokens(path, '{', '}', name =>
            findVariable?.Invoke(name) ?? (name.Length == 0 ? "{" : null));
        return withUserVariables is null ? null : ExpandTokens(withUserVariables, '%', '%', name =>
            name.Length == 0 ? "%" : Environment.GetEnvironmentVariable(name));
    }

    private static string? ExpandTokens(string path, char opening, char closing, Func<string, string?> resolve)
    {
        var start = path.IndexOf(opening);
        if (start < 0) return path;
        var result = new StringBuilder(path.Length);
        var copied = 0;
        while (start >= 0)
        {
            var end = path.IndexOf(closing, start + 1);
            if (end < 0 || resolve(path[(start + 1)..end]) is not { } value) return null;
            result.Append(path.AsSpan(copied, start - copied)).Append(value);
            copied = end + 1;
            start = path.IndexOf(opening, copied);
        }
        return result.Append(path.AsSpan(copied)).ToString();
    }

    private void Browse_Click(object sender, RoutedEventArgs e)
    {
        var dialog = new System.Windows.Forms.FolderBrowserDialog();
        if (dialog.ShowDialog() == System.Windows.Forms.DialogResult.OK) RootPath.Text = dialog.SelectedPath;
    }

    private void Preview_Click(object sender, RoutedEventArgs e)
    {
        ClearPreview();
        try
        {
            if (_hasUnresolvedConfiguredPath) throw new InvalidDataException("The folder path contains an unresolved variable.");
            if (!int.TryParse((Depth.SelectedItem as System.Windows.Controls.ComboBoxItem)?.Content?.ToString(), out var depth)) depth = 2;
            _root = FolderImportNode.Scan(RootPath.Text.Trim(), depth);
            PreviewTree.ItemsSource = new[] { _root };
            ImportButton.IsEnabled = true;
        }
        catch (Exception error) { MessageBox.Show(this, error.Message, "Import", MessageBoxButton.OK, MessageBoxImage.Warning); }
    }

    private void ClearPreview()
    {
        _root = null;
        PreviewTree.ItemsSource = null;
        ImportButton.IsEnabled = false;
    }

    private void Import_Click(object sender, RoutedEventArgs e)
    {
        if (_root is null || !int.TryParse((Depth.SelectedItem as System.Windows.Controls.ComboBoxItem)?.Content?.ToString(), out _)) { MessageBox.Show(this, "Preview a folder before importing.", "Import", MessageBoxButton.OK, MessageBoxImage.Warning); return; }
        ResultItem = _root.ToItem();
        ResultChildren = _root.Children.Select(child => child.ToItem()).Where(child => child is not null).Cast<JsonObject>().ToList();
        if (ResultItem is null) { MessageBox.Show(this, "Select at least one folder to import.", "Import", MessageBoxButton.OK, MessageBoxImage.Warning); return; }
        DialogResult = true;
    }
}

public sealed class FolderImportNode(string name, string path) : INotifyPropertyChanged
{
    private string _name = name;
    private bool _included = true;
    public string Name { get => _name; set { _name = value; PropertyChanged?.Invoke(this, new(nameof(Name))); } }
    public string Path { get; } = path;
    public bool Included { get => _included; set { _included = value; PropertyChanged?.Invoke(this, new(nameof(Included))); } }
    public List<FolderImportNode> Children { get; } = [];
    public event PropertyChangedEventHandler? PropertyChanged;

    public static FolderImportNode Scan(string root, int depth)
    {
        if (string.IsNullOrWhiteSpace(root) || !Directory.Exists(root)) throw new InvalidDataException("The selected path is not a folder.");
        return ScanNode(System.IO.Path.GetFullPath(root), depth);
    }

    private static FolderImportNode ScanNode(string path, int remaining)
    {
        var node = new FolderImportNode(System.IO.Path.GetFileName(path.TrimEnd(System.IO.Path.DirectorySeparatorChar)) is { Length: > 0 } name ? name : path, path);
        if (remaining == 0) return node;
        foreach (var child in Directory.EnumerateDirectories(path).OrderBy(value => value, StringComparer.OrdinalIgnoreCase))
        {
            try
            {
                if ((File.GetAttributes(child) & FileAttributes.ReparsePoint) != 0) continue;
                node.Children.Add(ScanNode(child, remaining - 1));
            }
            catch (Exception error) when (error is UnauthorizedAccessException or IOException or DirectoryNotFoundException) { }
        }
        return node;
    }

    public JsonObject? ToItem()
    {
        if (!Included) return null;
        var children = Children.Select(child => child.ToItem()).Where(child => child is not null).Cast<JsonObject>().ToList();
        var folder = new JsonObject { ["type"] = "folder", ["name"] = Name, ["path"] = ConfigStore.EscapeLiteralPath(Path) };
        if (children.Count == 0) return folder;
        var items = new JsonArray { folder };
        foreach (var child in children) items.Add(child);
        return new JsonObject { ["type"] = "submenu", ["name"] = Name, ["items"] = items };
    }
}
