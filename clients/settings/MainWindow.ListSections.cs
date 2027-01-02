using System.Collections.ObjectModel;
using System.Text.Json.Nodes;
using System.Windows;

namespace Waypoint.Settings;

// 空欄の Quick Launch 一覧に出す区分と順序 (FR-9.1.1)
public partial class MainWindow
{
    public sealed class ListSectionItem(string key, string label, bool visible)
    {
        public string Key { get; } = key;
        public string Label { get; } = label;
        public bool Visible { get; set; } = visible;

        // ListBox の行の読み上げ名 (UI Automation) は ToString から取られる
        public override string ToString() => Label;
    }

    private static readonly (string Key, string Label)[] DefaultListSections =
    [
        ("recent", "Recent"),
        ("folders", "Folders"),
        ("openWindows", "Open windows"),
        ("bookmarks", "Bookmarks"),
        ("history", "Browser history"),
        ("apps", "Apps"),
    ];

    private readonly ObservableCollection<ListSectionItem> _listSections = [];
    // 将来のバージョンが追加した未知の区分キーをラウンドトリップで保持する。
    private readonly List<string> _unknownListSections = [];

    internal static (List<(string Key, bool Visible)> KnownSections, List<string> UnknownEntries) ResolveListSections(JsonArray? saved)
    {
        var known = new List<(string Key, bool Visible)>();
        var unknown = new List<string>();
        if (saved is not null)
        {
            foreach (var node in saved)
            {
                if (node is not JsonValue value || !value.TryGetValue<string>(out var key)) continue;
                if (DefaultListSections.Any(s => s.Key == key))
                {
                    if (known.All(s => s.Key != key)) known.Add((key, true));
                }
                else if (!unknown.Contains(key))
                {
                    unknown.Add(key);
                }
            }
        }
        // 保存に無い区分は非表示で末尾へ (未保存なら全部表示)
        foreach (var (key, _) in DefaultListSections)
        {
            if (known.All(s => s.Key != key)) known.Add((key, saved is null));
        }
        return (known, unknown);
    }

    private void LoadListSections(JsonObject quick)
    {
        ListSectionOrder.ItemsSource = _listSections;
        _listSections.Clear();
        _unknownListSections.Clear();
        var (knownSections, unknownEntries) = ResolveListSections(quick["listSections"] as JsonArray);
        foreach (var (key, visible) in knownSections)
        {
            _listSections.Add(new(key, DefaultListSections.First(s => s.Key == key).Label, visible));
        }
        _unknownListSections.AddRange(unknownEntries);
        ListSectionOrder.SelectedIndex = 0;
        UpdateListSectionControls();
    }

    private void SaveListSections(JsonObject quick)
    {
        var order = new JsonArray();
        foreach (var section in _listSections.Where(s => s.Visible)) order.Add((JsonNode?)section.Key);
        foreach (var key in _unknownListSections) order.Add((JsonNode?)key);
        quick["listSections"] = order;
    }

    private void UpdateListSectionControls()
    {
        var index = ListSectionOrder.SelectedIndex;
        MoveListSectionUp.IsEnabled = index > 0;
        MoveListSectionDown.IsEnabled = index >= 0 && index < _listSections.Count - 1;
    }

    private void ListSectionVisible_Click(object sender, RoutedEventArgs e) => Changed();

    private void MoveListSectionUp_Click(object sender, RoutedEventArgs e) => MoveListSection(-1);

    private void MoveListSectionDown_Click(object sender, RoutedEventArgs e) => MoveListSection(1);

    private void MoveListSection(int offset)
    {
        var index = ListSectionOrder.SelectedIndex;
        var destination = index + offset;
        if (index < 0 || destination < 0 || destination >= _listSections.Count) return;
        _listSections.Move(index, destination);
        ListSectionOrder.SelectedIndex = destination;
        UpdateListSectionControls();
        Changed();
    }
}
