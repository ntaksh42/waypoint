using System.Text.Json;
using System.Text.Json.Nodes;
using System.Windows;
using System.Windows.Controls;

namespace Waypoint.Settings;

public partial class MainWindow
{
    private int _azureScopeRequestVersion;
    private int _azureProjectRequestVersion;

    private async void SavePatAndLoad_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            CredentialStore.Save(AzureConnectionOrganization.Text, AzurePat.Password);
            AzurePat.Clear();
            await LoadAzureProjectsFromServer();
        }
        catch (Exception error) { AzureConnectionStatus.Text = error.Message; }
    }

    private async void LoadAzureProjects_Click(object sender, RoutedEventArgs e) =>
        await LoadAzureProjectsFromServer();

    private async Task LoadAzureProjectsFromServer()
    {
        var version = ++_azureProjectRequestVersion;
        var organization = AzureConnectionOrganization.Text.Trim();
        if (organization.Length == 0)
        {
            AzureConnectionStatus.Text = "Organization is required.";
            return;
        }
        bool CanApply()
        {
            if (version != _azureProjectRequestVersion) return false;
            if (organization.Equals(AzureConnectionOrganization.Text.Trim(), StringComparison.OrdinalIgnoreCase)) return true;
            AzureConnectionStatus.Text = "The organization changed. Load projects for the current organization.";
            return false;
        }
        try
        {
            AzureConnectionStatus.Text = "Loading projects...";
            var pat = await AzureCredential.ResolveAsync(organization, AzurePat.Password);
            if (!CanApply()) return;

            var available = await AwaitCurrentAzureProjectsAsync(AzureClient.LoadProjectsAsync(organization, pat), CanApply);
            if (available is null) return;
            AzureConnectionStatus.Text = $"Loaded {available.Count} project(s).";
            var picker = new AzureProjectPickerWindow(available) { Owner = this };
            var accepted = picker.ShowDialog() == true;
            if (!CanApply() || !accepted) return;
            foreach (var name in picker.Selected)
            {
                if (_azureProjects.Any(row => row.Organization.Equals(organization, StringComparison.OrdinalIgnoreCase) && row.Project.Equals(name, StringComparison.OrdinalIgnoreCase))) continue;
                var project = NewAzureProject(organization, name);
                Array(AzureSettings(), "projects").Add(project);
                _azureProjects.Add(new AzureProjectRow(project));
            }
            Changed();
            RebuildAzureTree();
        }
        catch (Exception error)
        {
            if (CanApply()) AzureConnectionStatus.Text = error.Message;
        }
    }

    internal static async Task<IReadOnlyList<string>?> AwaitCurrentAzureProjectsAsync(
        Task<IReadOnlyList<string>> load, Func<bool> canApply)
    {
        var available = await load;
        return canApply() ? available : null;
    }

    private void DeletePat_Click(object sender, RoutedEventArgs e)
    {
        try { CredentialStore.Delete(AzureConnectionOrganization.Text); AzureConnectionStatus.Text = "PAT removed from Credential Manager."; }
        catch (Exception error) { AzureConnectionStatus.Text = error.Message; }
    }

    private async void LoadRepositories_Click(object sender, RoutedEventArgs e) =>
        await ChooseAzureScopeAsync(AzureRepositories, "Interest repositories",
            "Choose repositories to include. Leave everything unchecked to search all repositories.",
            "Loading repositories...", "Repositories updated.", AzureClient.LoadRepositoriesAsync);

    private async void LoadAreas_Click(object sender, RoutedEventArgs e) =>
        await ChooseAzureScopeAsync(AzureAreas, "Interest areas",
            "Choose Area Paths to include. Filter searches the whole path; indentation shows the hierarchy.",
            "Loading area paths...", "Area paths updated.", AzureClient.LoadAreasAsync);

    private async void SuggestAreas_Click(object sender, RoutedEventArgs e) =>
        await ChooseAzureScopeAsync(AzureAreas, "Suggested interest areas",
            "Areas are ranked by your assigned Work Items. Check entries to add them to this project.",
            "Finding your assigned work items...", "Area paths updated from your suggestions.",
            async (organization, project, pat) =>
            {
                var suggestions = await AzureClient.LoadAssignedAreaSuggestionsAsync(organization, project, pat);
                return suggestions.Select(value => value[..value.LastIndexOf(" (", StringComparison.Ordinal)]).ToList();
            });

    internal readonly record struct AzureProjectScope(AzureProjectRow Row, string Organization, string Project)
    {
        internal bool Matches(AzureProjectRow? row, string organization, string project) =>
            ReferenceEquals(Row, row)
            && Organization.Equals(organization.Trim(), StringComparison.OrdinalIgnoreCase)
            && Project.Equals(project.Trim(), StringComparison.OrdinalIgnoreCase);
    }

    private async Task ChooseAzureScopeAsync(TextBox field, string title, string description,
        string loadingMessage, string successMessage,
        Func<string, string, string, Task<IReadOnlyList<string>>> load)
    {
        var version = ++_azureScopeRequestVersion;
        var organization = AzureOrganization.Text.Trim();
        var project = AzureProject.Text.Trim();
        if (_selectedAzureProject is not { } row || organization.Length == 0 || project.Length == 0)
        {
            AzureConnectionStatus.Text = "Select a watched project first.";
            return;
        }
        var scope = new AzureProjectScope(row, organization, project);
        bool CanApply()
        {
            if (version != _azureScopeRequestVersion) return false;
            if (scope.Matches(_selectedAzureProject, AzureOrganization.Text, AzureProject.Text)) return true;
            AzureConnectionStatus.Text = "The project selection changed. Choose again for the current project.";
            return false;
        }
        try
        {
            CommitAzureProject();
            AzureConnectionStatus.Text = loadingMessage;
            var pat = await AzureCredential.ResolveAsync(organization, organization.Equals(AzureConnectionOrganization.Text.Trim(), StringComparison.OrdinalIgnoreCase)
                ? AzurePat.Password : "");
            if (!CanApply()) return;

            var choices = await load(organization, project, pat);
            if (!CanApply()) return;
            var selected = LinesToArray(field.Text).Select(value => value!.GetValue<string>());
            var picker = new MultiSelectWindow(title, description, choices, selected) { Owner = this };
            var accepted = picker.ShowDialog() == true;
            if (!CanApply() || !accepted) return;
            field.Text = string.Join(Environment.NewLine, picker.Selected);
            AzureConnectionStatus.Text = successMessage;
            Changed();
        }
        catch (Exception error)
        {
            if (CanApply()) AzureConnectionStatus.Text = error.Message;
        }
    }

    private async void SuggestPriorities_Click(object sender, RoutedEventArgs e)
    {
        CommitAzureProject();
        if (_azureProjects.Count == 0) { AzureConnectionStatus.Text = "Add watched projects before suggesting priorities."; return; }
        try
        {
            AzureConnectionStatus.Text = "Checking recent work-item activity...";
            var typedOrganization = AzureConnectionOrganization.Text.Trim();
            var typedPat = AzurePat.Password;
            async Task<int> CountRecent(string organization, string project)
            {
                var pat = await AzureCredential.ResolveAsync(organization,
                    organization.Equals(typedOrganization, StringComparison.OrdinalIgnoreCase) ? typedPat : "");
                return await AzureClient.CountRecentAssignedWorkItemsAsync(organization, project, pat);
            }
            if (!await TrySuggestAzurePrioritiesAsync(_azureProjects, CountRecent, CommitAzureProject))
            {
                AzureConnectionStatus.Text = "Projects or their priorities changed. Run the suggestion again.";
                return;
            }
            LoadAzureProjects();
            AzureConnectionStatus.Text = "Priorities suggested from your work items changed in the last 90 days. Save to apply.";
            Changed();
        }
        catch (Exception error) { AzureConnectionStatus.Text = error.Message; }
    }

    internal static async Task<bool> TrySuggestAzurePrioritiesAsync(IReadOnlyList<AzureProjectRow> projects,
        Func<string, string, Task<int>> countRecent, Action commitCurrentProject)
    {
        var original = projects.Select(row => (Scope: new AzureProjectScope(row, row.Organization, row.Project), row.Priority)).ToArray();
        var activity = new List<(AzureProjectScope Scope, int Count)>();
        foreach (var (scope, _) in original)
            activity.Add((scope, await countRecent(scope.Organization, scope.Project)));

        commitCurrentProject();
        if (projects.Count != original.Length || !projects.Zip(original).All(pair =>
            pair.Second.Scope.Matches(pair.First, pair.First.Organization, pair.First.Project) && pair.First.Priority == pair.Second.Priority))
            return false;

        var ordered = activity.OrderByDescending(value => value.Count)
            .ThenBy(value => value.Scope.Project, StringComparer.OrdinalIgnoreCase).ToArray();
        for (var priority = 0; priority < ordered.Length; priority++)
            ordered[priority].Scope.Row.ProjectNode["priority"] = priority;
        return true;
    }

    private void ExportAzureProjects_Click(object sender, RoutedEventArgs e)
    {
        // 編集中のプロジェクトの入力欄はまだ JSON へ書き戻されていない。
        // 他の Azure 操作と同じく先に確定させないと、直前の編集を欠いた
        // 内容を書き出してしまう。
        CommitAzureProject();
        var dialog = new Microsoft.Win32.SaveFileDialog { FileName = "azure-devops-projects.json", Filter = "JSON files (*.json)|*.json" };
        if (dialog.ShowDialog(this) != true) return;
        try
        {
            File.WriteAllText(dialog.FileName, Array(AzureSettings(), "projects").ToJsonString(new JsonSerializerOptions { WriteIndented = true }));
            AzureConnectionStatus.Text = $"Exported {_azureProjects.Count} project(s).";
        }
        catch (Exception error)
        {
            AzureConnectionStatus.Text = error.Message;
            MessageBox.Show(this, error.Message, "Export Azure DevOps projects", MessageBoxButton.OK, MessageBoxImage.Error);
        }
    }

    private void ImportAzureProjects_Click(object sender, RoutedEventArgs e)
    {
        var dialog = new Microsoft.Win32.OpenFileDialog { Filter = "JSON files (*.json)|*.json" };
        if (dialog.ShowDialog(this) != true) return;
        try
        {
            if (JsonNode.Parse(File.ReadAllText(dialog.FileName)) is not JsonArray projects) throw new InvalidDataException("The file must contain a JSON array of projects.");
            // 取り込む前に要素を検証する。オブジェクト以外をそのまま設定へ
            // 入れると、一覧には出ない (OfType<JsonObject>) のに保存時だけ
            // config.json へ書かれ、常駐部のパースを壊す。
            var imported = new JsonArray();
            foreach (var project in projects)
            {
                if (project is not JsonObject entry) throw new InvalidDataException("Every entry must be a JSON object.");
                ValidateImportedProject(entry);
                imported.Add(entry.DeepClone());
            }
            AzureSettings()["projects"] = imported;
            LoadAzureProjects();
            AzureConnectionStatus.Text = $"Imported {_azureProjects.Count} project(s).";
            Changed();
        }
        catch (Exception error) { MessageBox.Show(this, error.Message, "Import Azure DevOps projects", MessageBoxButton.OK, MessageBoxImage.Error); }
    }

    // 常駐部 (AzureDevOpsProject) が読めない型・範囲を拒否する。1 件でも
    // 型が合わないと config 全体のパースが失敗するため (priority: -1 など)。
    private static void ValidateImportedProject(JsonObject entry)
    {
        static bool IsString(JsonNode? node) => node is JsonValue value && value.TryGetValue<string>(out _);
        if (!IsString(entry["organization"]) || !IsString(entry["project"]))
            throw new InvalidDataException("Every entry must have string \"organization\" and \"project\".");
        if (entry.TryGetPropertyValue("priority", out var priority)
            && !(priority is JsonValue p && p.TryGetValue<int>(out var number) && number >= 0))
            throw new InvalidDataException("\"priority\" must be a non-negative integer.");
        foreach (var key in new[] { "includePullRequests", "includePipelines", "includeWorkItems" })
            if (entry.TryGetPropertyValue(key, out var flag) && !(flag is JsonValue v && v.TryGetValue<bool>(out _)))
                throw new InvalidDataException($"\"{key}\" must be true or false.");
        foreach (var key in new[] { "aliases", "interestRepositories", "interestAreas", "interestIterations" })
            if (entry.TryGetPropertyValue(key, out var list) && !(list is JsonArray array && array.All(IsString)))
                throw new InvalidDataException($"\"{key}\" must be an array of strings.");
    }

    private static JsonObject NewAzureProject(string organization, string project) => new()
    {
        ["organization"] = organization, ["project"] = project, ["aliases"] = new JsonArray(), ["priority"] = 0,
        ["includePullRequests"] = true, ["includePipelines"] = true, ["includeWorkItems"] = true,
        ["interestRepositories"] = new JsonArray(), ["interestAreas"] = new JsonArray(), ["interestIterations"] = new JsonArray(),
    };
}
