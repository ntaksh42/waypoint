using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Threading;
using Waypoint.Bookmarks.Core.Bookmarks;
using Waypoint.Bookmarks.Core.Editing;

namespace Waypoint.Settings.Bookmarks.Views;

/// <summary>一括置換の条件を決めるダイアログ。変更前と変更後を見比べながら入力できる。</summary>
internal sealed class ReplaceDialog : Window
{
    private const int PreviewLimit = 200;
    private static readonly TimeSpan _debounceDelay = TimeSpan.FromMilliseconds(150);
    private static readonly TimeSpan _previewBudget = TimeSpan.FromMilliseconds(300);

    private readonly IReadOnlyList<BookmarkNode> _targets;
    private readonly string _scopeLabel;
    private readonly DispatcherTimer _debounceTimer;
    private readonly TextBox _find = DialogLayout.InputBox(margin: new Thickness(0, 0, 0, 8));
    private readonly TextBox _replacement = DialogLayout.InputBox(margin: new Thickness(0, 0, 0, 8));
    private readonly CheckBox _inTitle = new() { Content = "Name", IsChecked = true, Margin = new Thickness(0, 0, 16, 0) };
    private readonly CheckBox _inUrl = new() { Content = "URL", IsChecked = true, Margin = new Thickness(0, 0, 16, 0) };
    private readonly CheckBox _useRegex = new() { Content = "Regular expression", Margin = new Thickness(0, 0, 16, 0) };
    private readonly CheckBox _ignoreCase = new() { Content = "Ignore case", IsChecked = true };
    private readonly TextBlock _summary = new() { Margin = new Thickness(0, 10, 0, 6), FontWeight = FontWeights.SemiBold, Foreground = DialogLayout.TextPrimary };
    private readonly StackPanel _previewList = new();
    private readonly Button _ok = DialogLayout.StyledButton("Replace");

    private ReplaceDialog(Window owner, IReadOnlyList<BookmarkNode> targets, string scopeLabel)
    {
        _targets = targets;
        _scopeLabel = scopeLabel;
        DialogLayout.Configure(this, owner, $"Replace ({scopeLabel})", 700, 600);

        var options = new WrapPanel { Margin = new Thickness(0, 2, 0, 0), Children = { _inTitle, _inUrl, _useRegex, _ignoreCase } };
        var formCard = DialogLayout.Card(new StackPanel
        {
            Children = { DialogLayout.FieldLabel("Find"), _find, DialogLayout.FieldLabel("Replace with"), _replacement, options },
        });
        var top = new StackPanel { Children = { formCard, _summary } };

        var scroller = new ScrollViewer
        {
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            Content = _previewList,
        };
        var previewCard = DialogLayout.Card(scroller, new Thickness(8));

        var buttons = DialogLayout.Buttons(this, _ok);
        buttons.Margin = new Thickness(0, 12, 0, 0);
        DockPanel.SetDock(buttons, Dock.Bottom);
        DockPanel.SetDock(top, Dock.Top);
        Content = new DockPanel { Margin = new Thickness(14), Children = { buttons, top, previewCard } };

        _debounceTimer = new DispatcherTimer(DispatcherPriority.Background, Dispatcher) { Interval = _debounceDelay };
        _debounceTimer.Tick += (_, _) =>
        {
            _debounceTimer.Stop();
            Refresh();
        };
        _find.TextChanged += (_, _) => ScheduleRefresh();
        _replacement.TextChanged += (_, _) => ScheduleRefresh();
        foreach (var box in new[] { _inTitle, _inUrl, _useRegex, _ignoreCase })
        {
            box.Checked += (_, _) => ScheduleRefresh();
            box.Unchecked += (_, _) => ScheduleRefresh();
        }
        Closed += (_, _) => _debounceTimer.Stop();
        Loaded += (_, _) => { _find.Focus(); Refresh(); };
    }

    private void ScheduleRefresh()
    {
        _ok.IsEnabled = false;
        _debounceTimer.Stop();
        _debounceTimer.Start();
    }

    private ReplaceSpec Spec() => new(_find.Text, _replacement.Text, _inTitle.IsChecked == true, _inUrl.IsChecked == true,
        _useRegex.IsChecked == true, _ignoreCase.IsChecked == true);

    private void Refresh()
    {
        _previewList.Children.Clear();
        _ok.IsEnabled = false;
        if (_find.Text.Length == 0)
        {
            _summary.Text = $"{_scopeLabel}: Enter the text to find.";
            return;
        }

        IReadOnlyList<ReplaceChange> changes;
        try { changes = Spec().Plan(_targets, _previewBudget); }
        catch (RegexMatchTimeoutException)
        {
            _summary.Text = "The regular expression took too long. Simplify it and try again.";
            return;
        }
        catch (ArgumentException e)
        {
            _summary.Text = "Invalid regular expression: " + e.Message;
            return;
        }

        _summary.Text = $"{_scopeLabel}: {changes.Count} of {_targets.Count} bookmark(s) will change"
            + (changes.Count > PreviewLimit ? $" (showing first {PreviewLimit})" : "");

        foreach (var change in changes.Take(PreviewLimit))
        {
            _previewList.Children.Add(BuildChangeRow(change));
        }
        _ok.IsEnabled = changes.Count > 0;
    }

    private static Border BuildChangeRow(ReplaceChange change)
    {
        var panel = new StackPanel();
        if (change.NewTitle != change.Node.Title)
        {
            panel.Children.Add(DiffLine("Name", change.Node.Title, change.NewTitle));
        }
        else
        {
            panel.Children.Add(new TextBlock
            {
                Text = change.Node.Title,
                FontWeight = FontWeights.SemiBold,
                Foreground = DialogLayout.TextPrimary,
                TextTrimming = TextTrimming.CharacterEllipsis,
            });
        }
        if (change.NewUrl != change.Node.Url)
        {
            panel.Children.Add(DiffLine("URL", change.Node.Url ?? "", change.NewUrl ?? ""));
        }

        return new Border
        {
            Background = DialogLayout.SubtleBackground,
            BorderBrush = DialogLayout.CardBorderBrush,
            BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(3),
            Padding = new Thickness(10, 6, 10, 6),
            Margin = new Thickness(0, 0, 0, 6),
            Child = panel,
        };
    }

    private static UIElement DiffLine(string label, string before, string after)
    {
        var grid = new Grid { Margin = new Thickness(0, 2, 0, 0) };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(44) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

        var tag = new TextBlock
        {
            Text = label,
            Foreground = DialogLayout.TextMuted,
            FontSize = 11.5,
            FontWeight = FontWeights.SemiBold,
            VerticalAlignment = VerticalAlignment.Top,
            Margin = new Thickness(0, 1, 0, 0),
        };
        var values = new StackPanel();
        values.Children.Add(new TextBlock
        {
            Text = before,
            Foreground = DialogLayout.TextMuted,
            TextDecorations = TextDecorations.Strikethrough,
            TextWrapping = TextWrapping.Wrap,
            FontSize = 12,
        });
        values.Children.Add(new TextBlock
        {
            Text = after,
            Foreground = DialogLayout.TextPrimary,
            FontWeight = FontWeights.SemiBold,
            TextWrapping = TextWrapping.Wrap,
            FontSize = 12.5,
        });
        Grid.SetColumn(tag, 0);
        Grid.SetColumn(values, 1);
        grid.Children.Add(tag);
        grid.Children.Add(values);
        return grid;
    }

    /// <returns>置換の指定。キャンセルなら null。</returns>
    public static ReplaceSpec? Show(Window owner, IReadOnlyList<BookmarkNode> targets, string scopeLabel)
    {
        var dialog = new ReplaceDialog(owner, targets, scopeLabel);
        return dialog.ShowDialog() == true ? dialog.Spec() : null;
    }
}
