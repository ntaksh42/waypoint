using Waypoint.Settings;

namespace Waypoint.Bookmarks.Tests.ViewModels;

public class HotkeyRecorderTests
{
    [Theory]
    [InlineData(0xA0, "Shift")]
    [InlineData(0xA1, "Shift")]
    [InlineData(0xA2, "Ctrl")]
    [InlineData(0xA3, "Ctrl")]
    [InlineData(0xA4, "Alt")]
    [InlineData(0xA5, "Alt")]
    public void Left_and_right_modifier_keys_wait_for_the_shortcut_key(int modifier, string name)
    {
        var consumed = new HashSet<int> { modifier };

        Assert.Null(HotkeyRecorder.BuildKeySpec(modifier, consumed, _ => false));
        Assert.Equal($"{name}+A", HotkeyRecorder.BuildKeySpec('A', consumed, _ => false));
    }
}
