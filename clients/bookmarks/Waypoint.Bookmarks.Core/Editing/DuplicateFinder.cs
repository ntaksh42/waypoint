using Waypoint.Bookmarks.Core.Bookmarks;

namespace Waypoint.Bookmarks.Core.Editing;

/// <summary>同じ URL を共有するお気に入りの組 (2 件以上)。</summary>
public sealed record DuplicateGroup(string Key, string DisplayUrl, IReadOnlyList<BookmarkNode> Items);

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

    /// <summary>同じ URL が 2 件以上ある組を、現れた順に返す。</summary>
    public static List<DuplicateGroup> FindGroups(BookmarkTree tree) =>
        tree.Bookmarks
            .Where(n => !string.IsNullOrWhiteSpace(n.Url))
            .GroupBy(n => KeyOf(n.Url!))
            .Where(g => g.Count() > 1)
            .Select(g =>
            {
                var items = g.ToList();
                return new DuplicateGroup(g.Key, items[0].Url!.Trim(), items);
            })
            .ToList();

    /// <summary>同じ URL の 2 件目以降 (先に出てきた 1 件は残す側とみなす)。</summary>
    public static List<BookmarkNode> FindExtras(BookmarkTree tree) =>
        FindGroups(tree).SelectMany(g => g.Items.Skip(1)).ToList();
}
