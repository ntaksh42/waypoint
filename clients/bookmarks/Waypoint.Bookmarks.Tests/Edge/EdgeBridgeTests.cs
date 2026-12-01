using System.IO.Pipes;
using System.Text.Json;
using Waypoint.Bookmarks.Core.Diagnostics;
using Waypoint.Bookmarks.Core.Editing;
using Waypoint.Bookmarks.Edge;
using Waypoint.Bookmarks.Edge.Protocol;

namespace Waypoint.Bookmarks.Tests.Edge;

public class EdgeBridgeTests
{
    [Theory]
    [InlineData("")]
    [InlineData("{}")]
    [InlineData("{\"type\":\"snapshot\",\"tree\":{}}")]
    [InlineData("{\"type\":\"snapshot\",\"tree\":[{\"title\":\"Unnamed\"}]}")]
    public async Task An_unrecognized_message_does_not_stop_later_bookmark_updates(string unexpected)
    {
        var name = "waypoint-test-" + Guid.NewGuid().ToString("N");
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        var bridge = new EdgeBridge(NullLog.Instance, name);
        var received = new TaskCompletionSource<BookmarkSnapshot>(TaskCreationOptions.RunContinuationsAsynchronously);
        bridge.SnapshotReceived += snapshot => received.TrySetResult(snapshot);
        var running = bridge.RunAsync(timeout.Token);
        try
        {
            using var client = new NamedPipeClientStream(".", name, PipeDirection.InOut, PipeOptions.Asynchronous);
            await client.ConnectAsync(timeout.Token);
            Assert.NotNull(await Framing.ReadFrameAsync(client, timeout.Token));
            await Framing.WriteFrameAsync(client, System.Text.Encoding.UTF8.GetBytes(unexpected), timeout.Token);
            await Framing.WriteFrameAsync(client,
                """{"type":"snapshot","tree":[{"id":"1","title":"Updated bookmarks"}]}"""u8.ToArray(), timeout.Token);

            var snapshot = await received.Task.WaitAsync(timeout.Token);
            Assert.Equal("Updated bookmarks", Assert.Single(snapshot.Tree.Roots).Title);
        }
        finally
        {
            timeout.Cancel();
            await running;
        }
    }

    [Fact]
    public async Task A_legacy_snapshot_request_fails_when_the_connection_closes()
    {
        var name = "waypoint-test-" + Guid.NewGuid().ToString("N");
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        var bridge = new EdgeBridge(NullLog.Instance, name);
        var running = bridge.RunAsync(timeout.Token);
        try
        {
            Task<BookmarkSnapshot> refresh;
            using (var client = new NamedPipeClientStream(".", name, PipeDirection.InOut, PipeOptions.Asynchronous))
            {
                await client.ConnectAsync(timeout.Token);
                Assert.NotNull(await Framing.ReadFrameAsync(client, timeout.Token));
                refresh = bridge.RequestSnapshotAsync(timeout.Token);
                Assert.NotNull(await Framing.ReadFrameAsync(client, timeout.Token));
            }

            await Assert.ThrowsAsync<IOException>(() => refresh);
        }
        finally
        {
            timeout.Cancel();
            await running;
        }
    }

    [Fact]
    public async Task An_edit_gateway_cannot_write_to_a_reconnected_profile()
    {
        var name = "waypoint-test-" + Guid.NewGuid().ToString("N");
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        var bridge = new EdgeBridge(NullLog.Instance, name);
        var disconnected = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        bridge.ConnectionChanged += connected => { if (!connected) disconnected.TrySetResult(); };
        var running = bridge.RunAsync(timeout.Token);
        try
        {
            IBookmarkGateway firstGateway;
            using (var first = new NamedPipeClientStream(".", name, PipeDirection.InOut, PipeOptions.Asynchronous))
            {
                await first.ConnectAsync(timeout.Token);
                Assert.NotNull(await Framing.ReadFrameAsync(first, timeout.Token));
                firstGateway = bridge.OpenEditGateway();
            }
            await disconnected.Task.WaitAsync(timeout.Token);
            using var second = new NamedPipeClientStream(".", name, PipeDirection.InOut, PipeOptions.Asynchronous);
            await second.ConnectAsync(timeout.Token);
            Assert.NotNull(await Framing.ReadFrameAsync(second, timeout.Token));

            await Assert.ThrowsAsync<IOException>(() => firstGateway.RemoveAsync("same-id", recursive: false));
        }
        finally
        {
            timeout.Cancel();
            await running;
        }
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task The_refresh_returns_the_requested_snapshot(bool correlatesSnapshots)
    {
        var name = "waypoint-test-" + Guid.NewGuid().ToString("N");
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        var bridge = new EdgeBridge(NullLog.Instance, name);
        var initial = new TaskCompletionSource<BookmarkSnapshot>(TaskCreationOptions.RunContinuationsAsynchronously);
        bridge.SnapshotReceived += snapshot => initial.TrySetResult(snapshot);
        var running = bridge.RunAsync(timeout.Token);
        try
        {
            using var client = new NamedPipeClientStream(".", name, PipeDirection.InOut, PipeOptions.Asynchronous);
            await client.ConnectAsync(timeout.Token);
            Assert.NotNull(await Framing.ReadFrameAsync(client, timeout.Token));
            await SendSnapshot("initial");
            await initial.Task.WaitAsync(timeout.Token);

            var refresh = bridge.RequestSnapshotAsync(timeout.Token);
            var bytes = await Framing.ReadFrameAsync(client, timeout.Token);
            using var request = JsonDocument.Parse(bytes!);
            Assert.Equal("requestSnapshot", request.RootElement.GetProperty("type").GetString());
            if (correlatesSnapshots) await SendSnapshot("independent update");
            var requestId = request.RootElement.GetProperty("reqId").GetInt32();
            await SendSnapshot("requested", correlatesSnapshots ? requestId : null);

            var result = await refresh;
            Assert.Equal("requested", Assert.Single(result.Tree.Roots).Title);

            Task SendSnapshot(string title, int? id = null)
            {
                var snapshot = new Dictionary<string, object>
                {
                    ["type"] = "snapshot",
                    ["tree"] = new[] { new { id = "1", title, parentId = "0" } },
                    ["correlatesSnapshots"] = correlatesSnapshots,
                };
                if (id is int value) snapshot["reqId"] = value;
                return Framing.WriteFrameAsync(client, JsonSerializer.SerializeToUtf8Bytes(snapshot), timeout.Token);
            }
        }
        finally
        {
            timeout.Cancel();
            await running;
        }
    }
}
