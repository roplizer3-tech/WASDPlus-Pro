using WASDPlus.Core.Models;

namespace WASDPlus.Core.Input;

public static class Presets
{
    public static List<KeymapProfile> CreateDefaultProfiles() =>
    [
        CreatePubgProfile(),
        CreateFreeFireProfile(),
        CreateCodmProfile()
    ];

    public static KeymapProfile CreatePubgProfile() => new()
    {
        Id = "pubg",
        Name = "PUBG Mobile (Pro)",
        ActiveScene = "Combat",
        Nodes =
        [
            new KeyNode { Id = "wasd", Label = "WASD", Type = KeyNodeType.Wasd, TriggerKey = "W", X = 0.16, Y = 0.72, Radius = 0.095, Scene = "Global" },
            new KeyNode { Id = "aim", Label = "AIM", Type = KeyNodeType.Aim, TriggerKey = "LeftCtrl", X = 0.68, Y = 0.45, Radius = 0.055, Scene = "Global" },
            new KeyNode { Id = "fire", Label = "FIRE", Type = KeyNodeType.Fire, TriggerKey = "MouseLeft", X = 0.86, Y = 0.72, Radius = 0.055, Scene = "Combat" },
            new KeyNode { Id = "scope", Label = "SCOPE", Type = KeyNodeType.Scope, TriggerKey = "MouseRight", X = 0.92, Y = 0.56, Radius = 0.045, Scene = "Combat" },
            new KeyNode { Id = "eye", Label = "EYE", Type = KeyNodeType.FreeLook, TriggerKey = "LeftAlt", X = 0.80, Y = 0.24, Radius = 0.038, Scene = "Combat" },
            new KeyNode { Id = "jump", Label = "Jump", Type = KeyNodeType.Tap, TriggerKey = "Space", X = 0.93, Y = 0.75, Radius = 0.035, Scene = "Combat" },
            new KeyNode { Id = "crouch", Label = "Crouch", Type = KeyNodeType.Tap, TriggerKey = "C", X = 0.85, Y = 0.86, Radius = 0.035, Scene = "Combat" },
            new KeyNode { Id = "prone", Label = "Prone", Type = KeyNodeType.Tap, TriggerKey = "Z", X = 0.92, Y = 0.89, Radius = 0.035, Scene = "Combat" },
            new KeyNode { Id = "reload", Label = "Reload", Type = KeyNodeType.Tap, TriggerKey = "R", X = 0.74, Y = 0.88, Radius = 0.035, Scene = "Combat" },
            new KeyNode { Id = "peekL", Label = "Peek L", Type = KeyNodeType.Tap, TriggerKey = "Q", X = 0.14, Y = 0.36, Radius = 0.032, Scene = "Combat" },
            new KeyNode { Id = "peekR", Label = "Peek R", Type = KeyNodeType.Tap, TriggerKey = "E", X = 0.21, Y = 0.36, Radius = 0.032, Scene = "Combat" },
            new KeyNode { Id = "bag", Label = "Bag", Type = KeyNodeType.Tap, TriggerKey = "Tab", X = 0.09, Y = 0.87, Radius = 0.035, Scene = "Global" },
            new KeyNode { Id = "pickup", Label = "Loot", Type = KeyNodeType.Tap, TriggerKey = "F", X = 0.65, Y = 0.56, Radius = 0.035, Scene = "Global" },
            new KeyNode { Id = "heal", Label = "Heal", Type = KeyNodeType.Tap, TriggerKey = "D4", X = 0.29, Y = 0.88, Radius = 0.032, Scene = "Combat" },
            new KeyNode { Id = "gun1", Label = "Wpn 1", Type = KeyNodeType.Tap, TriggerKey = "D1", X = 0.44, Y = 0.88, Radius = 0.035, Scene = "Combat" },
            new KeyNode { Id = "gun2", Label = "Wpn 2", Type = KeyNodeType.Tap, TriggerKey = "D2", X = 0.56, Y = 0.88, Radius = 0.035, Scene = "Combat" },
            new KeyNode { Id = "map", Label = "Map", Type = KeyNodeType.Tap, TriggerKey = "M", X = 0.91, Y = 0.14, Radius = 0.035, Scene = "Global" }
        ]
    };

    public static KeymapProfile CreateFreeFireProfile() => new()
    {
        Id = "freefire",
        Name = "Free Fire (Pro)",
        ActiveScene = "Combat",
        Nodes =
        [
            new KeyNode { Id = "wasd", Label = "WASD", Type = KeyNodeType.Wasd, TriggerKey = "W", X = 0.15, Y = 0.72, Radius = 0.095, Scene = "Global" },
            new KeyNode { Id = "aim", Label = "AIM", Type = KeyNodeType.Aim, TriggerKey = "LeftCtrl", X = 0.68, Y = 0.45, Radius = 0.055, Scene = "Global" },
            new KeyNode { Id = "fire", Label = "FIRE", Type = KeyNodeType.Fire, TriggerKey = "MouseLeft", X = 0.88, Y = 0.70, Radius = 0.055, Scene = "Combat" },
            new KeyNode { Id = "scope", Label = "SCOPE", Type = KeyNodeType.Scope, TriggerKey = "MouseRight", X = 0.93, Y = 0.50, Radius = 0.042, Scene = "Combat" },
            new KeyNode { Id = "jump", Label = "Jump", Type = KeyNodeType.Tap, TriggerKey = "Space", X = 0.93, Y = 0.72, Radius = 0.035, Scene = "Combat" },
            new KeyNode { Id = "crouch", Label = "Crouch", Type = KeyNodeType.Tap, TriggerKey = "C", X = 0.85, Y = 0.87, Radius = 0.035, Scene = "Combat" },
            new KeyNode { Id = "gloo", Label = "Gloo", Type = KeyNodeType.Tap, TriggerKey = "Q", X = 0.25, Y = 0.85, Radius = 0.035, Scene = "Combat" },
            new KeyNode { Id = "reload", Label = "Reload", Type = KeyNodeType.Tap, TriggerKey = "R", X = 0.86, Y = 0.16, Radius = 0.035, Scene = "Combat" }
        ]
    };

    public static KeymapProfile CreateCodmProfile() => new()
    {
        Id = "codm",
        Name = "COD Mobile (Pro)",
        ActiveScene = "Combat",
        Nodes =
        [
            new KeyNode { Id = "wasd", Label = "WASD", Type = KeyNodeType.Wasd, TriggerKey = "W", X = 0.16, Y = 0.72, Radius = 0.095, Scene = "Global" },
            new KeyNode { Id = "aim", Label = "AIM", Type = KeyNodeType.Aim, TriggerKey = "LeftCtrl", X = 0.68, Y = 0.45, Radius = 0.055, Scene = "Global" },
            new KeyNode { Id = "fire", Label = "FIRE", Type = KeyNodeType.Fire, TriggerKey = "MouseLeft", X = 0.88, Y = 0.72, Radius = 0.055, Scene = "Combat" },
            new KeyNode { Id = "scope", Label = "ADS", Type = KeyNodeType.Scope, TriggerKey = "MouseRight", X = 0.92, Y = 0.56, Radius = 0.045, Scene = "Combat" },
            new KeyNode { Id = "jump", Label = "Jump", Type = KeyNodeType.Tap, TriggerKey = "Space", X = 0.93, Y = 0.75, Radius = 0.035, Scene = "Combat" },
            new KeyNode { Id = "slide", Label = "Slide", Type = KeyNodeType.Tap, TriggerKey = "C", X = 0.85, Y = 0.86, Radius = 0.035, Scene = "Combat" },
            new KeyNode { Id = "reload", Label = "Reload", Type = KeyNodeType.Tap, TriggerKey = "R", X = 0.73, Y = 0.88, Radius = 0.035, Scene = "Combat" }
        ]
    };
}
