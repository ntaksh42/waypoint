using System.Collections.Concurrent;
using System.IO.Pipes;
using System.Text.Json;
using Waypoint.Bookmarks.Core.Diagnostics;
using Waypoint.Bookmarks.Core.Editing;
using Waypoint.Bookmarks.Edge;
using Waypoint.Bookmarks.Edge.Protocol;

namespace Waypoint.Bookmarks.Tests.Edge;

public class EdgeBridgeTests
{
    [Fact]
    public async Task Accepts_a_snapshot_of_two_hundred_nested_bookmark_folders()
    {
        const int depth = 200;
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

            var json = new System.Text.StringBuilder("{\"type\":\"snapshot\",\"tree\":[");
            for (var folder = 0; folder < depth; folder++)
                json.Append($"{{\"id\":\"{folder}\",\"children\":[");
            json.Append("{\"id\":\"leaf\",\"url\":\"https://example.test\"}");
            for (var folder = 0; folder < depth; folder++) json.Append("]}");
            json.Append("]}");
            await Framing.WriteFrameAsync(client, System.Text.Encoding.UTF8.GetBytes(json.ToString()), timeout.Token);
            await Framing.WriteFrameAsync(client,
                """{"type":"snapshot","tree":[{"id":"fallback"}]}"""u8.ToArray(), timeout.Token);

            var snapshot = await received.Task.WaitAsync(timeout.Token);
            Assert.Equal(depth, snapshot.Tree.Folders.Count());
            Assert.Equal("leaf", Assert.Single(snapshot.Tree.Bookmarks).Id);
        }
        finally
        {
            timeout.Cancel();
            await running;
        }
    }

    [Fact]
    public async Task A_snapshot_reply_from_a_previous_editor_is_ignored()
    {
        var name = "waypoint-test-" + Guid.NewGuid().ToString("N");
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        var previous = new EdgeBridge(NullLog.Instance, name);
        JsonElement previousRequestId;
        using (var stopPrevious = CancellationTokenSource.CreateLinkedTokenSource(timeout.Token))
        {
            var running = previous.RunAsync(stopPrevious.Token);
            try
            {
                using var client = new NamedPipeClientStream(".", name, PipeDirection.InOut, PipeOptions.Asynchronous);
                await client.ConnectAsync(timeout.Token);
                Assert.NotNull(await Framing.ReadFrameAsync(client, timeout.Token));
                var pending = previous.RequestSnapshotAsync(timeout.Token);
                previousRequestId = await ReadRequestId(client);
                stopPrevious.Cancel();
                await Assert.ThrowsAsync<IOException>(() => pending);
            }
            finally
            {
                stopPrevious.Cancel();
                await running;
            }
        }

        var current = new EdgeBridge(NullLog.Instance, name);
        var initial = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var titles = new ConcurrentQueue<string>();
        current.SnapshotReceived += snapshot =>
        {
            titles.Enqueue(Assert.Single(snapshot.Tree.Roots).Title);
            initial.TrySetResult();
        };
        var runningCurrent = current.RunAsync(timeout.Token);
        try
        {
            using var client = new NamedPipeClientStream(".", name, PipeDirection.InOut, PipeOptions.Asynchronous);
            await client.ConnectAsync(timeout.Token);
            Assert.NotNull(await Framing.ReadFrameAsync(client, timeout.Token));
            await SendSnapshot(client, "Initial", null);
            await initial.Task.WaitAsync(timeout.Token);

            var pending = current.RequestSnapshotAsync(timeout.Token);
            var currentId = await ReadRequestId(client);
            await SendSnapshot(client, "Previous reply", previousRequestId);
            await SendSnapshot(client, "Current reply", currentId);

            var snapshot = await pending;
            Assert.Equal("Current reply", Assert.Single(snapshot.Tree.Roots).Title);
            Assert.Equal(new[] { "Initial", "Current reply" }, titles.ToArray());

            var create = current.CreateAsync("1", "Example", "https://example.test", null);
            var createId = await ReadRequestId(client);
            await SendResult(client, previousRequestId, "previous-id");
            await SendResult(client, createId, "created-id");
            Assert.Equal("created-id", await create);
        }
        finally
        {
            timeout.Cancel();
            await runningCurrent;
        }

        async Task<JsonElement> ReadRequestId(Stream pipe)
        {
            var bytes = await Framing.ReadFrameAsync(pipe, timeout.Token);
            using var request = JsonDocument.Parse(bytes!);
            return request.RootElement.GetProperty("reqId").Clone();
        }

        Task SendSnapshot(Stream pipe, string title, JsonElement? id) => Framing.WriteFrameAsync(pipe,
            JsonSerializer.SerializeToUtf8Bytes(new
            {
                type = "snapshot", reqId = id, correlatesSnapshots = true,
                tree = new[] { new { id = "1", title } },
            }), timeout.Token);

        Task SendResult(Stream pipe, JsonElement requestId, string id) => Framing.WriteFrameAsync(pipe,
            JsonSerializer.SerializeToUtf8Bytes(new { type = "result", reqId = requestId, ok = true, id }), timeout.Token);
    }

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
            var requestId = request.RootElement.GetProperty("reqId").GetString();
            await SendSnapshot("requested", correlatesSnapshots ? requestId : null);

            var result = await refresh;
            Assert.Equal("requested", Assert.Single(result.Tree.Roots).Title);

            Task SendSnapshot(string title, string? id = null)
            {
                var snapshot = new Dictionary<string, object>
                {
                    ["type"] = "snapshot",
                    ["tree"] = new[] { new { id = "1", title, parentId = "0" } },
                    ["correlatesSnapshots"] = correlatesSnapshots,
                };
                if (id is not null) snapshot["reqId"] = id;
                return Framing.WriteFrameAsync(client, JsonSerializer.SerializeToUtf8Bytes(snapshot), timeout.Token);
            }
        }
        finally
        {
            timeout.Cancel();
            await running;
        }
    }

    [Fact]
    public async Task Out_of_order_unsolicited_snapshots_do_not_overwrite_newer_state()
    {
        var name = "waypoint-test-" + Guid.NewGuid().ToString("N");
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        var bridge = new EdgeBridge(NullLog.Instance, name);
        var titles = new ConcurrentQueue<string>();
        var second = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        bridge.SnapshotReceived += snapshot =>
        {
            var title = Assert.Single(snapshot.Tree.Roots).Title;
            titles.Enqueue(title);
            if (title == "seq-3") second.TrySetResult();
        };
        var running = bridge.RunAsync(timeout.Token);
        try
        {
            using var client = new NamedPipeClientStream(".", name, PipeDirection.InOut, PipeOptions.Asynchronous);
            await client.ConnectAsync(timeout.Token);
            Assert.NotNull(await Framing.ReadFrameAsync(client, timeout.Token));

            await Send(2, "seq-2");
            await Send(1, "seq-1");
            await Send(3, "seq-3");
            await second.Task.WaitAsync(timeout.Token);

            Assert.Equal(new[] { "seq-2", "seq-3" }, titles.ToArray());
            Assert.Equal("seq-3", Assert.Single(bridge.LatestSnapshot!.Tree.Roots).Title);

            Task Send(long seq, string title) => Framing.WriteFrameAsync(client,
                JsonSerializer.SerializeToUtf8Bytes(new
                {
                    type = "snapshot", seq, correlatesSnapshots = true,
                    tree = new[] { new { id = "1", title } },
                }), timeout.Token);
        }
        finally
        {
            timeout.Cancel();
            await running;
        }
    }

    [Fact]
    public async Task A_correlated_unsolicited_snapshot_does_not_resolve_a_refresh_before_the_first_snapshot()
    {
        var name = "waypoint-test-" + Guid.NewGuid().ToString("N");
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        var bridge = new EdgeBridge(NullLog.Instance, name);
        var running = bridge.RunAsync(timeout.Token);
        try
        {
            using var client = new NamedPipeClientStream(".", name, PipeDirection.InOut, PipeOptions.Asynchronous);
            await client.ConnectAsync(timeout.Token);
            Assert.NotNull(await Framing.ReadFrameAsync(client, timeout.Token));

            var refresh = bridge.RequestSnapshotAsync(timeout.Token);
            var bytes = await Framing.ReadFrameAsync(client, timeout.Token);
            using var request = JsonDocument.Parse(bytes!);
            var requestId = request.RootElement.GetProperty("reqId").GetString()!;

            await Framing.WriteFrameAsync(client, JsonSerializer.SerializeToUtf8Bytes(new
            {
                type = "snapshot", seq = 1, correlatesSnapshots = true,
                tree = new[] { new { id = "1", title = "unsolicited" } },
            }), timeout.Token);
            await Framing.WriteFrameAsync(client, JsonSerializer.SerializeToUtf8Bytes(new
            {
                type = "snapshot", reqId = requestId, seq = 2, correlatesSnapshots = true,
                tree = new[] { new { id = "1", title = "requested" } },
            }), timeout.Token);

            var snapshot = await refresh.WaitAsync(timeout.Token);
            Assert.Equal("requested", Assert.Single(snapshot.Tree.Roots).Title);
        }
        finally
        {
            timeout.Cancel();
            await running;
        }
    }

    [Fact]
    public async Task A_snapshot_error_fails_the_matching_refresh_request()
    {
        var name = "waypoint-test-" + Guid.NewGuid().ToString("N");
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        var bridge = new EdgeBridge(NullLog.Instance, name);
        var running = bridge.RunAsync(timeout.Token);
        try
        {
            using var client = new NamedPipeClientStream(".", name, PipeDirection.InOut, PipeOptions.Asynchronous);
            await client.ConnectAsync(timeout.Token);
            Assert.NotNull(await Framing.ReadFrameAsync(client, timeout.Token));

            var refresh = bridge.RequestSnapshotAsync(timeout.Token);
            var bytes = await Framing.ReadFrameAsync(client, timeout.Token);
            using var request = JsonDocument.Parse(bytes!);
            var requestId = request.RootElement.GetProperty("reqId").GetString()!;

            await Framing.WriteFrameAsync(client, JsonSerializer.SerializeToUtf8Bytes(new
            {
                type = "snapshotError", reqId = requestId, error = "message too large",
            }), timeout.Token);

            var error = await Assert.ThrowsAsync<InvalidOperationException>(() => refresh);
            Assert.Equal("message too large", error.Message);
        }
        finally
        {
            timeout.Cancel();
            await running;
        }
    }

    [Fact]
    public async Task A_cancelled_refresh_request_leaves_pipe_framing_intact()
    {
        var name = "waypoint-test-" + Guid.NewGuid().ToString("N");
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        var bridge = new EdgeBridge(NullLog.Instance, name);
        var running = bridge.RunAsync(timeout.Token);
        try
        {
            using var client = new NamedPipeClientStream(".", name, PipeDirection.InOut, PipeOptions.Asynchronous);
            await client.ConnectAsync(timeout.Token);
            Assert.NotNull(await Framing.ReadFrameAsync(client, timeout.Token));

            using (var cancelImmediately = new CancellationTokenSource())
            {
                cancelImmediately.Cancel();
                await Assert.ThrowsAnyAsync<OperationCanceledException>(
                    () => bridge.RequestSnapshotAsync(cancelImmediately.Token));
            }

            var create = bridge.CreateAsync("1", "After cancel", "https://example.test", null);
            var frame = await Framing.ReadFrameAsync(client, timeout.Token);
            using var doc = JsonDocument.Parse(frame!);
            Assert.Equal("command", doc.RootElement.GetProperty("type").GetString());
            var id = doc.RootElement.GetProperty("reqId").GetString()!;
            await Framing.WriteFrameAsync(client,
                JsonSerializer.SerializeToUtf8Bytes(new { type = "result", reqId = id, ok = true, id = "new-1" }),
                timeout.Token);
            Assert.Equal("new-1", await create.WaitAsync(timeout.Token));
        }
        finally
        {
            timeout.Cancel();
            await running;
        }
    }
}
