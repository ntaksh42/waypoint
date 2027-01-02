using System.Windows;
using System.Windows.Controls;

namespace Waypoint.Settings.Bookmarks.Views;

/// <summary>1 行の文字列を入力するダイアログ。</summary>
internal sealed class InputDialog : Window
{
    private readonly TextBox _input;

    private InputDialog(Window owner, string title, string label, string initial)
    {
        DialogLayout.Configure(this, owner, title, 430, 190);
        _input = DialogLayout.InputBox(initial, new Thickness(0, 4, 0, 0));
        var ok = DialogLayout.StyledButton("OK");
        var buttons = DialogLayout.Buttons(this, ok);
        buttons.Margin = new Thickness(0, 12, 0, 0);

        var card = DialogLayout.Card(new StackPanel
        {
            Children = { DialogLayout.FieldLabel(label), _input },
        });
        Content = new StackPanel
        {
            Margin = new Thickness(14),
            Children = { card, buttons },
        };
        Loaded += (_, _) => { _input.Focus(); _input.SelectAll(); };
    }

    /// <returns>入力された文字列。キャンセルまたは空なら null。</returns>
    public static string? Show(Window owner, string title, string label, string initial)
    {
        var dialog = new InputDialog(owner, title, label, initial);
        var text = dialog.ShowDialog() == true ? dialog._input.Text.Trim() : "";
        return text.Length > 0 ? text : null;
    }
}
