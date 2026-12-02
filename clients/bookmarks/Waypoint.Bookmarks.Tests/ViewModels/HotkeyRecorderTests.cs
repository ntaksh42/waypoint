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

    [Theory]
    [InlineData(0x31, "Ctrl+1")]
    [InlineData(0x39, "Ctrl+9")]
    [InlineData(0x0D, null)]
    [InlineData(0xBB, null)]
    public void Recording_only_produces_key_names_the_launcher_can_parse(int key, string? expected)
    {
        var consumed = new HashSet<int> { 0xA2 };

        Assert.Equal(expected, HotkeyRecorder.BuildKeySpec(key, consumed, _ => false));
    }
}
