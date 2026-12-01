using Waypoint.Bookmarks.Core.Bookmarks;
using Waypoint.Bookmarks.Core.Editing;

namespace Waypoint.Bookmarks.Tests.Fakes;

/// <summary>書き込みのたびに最新のスナップショットを即座に配る、Edge の代役。</summary>
internal sealed class FakeConnection : IBookmarkConnection
{
    public FakeConnection(FakeBookmarkGateway store) => Store = store;

    public FakeBookmarkGateway Store { get; }
    public bool IsConnected { get; private set; }
    public BookmarkSnapshot? LatestSnapshot { get; private set; }
    public int CommandCount { get; private set; }
    public Func<int, bool>? PublishAfterWrite { get; set; }
    public Func<CancellationToken, Task<BookmarkSnapshot>>? SnapshotRequest { get; set; }

    public event Action<bool>? ConnectionChanged;
    public event Action<BookmarkSnapshot>? SnapshotReceived;

    public IBookmarkGateway OpenEditGateway() => this;

    /// <summary>Edge がつながり、最初のスナップショットが届いた状態にする。</summary>
    public void Connect(bool publishSnapshot = true)
    {
        IsConnected = true;
        ConnectionChanged?.Invoke(true);
        if (publishSnapshot) Publish();
    }

    public void Disconnect()
    {
        IsConnected = false;
        ConnectionChanged?.Invoke(false);
    }

    public void Publish()
    {
        LatestSnapshot = Store.ToSnapshot();
        SnapshotReceived?.Invoke(LatestSnapshot);
    }

    public Task<BookmarkSnapshot> RequestSnapshotAsync(CancellationToken ct = default)
    {
        if (SnapshotRequest is { } request) return request(ct);
        Publish();
        return Task.FromResult(LatestSnapshot!);
    }

    public async Task UpdateAsync(string id, string? title, string? url) => await Write(() => Store.UpdateAsync(id, title, url));

    public async Task MoveAsync(string id, string parentId, int? index) => await Write(() => Store.MoveAsync(id, parentId, index));

    public async Task RemoveAsync(string id, bool recursive) => await Write(() => Store.RemoveAsync(id, recursive));

    public async Task<string> CreateAsync(string parentId, string title, string? url, int? index)
    {
        var id = "";
        await Write(async () => id = await Store.CreateAsync(parentId, title, url, index));
        return id;
    }

    private async Task Write(Func<Task> action)
    {
        if (!IsConnected) throw new InvalidOperationException("Edge に接続していません");
        await action();
        CommandCount++;
        if (PublishAfterWrite?.Invoke(CommandCount) ?? true) Publish();
    }
}
