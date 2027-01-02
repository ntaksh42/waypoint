using System.Windows;
using System.Windows.Controls;

namespace Waypoint.Settings;

public partial class MainWindow
{
    private HotkeyRecorder? _recorder;

    private void RecordQuickLaunchHotkey_Click(object sender, RoutedEventArgs e) => StartRecording(QuickLaunchHotkey);

    private void StartRecording(TextBox target)
    {
        _recorder?.Dispose();
        _recorder = new HotkeyRecorder();
        _recorder.Captured += hotkey =>
        {
            if (hotkey is not null) { target.Text = hotkey; Changed(); }
            StatusText.Text = hotkey is null ? "Hotkey recording cancelled" : $"Recorded {hotkey}";
        };
        try { _recorder.Start(); StatusText.Text = "Press a shortcut with Ctrl/Alt/Shift/Win, or F1–F24 (Esc cancels)"; }
        catch (Exception error) { MessageBox.Show(this, error.Message, "Waypoint", MessageBoxButton.OK, MessageBoxImage.Error); }
    }

    private void CancelRecording()
    {
        if (_recorder is not { IsRecording: true }) return;
        _recorder.Stop();
        StatusText.Text = "Hotkey recording cancelled";
    }

    private void Window_Deactivated(object? sender, EventArgs e) => CancelRecording();

    private void Window_IsKeyboardFocusWithinChanged(object sender, DependencyPropertyChangedEventArgs e)
    {
        if (e.NewValue is false) CancelRecording();
    }

    private void RootTabs_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (ReferenceEquals(e.OriginalSource, RootTabs)) CancelRecording();
    }
}
