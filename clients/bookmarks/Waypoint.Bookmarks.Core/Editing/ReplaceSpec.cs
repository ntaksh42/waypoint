using System.Diagnostics;
using System.Text.RegularExpressions;
using Waypoint.Bookmarks.Core.Bookmarks;

namespace Waypoint.Bookmarks.Core.Editing;

/// <summary>置換による 1 件の変更。</summary>
public sealed record ReplaceChange(BookmarkNode Node, string NewTitle, string? NewUrl);

/// <summary>名前・URL の一括置換の指定。</summary>
public sealed record ReplaceSpec(string Find, string Replacement, bool InTitle, bool InUrl, bool UseRegex, bool IgnoreCase)
{
    private static readonly TimeSpan _matchTimeout = TimeSpan.FromMilliseconds(200);

    /// <summary>対象のうち、実際に変わるものだけを返す。置換後の URL が空になるものは URL を変えない。</summary>
    /// <exception cref="ArgumentException">正規表現が正しくないとき。</exception>
    public IReadOnlyList<ReplaceChange> Plan(IEnumerable<BookmarkNode> targets) =>
        Plan(targets, totalBudget: null);

    /// <summary>全体の経過時間の上限付きで変更一覧を作る。プレビューの長時間停止を防ぐ。</summary>
    /// <exception cref="ArgumentException">正規表現が正しくないとき。</exception>
    /// <exception cref="RegexMatchTimeoutException">上限時間を超えたとき。</exception>
    public IReadOnlyList<ReplaceChange> Plan(IEnumerable<BookmarkNode> targets, TimeSpan? totalBudget)
    {
        if (Find.Length == 0) return Array.Empty<ReplaceChange>();

        var perMatchTimeout = totalBudget is { } cap && cap > TimeSpan.Zero && cap < _matchTimeout
            ? cap
            : _matchTimeout;
        var regex = CreateMatcher(perMatchTimeout);
        var replacement = UseRegex ? Replacement : Replacement.Replace("$", "$$");
        var watch = totalBudget is null ? null : Stopwatch.StartNew();

        var changes = new List<ReplaceChange>();
        foreach (var n in targets)
        {
            if (totalBudget is { } budget && watch!.Elapsed >= budget)
                throw new RegexMatchTimeoutException(Find, Find, budget);
            var title = InTitle ? regex.Replace(n.Title, replacement) : n.Title;
            var url = n.Url;
            if (InUrl && url is not null)
            {
                if (totalBudget is { } budget2 && watch!.Elapsed >= budget2)
                    throw new RegexMatchTimeoutException(Find, Find, budget2);
                var replaced = regex.Replace(url, replacement);
                if (!string.IsNullOrWhiteSpace(replaced)) url = replaced;
            }
            if (title != n.Title || url != n.Url) changes.Add(new ReplaceChange(n, title, url));
        }
        return changes;
    }

    internal Regex CreateMatcher() => CreateMatcher(_matchTimeout);

    private Regex CreateMatcher(TimeSpan timeout)
    {
        var options = IgnoreCase ? RegexOptions.IgnoreCase : RegexOptions.None;
        return new Regex(UseRegex ? Find : Regex.Escape(Find), options, timeout);
    }
}
