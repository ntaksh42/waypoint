using System.IO.Pipes;
using System.Text.Json;
using System.Text.Json.Serialization;
using Waypoint.Bookmarks.Core.Diagnostics;
using Waypoint.Bookmarks.Core.Editing;
using Waypoint.Bookmarks.Edge.Protocol;

namespace Waypoint.Bookmarks.Edge;

/// <summary>
/// Edge 拡張機能 (Native Messaging ホスト経由) との通信。
/// パイプのサーバーとして待ち受け、書き込みを依頼し、お気に入りのスナップショットを受け取る。
/// </summary>
public sealed class EdgeBridge : IBookmarkConnection
{
    private static readonly JsonSerializerOptions _jsonOptions = new() { DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull };
    // Chromium の同期では深さ 200 のフォルダを扱う。各階層にオブジェクトと配列がある。
    private static readonly JsonDocumentOptions _readOptions = new() { MaxDepth = 512 };
    private static readonly TimeSpan _commandTimeout = TimeSpan.FromSeconds(10);

    private readonly ILog _log;
    private readonly string _pipeName;
    private readonly Dictionary<string, TaskCompletionSource<JsonElement>> _pending = new();
    private readonly Dictionary<string, TaskCompletionSource<BookmarkSnapshot>> _snapshotRequests = new();
    private readonly Dictionary<string, TaskCompletionSource<BookmarkSnapshot>> _legacySnapshotRequests = new();
    private readonly SemaphoreSlim _writeLock = new(1, 1);
    private volatile NamedPipeServerStream? _current;
    private int _commandCount;
    private bool _correlatesSnapshots;
    private long _lastSnapshotSeq = -1;

    public EdgeBridge(ILog log) : this(log, ProtocolConstants.CurrentUserPipeName()) { }

    internal EdgeBridge(ILog log, string pipeName)
    {
        _log = log;
        _pipeName = pipeName;
    }

    public bool IsConnected => _current is not null;
    public BookmarkSnapshot? LatestSnapshot { get; private set; }
    public int CommandCount => _commandCount;

    public event Action<bool>? ConnectionChanged;
    public event Action<BookmarkSnapshot>? SnapshotReceived;

    /// <summary>ホストの接続を待ち続ける。ホストが切れたら、次の接続を待つ。</summary>
    public async Task RunAsync(CancellationToken ct)
    {
        while (!ct.IsCancellationRequested)
        {
            var pipe = new NamedPipeServerStream(_pipeName, PipeDirection.InOut, 1,
                PipeTransmissionMode.Byte, PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);
            try { await pipe.WaitForConnectionAsync(ct); }
            catch (OperationCanceledException) { pipe.Dispose(); break; }

            lock (_snapshotRequests)
            {
                _correlatesSnapshots = false;
                _lastSnapshotSeq = -1;
            }
            _current = pipe;
            _log.Info("host connected");
            ConnectionChanged?.Invoke(true);
            try
            {
                await SendAsync(pipe, new { type = "requestSnapshot" });
                while (await Framing.ReadFrameAsync(pipe, ct) is { } frame)
                    HandleFrame(frame);
            }
            catch (Exception e) when (e is IOException or OperationCanceledException or ObjectDisposedException) { }

            _current = null;
            FailPending(new IOException("Edge との接続が切れました"));
            _log.Info("host disconnected");
            ConnectionChanged?.Invoke(false);
            pipe.Dispose();
        }
    }

    public async Task<BookmarkSnapshot> RequestSnapshotAsync(CancellationToken ct = default)
    {
        var pipe = _current ?? throw new IOException("Edge is disconnected.");
        var requestId = Guid.NewGuid().ToString("N");
        var completion = new TaskCompletionSource<BookmarkSnapshot>(TaskCreationOptions.RunContinuationsAsynchronously);
        lock (_snapshotRequests)
        {
            if (!ReferenceEquals(pipe, _current)) throw new IOException("Edge disconnected during refresh.");
            _snapshotRequests[requestId] = completion;
            // 更新前の拡張は reqId を返さないため、要求を送った後に届く非相関の一覧を受け取る。
            if (!_correlatesSnapshots) _legacySnapshotRequests[requestId] = completion;
        }
        try
        {
            await SendAsync(pipe, new { type = "requestSnapshot", reqId = requestId }, ct);
            var snapshot = await completion.Task.WaitAsync(ct);
            if (!ReferenceEquals(pipe, _current)) throw new IOException("Edge disconnected during refresh.");
            return snapshot;
        }
        finally
        {
            lock (_snapshotRequests)
            {
                _snapshotRequests.Remove(requestId);
                _legacySnapshotRequests.Remove(requestId);
            }
        }
    }

    // ---- IBookmarkGateway ----

    public IBookmarkGateway OpenEditGateway() =>
        new EditGateway(this, _current ?? throw new IOException("Edge is disconnected."));

    public Task UpdateAsync(string id, string? title, string? url) =>
        OpenEditGateway().UpdateAsync(id, title, url);

    public Task MoveAsync(string id, string parentId, int? index) =>
        OpenEditGateway().MoveAsync(id, parentId, index);

    public Task RemoveAsync(string id, bool recursive) =>
        OpenEditGateway().RemoveAsync(id, recursive);

    public Task<string> CreateAsync(string parentId, string title, string? url, int? index) =>
        OpenEditGateway().CreateAsync(parentId, title, url, index);

    private sealed class EditGateway(EdgeBridge bridge, NamedPipeServerStream pipe) : IBookmarkGateway
    {
        public Task UpdateAsync(string id, string? title, string? url) =>
            bridge.CommandAsync(pipe, "update", new { id, title, url });

        public Task MoveAsync(string id, string parentId, int? index) =>
            bridge.CommandAsync(pipe, "move", new { id, parentId, index });

        public Task RemoveAsync(string id, bool recursive) =>
            bridge.CommandAsync(pipe, "remove", new { id, tree = recursive });

        public async Task<string> CreateAsync(string parentId, string title, string? url, int? index)
        {
            var result = await bridge.CommandAsync(pipe, "create", new { parentId, title, url, index });
            return result.GetProperty("id").GetString()!;
        }
    }

    // ---- 内部 ----

    private async Task<JsonElement> CommandAsync(NamedPipeServerStream pipe, string op, object args)
    {
        var requestId = Guid.NewGuid().ToString("N");
        var completion = new TaskCompletionSource<JsonElement>(TaskCreationOptions.RunContinuationsAsynchronously);
        lock (_pending)
        {
            if (!ReferenceEquals(pipe, _current)) throw new IOException("The bookmark connection changed.");
            _pending[requestId] = completion;
        }
        try
        {
            await SendAsync(pipe, new { type = "command", reqId = requestId, op, args });
            Interlocked.Increment(ref _commandCount);
            return await completion.Task.WaitAsync(_commandTimeout);
        }
        catch (TimeoutException)
        {
            throw new TimeoutException("Edge から応答がありません");
        }
        finally
        {
            lock (_pending) _pending.Remove(requestId);
        }
    }

    private void HandleFrame(byte[] frame)
    {
        JsonDocument document;
        try { document = JsonDocument.Parse(frame, _readOptions); }
        catch (JsonException)
        {
            _log.Error("Ignored an invalid JSON message from the bookmark extension.");
            return;
        }
        using (document) Handle(document.RootElement);
    }

    private void Handle(JsonElement message)
    {
        if (message.ValueKind != JsonValueKind.Object || !message.TryGetProperty("type", out var type)
            || type.ValueKind != JsonValueKind.String)
            return;

        switch (type.GetString())
        {
            case "snapshot":
                if (!message.TryGetProperty("tree", out var roots) || ReadSnapshot(roots) is not { } snapshot)
                {
                    _log.Error("Ignored an invalid bookmark snapshot.");
                    return;
                }
                var hasReqId = message.TryGetProperty("reqId", out var id) && id.ValueKind != JsonValueKind.Null;
                var messageCorrelates = message.TryGetProperty("correlatesSnapshots", out var capability)
                    && capability.ValueKind == JsonValueKind.True;
                long seq = -1;
                var hasSeq = message.TryGetProperty("seq", out var seqElement)
                    && seqElement.ValueKind == JsonValueKind.Number
                    && seqElement.TryGetInt64(out seq);

                TaskCompletionSource<BookmarkSnapshot>? waiting = null;
                List<TaskCompletionSource<BookmarkSnapshot>>? legacyWaiters = null;
                var stale = false;
                lock (_snapshotRequests)
                {
                    // ホストは編集画面の再起動をまたぐため、現在の要求に対応しない応答は捨てる。
                    if (hasReqId)
                    {
                        if (id.ValueKind != JsonValueKind.String || id.GetString() is not { } snapshotId) return;
                        if (!_snapshotRequests.Remove(snapshotId, out waiting)) return;
                        _legacySnapshotRequests.Remove(snapshotId);
                    }
                    if (hasSeq && seq <= _lastSnapshotSeq)
                    {
                        stale = true;
                    }
                    else
                    {
                        if (hasSeq) _lastSnapshotSeq = seq;
                        _correlatesSnapshots = messageCorrelates;
                        if (!hasReqId && !messageCorrelates && _legacySnapshotRequests.Count > 0)
                        {
                            legacyWaiters = _legacySnapshotRequests.Values.ToList();
                            _legacySnapshotRequests.Clear();
                            foreach (var key in _snapshotRequests.Where(kv => legacyWaiters.Contains(kv.Value)).Select(kv => kv.Key).ToList())
                                _snapshotRequests.Remove(key);
                        }
                    }
                }
                if (stale)
                {
                    // 自分の要求より新しい一覧が既に届いていれば、要求元を止めずに新しい方を返す
                    waiting?.TrySetResult(LatestSnapshot ?? snapshot);
                    return;
                }
                LatestSnapshot = snapshot;
                _log.Info($"snapshot: roots={snapshot.Tree.Roots.Count}");
                SnapshotReceived?.Invoke(snapshot);
                if (legacyWaiters is not null)
                    foreach (var waiter in legacyWaiters) waiter.TrySetResult(snapshot);
                waiting?.TrySetResult(snapshot);
                break;

            case "snapshotError":
                if (!message.TryGetProperty("reqId", out var failedId) || failedId.ValueKind != JsonValueKind.String
                    || failedId.GetString() is not { } failedSnapshotId)
                    return;
                TaskCompletionSource<BookmarkSnapshot>? failedWaiting;
                lock (_snapshotRequests)
                {
                    if (!_snapshotRequests.Remove(failedSnapshotId, out failedWaiting)) return;
                    _legacySnapshotRequests.Remove(failedSnapshotId);
                }
                var snapshotErrorMessage = message.TryGetProperty("error", out var snapshotError)
                    && snapshotError.ValueKind == JsonValueKind.String
                    ? snapshotError.GetString() : "Failed to read bookmarks from Edge.";
                failedWaiting.TrySetException(new InvalidOperationException(snapshotErrorMessage));
                break;

            case "result":
                if (!message.TryGetProperty("reqId", out var resultId) || resultId.ValueKind != JsonValueKind.String
                    || resultId.GetString() is not { } requestId || !message.TryGetProperty("ok", out var ok)
                    || ok.ValueKind is not (JsonValueKind.True or JsonValueKind.False))
                    return;
                TaskCompletionSource<JsonElement>? completion;
                lock (_pending) _pending.Remove(requestId, out completion);
                if (completion is null) break;
                if (ok.GetBoolean()) completion.TrySetResult(message.Clone());
                else completion.TrySetException(new InvalidOperationException(
                    message.TryGetProperty("error", out var error) && error.ValueKind == JsonValueKind.String
                        ? error.GetString() : "失敗しました"));
                break;
        }
    }

    private static BookmarkSnapshot? ReadSnapshot(JsonElement roots)
    {
        if (roots.ValueKind != JsonValueKind.Array) return null;
        try { return new BookmarkSnapshot(SnapshotParser.Parse(roots), roots.GetRawText()); }
        catch (Exception error) when (error is InvalidOperationException or KeyNotFoundException
            or FormatException or ArgumentException) { return null; }
    }

    private void FailPending(Exception error)
    {
        lock (_pending)
        {
            foreach (var p in _pending.Values) p.TrySetException(error);
            _pending.Clear();
        }
        lock (_snapshotRequests)
        {
            foreach (var p in _snapshotRequests.Values) p.TrySetException(error);
            _snapshotRequests.Clear();
            foreach (var p in _legacySnapshotRequests.Values) p.TrySetException(error);
            _legacySnapshotRequests.Clear();
        }
    }

    private async Task SendAsync(Stream stream, object message, CancellationToken ct = default)
    {
        var bytes = JsonSerializer.SerializeToUtf8Bytes(message, _jsonOptions);
        await _writeLock.WaitAsync(ct);
        try
        {
            // フレーム途中でキャンセルすると同期が崩れるため、書き込み自体は要求単位の ct では止めない
            await Framing.WriteFrameAsync(stream, bytes, CancellationToken.None);
        }
        catch (Exception e) when (e is IOException or OperationCanceledException)
        {
            // 途中まで書かれたパイプを残さないよう閉じる
            stream.Dispose();
            throw;
        }
        finally { _writeLock.Release(); }
    }
}
