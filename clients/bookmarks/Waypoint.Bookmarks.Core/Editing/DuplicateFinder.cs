using Waypoint.Bookmarks.Core.Bookmarks;

namespace Waypoint.Bookmarks.Core.Editing;

/// <summary>同じ URL のお気に入りを見つける。http/https ではホスト名の大小文字と、クエリやフラグメントを伴わない単一の末尾「/」を無視する。</summary>
public static class DuplicateFinder
{
    public static string KeyOf(string url)
    {
        var trimmed = url.Trim();
        if (!Uri.TryCreate(trimmed, UriKind.Absolute, out var parsed)) return trimmed;

        var key = parsed.AbsoluteUri;
        if (parsed.Scheme is not ("http" or "https")) return key;
        if (parsed.Query.Length > 0 || parsed.Fragment.Length > 0 || trimmed.Contains('?') || trimmed.Contains('#'))
            return key;
        return key.EndsWith('/') && !key.EndsWith("//", StringComparison.Ordinal) ? key[..^1] : key;
    }

    /// <summary>URL ごとの件数。URL が空のお気に入りは数えない。</summary>
    public static Dictionary<string, int> CountByUrl(BookmarkTree tree) =>
        tree.Bookmarks
            .Where(n => !string.IsNullOrWhiteSpace(n.Url))
            .GroupBy(n => KeyOf(n.Url!))
            .ToDictionary(g => g.Key, g => g.Count());

    /// <summary>同じ URL の 2 件目以降 (先に出てきた 1 件は残す側とみなす)。</summary>
    public static List<BookmarkNode> FindExtras(BookmarkTree tree)
    {
        var seen = new HashSet<string>();
        return tree.Bookmarks
            .Where(n => !string.IsNullOrWhiteSpace(n.Url) && !seen.Add(KeyOf(n.Url!)))
            .ToList();
    }
}
