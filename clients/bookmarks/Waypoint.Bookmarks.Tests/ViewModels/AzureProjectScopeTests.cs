using System.Text.Json.Nodes;
using Waypoint.Settings;

namespace Waypoint.Bookmarks.Tests.ViewModels;

public class AzureProjectScopeTests
{
    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task Only_the_current_project_list_request_can_open_the_picker(bool isStillCurrent)
    {
        var response = new TaskCompletionSource<IReadOnlyList<string>>(TaskCreationOptions.RunContinuationsAsynchronously);
        var current = true;
        var choices = MainWindow.AwaitCurrentAzureProjectsAsync(response.Task, () => current);

        current = isStillCurrent;
        response.SetResult(new[] { "Project from the request" });

        var result = await choices;
        if (isStillCurrent) Assert.Equal(new[] { "Project from the request" }, result);
        else Assert.Null(result);
    }

    [Fact]
    public void Assigned_area_suggestions_query_only_the_selected_project()
    {
        var query = AzureClient.AssignedAreaWiql("O'Brien project");

        Assert.Contains("[System.TeamProject] = 'O''Brien project'", query);
        Assert.Contains("[System.AssignedTo] = @Me", query);
    }

    [Fact]
    public void Loaded_choices_still_belong_to_the_same_project_after_case_and_whitespace_edits()
    {
        var row = new AzureProjectRow(new JsonObject());
        var request = new MainWindow.AzureProjectScope(row, "Organization", "Project");

        Assert.True(request.Matches(row, " organization ", "project"));
    }

    [Fact]
    public void Loaded_choices_cannot_be_used_after_switching_or_renaming_the_project()
    {
        var row = new AzureProjectRow(new JsonObject());
        var request = new MainWindow.AzureProjectScope(row, "Organization", "Old project");

        Assert.False(request.Matches(new AzureProjectRow(new JsonObject()), "Organization", "Old project"));
        Assert.False(request.Matches(row, "Organization", "New project"));
        Assert.False(request.Matches(row, "Other organization", "Old project"));
        Assert.False(request.Matches(null, "Organization", "Old project"));
    }

    [Fact]
    public async Task Priority_suggestion_preserves_project_details_edited_during_loading()
    {
        var first = Project("First", 0);
        var second = Project("Second", 1);
        var response = new TaskCompletionSource<int>(TaskCreationOptions.RunContinuationsAsynchronously);
        var ranking = MainWindow.TrySuggestAzurePrioritiesAsync([first, second], (_, project) =>
            project == "First" ? response.Task : Task.FromResult(10),
            () => first.ProjectNode["aliases"] = new JsonArray(JsonValue.Create("changed while loading")));

        Assert.False(ranking.IsCompleted);
        response.SetResult(1);

        Assert.True(await ranking);
        Assert.Equal(1, first.Priority);
        Assert.Equal(0, second.Priority);
        Assert.Equal("changed while loading", first.ProjectNode["aliases"]![0]!.GetValue<string>());
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task Priority_suggestion_does_not_replace_edits_to_the_ranking_input(bool changeRows)
    {
        var first = Project("First", 0);
        var second = Project("Second", 1);
        var projects = new List<AzureProjectRow> { first, second };
        var response = new TaskCompletionSource<int>(TaskCreationOptions.RunContinuationsAsynchronously);
        var ranking = MainWindow.TrySuggestAzurePrioritiesAsync(projects, (_, project) =>
            project == "First" ? response.Task : Task.FromResult(10), () => { });

        if (changeRows) projects.Remove(second);
        else first.ProjectNode["priority"] = 7;
        response.SetResult(1);

        Assert.False(await ranking);
        Assert.Equal(changeRows ? 0 : 7, first.Priority);
        Assert.Equal(1, second.Priority);
    }

    private static AzureProjectRow Project(string name, int priority) =>
        new(new JsonObject { ["organization"] = "Organization", ["project"] = name, ["priority"] = priority });
}
