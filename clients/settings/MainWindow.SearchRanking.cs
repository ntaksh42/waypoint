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

    private void LoadSearchRanking(JsonObject quick)
    {
        SelectByTag(SearchRankingChoice, Text(quick, "searchRanking", DefaultSearchRanking));
        SearchSourceOrder.ItemsSource = _searchSources;
        _searchSources.Clear();
        if (quick["searchSourceOrder"] is JsonArray savedOrder)
        {
            foreach (var node in savedOrder)
            {
                if (node is JsonValue value && value.TryGetValue<string>(out var key)
                    && DefaultSearchSources.FirstOrDefault(source => source.Key == key) is { } match
                    && !_searchSources.Contains(match))
                {
                    _searchSources.Add(match);
                }
            }
        }
        foreach (var source in DefaultSearchSources)
        {
            if (!_searchSources.Contains(source)) _searchSources.Add(source);
        }
        SearchSourceOrder.SelectedIndex = 0;
        UpdateSearchRankingControls();
    }

    private void SaveSearchRanking(JsonObject quick)
    {
        quick["searchRanking"] = TagOf(SearchRankingChoice, DefaultSearchRanking);
        var order = new JsonArray();
        foreach (var source in _searchSources) order.Add((JsonNode?)source.Key);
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
