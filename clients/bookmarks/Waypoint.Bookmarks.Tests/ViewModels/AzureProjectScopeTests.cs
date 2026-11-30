using System.Text.Json.Nodes;
using Waypoint.Settings;

namespace Waypoint.Bookmarks.Tests.ViewModels;

public class AzureProjectScopeTests
{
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
}
