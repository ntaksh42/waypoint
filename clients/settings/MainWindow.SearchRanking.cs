using System.Collections.ObjectModel;
using System.Text.Json.Nodes;
using System.Windows;

namespace Waypoint.Settings;

public partial class MainWindow
{
    private const string DefaultSearchRanking = "openTargetsFirst";
    private const string CustomSearchRanking = "custom";

    private sealed record SearchSource(string Key, string Label);

    private static readonly SearchSource[] DefaultSearchSources =
    [
        new("windows", "Open windows"),
        new("tabs", "Browser tabs"),
        new("folders", "Folders"),
        new("files", "Files and shell items"),
        new("bookmarks", "Bookmarks"),
        new("apps", "Apps"),
        new("commands", "Waypoint commands"),
        new("windowsSettings", "Windows settings"),
        new("azureDevOps", "Azure DevOps"),
    ];

    private readonly ObservableCollection<SearchSource> _searchSources = [];
    // 将来のバージョンが追加した未知の検索ソースキーをラウンドトリップで保持する。
    private readonly List<string> _unknownSearchSources = [];

    internal static (List<string> KnownOrder, List<string> UnknownEntries) ResolveSearchSourceOrder(JsonArray? savedOrder)
    {
        var defaultKeys = DefaultSearchSources.Select(source => source.Key).ToArray();
        var known = new List<string>();
        var unknown = new List<string>();
        if (savedOrder is not null)
        {
            foreach (var node in savedOrder)
            {
                if (node is not JsonValue value || !value.TryGetValue<string>(out var key)) continue;
                if (defaultKeys.Contains(key))
                {
                    if (!known.Contains(key)) known.Add(key);
                }
                else if (!unknown.Contains(key))
                {
                    unknown.Add(key);
                }
            }
        }
        foreach (var key in defaultKeys)
        {
            if (!known.Contains(key)) known.Add(key);
        }
        return (known, unknown);
    }

    private void LoadSearchRanking(JsonObject quick)
    {
        SelectByTagPreservingUnknown(SearchRankingChoice, Text(quick, "searchRanking", DefaultSearchRanking));
        SearchSourceOrder.ItemsSource = _searchSources;
        _searchSources.Clear();
        _unknownSearchSources.Clear();
        var (knownOrder, unknownEntries) = ResolveSearchSourceOrder(quick["searchSourceOrder"] as JsonArray);
        foreach (var key in knownOrder)
        {
            _searchSources.Add(DefaultSearchSources.First(source => source.Key == key));
        }
        _unknownSearchSources.AddRange(unknownEntries);
        SearchSourceOrder.SelectedIndex = 0;
        UpdateSearchRankingControls();
    }

    private void SaveSearchRanking(JsonObject quick)
    {
        quick["searchRanking"] = TagOf(SearchRankingChoice, DefaultSearchRanking);
        var order = new JsonArray();
        foreach (var source in _searchSources) order.Add((JsonNode?)source.Key);
        foreach (var key in _unknownSearchSources) order.Add((JsonNode?)key);
        quick["searchSourceOrder"] = order;
    }

    private void UpdateSearchRankingControls()
    {
        SearchSourcePriority.Visibility = TagOf(SearchRankingChoice, DefaultSearchRanking) == CustomSearchRanking
            ? Visibility.Visible : Visibility.Collapsed;
        var index = SearchSourceOrder.SelectedIndex;
        MoveSearchSourceUp.IsEnabled = index > 0;
        MoveSearchSourceDown.IsEnabled = index >= 0 && index < _searchSources.Count - 1;
    }

    private void MoveSearchSourceUp_Click(object sender, RoutedEventArgs e) => MoveSearchSource(-1);

    private void MoveSearchSourceDown_Click(object sender, RoutedEventArgs e) => MoveSearchSource(1);

    private void MoveSearchSource(int offset)
    {
        var index = SearchSourceOrder.SelectedIndex;
        var destination = index + offset;
        if (index < 0 || destination < 0 || destination >= _searchSources.Count) return;
        _searchSources.Move(index, destination);
        SearchSourceOrder.SelectedIndex = destination;
        UpdateSearchRankingControls();
        Changed();
    }
}
