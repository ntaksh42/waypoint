using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace Waypoint.Settings.Bookmarks.Views;

/// <summary>コードで組むダイアログ共通の部品。メイン画面と同じ配色・余白に揃える。</summary>
internal static class DialogLayout
{
    internal static readonly Brush PageBackground = Freeze(new SolidColorBrush(Color.FromRgb(0xF5, 0xF6, 0xF8)));
    internal static readonly Brush CardBackground = Brushes.White;
    internal static readonly Brush CardBorderBrush = Freeze(new SolidColorBrush(Color.FromRgb(0xD8, 0xDC, 0xE3)));
    internal static readonly Brush HeaderBackground = Freeze(new SolidColorBrush(Color.FromRgb(0x20, 0x2A, 0x3A)));
    internal static readonly Brush SubtleBackground = Freeze(new SolidColorBrush(Color.FromRgb(0xF8, 0xF9, 0xFB)));
    internal static readonly Brush TextPrimary = Freeze(new SolidColorBrush(Color.FromRgb(0x20, 0x2A, 0x3A)));
    internal static readonly Brush TextMuted = Freeze(new SolidColorBrush(Color.FromRgb(0x58, 0x61, 0x74)));
    internal static readonly Brush DangerBrush = Freeze(new SolidColorBrush(Color.FromRgb(0xB9, 0x1C, 0x1C)));
    internal static readonly Brush DangerBackground = Freeze(new SolidColorBrush(Color.FromRgb(0xFE, 0xF2, 0xF2)));
    internal static readonly Brush DangerBorder = Freeze(new SolidColorBrush(Color.FromRgb(0xFC, 0xA5, 0xA5)));
    internal static readonly Brush AccentBackground = Freeze(new SolidColorBrush(Color.FromRgb(0xEF, 0xF6, 0xFF)));
    internal static readonly Brush ControlBorder = Freeze(new SolidColorBrush(Color.FromRgb(0xCB, 0xD2, 0xDC)));

    public static void Configure(Window dialog, Window owner, string title, double width, double height)
    {
        dialog.Owner = owner;
        dialog.Title = title;
        dialog.Width = width;
        dialog.Height = height;
        dialog.MinWidth = Math.Min(width, 360);
        dialog.MinHeight = Math.Min(height, 170);
        dialog.WindowStartupLocation = WindowStartupLocation.CenterOwner;
        dialog.ShowInTaskbar = false;
        dialog.Background = PageBackground;
        dialog.FontFamily = new FontFamily("Segoe UI");
        dialog.FontSize = 13;
    }

    public static Border Card(UIElement child, Thickness? padding = null) => new()
    {
        Background = CardBackground,
        BorderBrush = CardBorderBrush,
        BorderThickness = new Thickness(1),
        CornerRadius = new CornerRadius(4),
        Padding = padding ?? new Thickness(12),
        Child = child,
    };

    public static TextBlock FieldLabel(string text, Thickness? margin = null) => new()
    {
        Text = text,
        Foreground = TextPrimary,
        FontWeight = FontWeights.SemiBold,
        FontSize = 12.5,
        Margin = margin ?? new Thickness(0, 0, 0, 4),
    };

    public static TextBox InputBox(string initial = "", Thickness? margin = null) => new()
    {
        Text = initial,
        Padding = new Thickness(8, 5, 8, 5),
        MinHeight = 30,
        BorderBrush = ControlBorder,
        BorderThickness = new Thickness(1),
        VerticalContentAlignment = VerticalAlignment.Center,
        Margin = margin ?? new Thickness(0, 0, 0, 10),
    };

    public static Button StyledButton(string content, bool danger = false, double? minWidth = null)
    {
        var button = new Button
        {
            Content = content,
            Padding = new Thickness(14, 5, 14, 5),
            MinHeight = 30,
            Background = danger ? DangerBackground : Brushes.White,
            Foreground = danger ? DangerBrush : TextPrimary,
            BorderBrush = danger ? DangerBorder : ControlBorder,
            BorderThickness = new Thickness(1),
        };
        if (minWidth is { } w) button.MinWidth = w;
        return button;
    }

    /// <summary>右寄せの「OK / キャンセル」。OK を押すと DialogResult が true になる。</summary>
    public static StackPanel Buttons(Window dialog, Button ok)
    {
        var cancel = StyledButton("Cancel", minWidth: 88);
        cancel.Margin = new Thickness(8, 0, 0, 0);
        cancel.IsCancel = true;
        ok.MinWidth = Math.Max(ok.MinWidth, 88);
        ok.Padding = new Thickness(14, 5, 14, 5);
        ok.MinHeight = 30;
        ok.IsDefault = true;
        ok.Click += (_, _) => dialog.DialogResult = true;
        return new StackPanel
        {
            Orientation = Orientation.Horizontal,
            HorizontalAlignment = HorizontalAlignment.Right,
            Children = { ok, cancel },
        };
    }

    private static Brush Freeze(SolidColorBrush brush)
    {
        brush.Freeze();
        return brush;
    }
}
