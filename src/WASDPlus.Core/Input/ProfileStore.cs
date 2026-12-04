using System.IO;
using System.Text.Json;
using WASDPlus.Core.Models;

namespace WASDPlus.Core.Input;

public sealed class ProfileStore
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = true,
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase
    };

    public string RootDir { get; }
    private string PreferencesPath => Path.Combine(RootDir, "preferences.json");
    private string ProfilesPath => Path.Combine(RootDir, "profiles.json");

    public ProfileStore(string? customRoot = null)
    {
        RootDir = customRoot ?? Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
            "WASDPlusPro");
        Directory.CreateDirectory(RootDir);
    }

    public AppPreferences LoadPreferences()
    {
        try
        {
            if (File.Exists(PreferencesPath))
            {
                var json = File.ReadAllText(PreferencesPath);
                return JsonSerializer.Deserialize<AppPreferences>(json, JsonOptions) ?? new AppPreferences();
            }
        }
        catch { }
        return new AppPreferences();
    }

    public void SavePreferences(AppPreferences prefs)
    {
        File.WriteAllText(PreferencesPath, JsonSerializer.Serialize(prefs, JsonOptions));
    }

    public List<KeymapProfile> LoadProfiles()
    {
        try
        {
            if (File.Exists(ProfilesPath))
            {
                var json = File.ReadAllText(ProfilesPath);
                var loaded = JsonSerializer.Deserialize<List<KeymapProfile>>(json, JsonOptions);
                if (loaded is { Count: > 0 }) return loaded;
            }
        }
        catch { }
        return Presets.CreateDefaultProfiles();
    }

    public void SaveProfiles(IReadOnlyList<KeymapProfile> profiles)
    {
        File.WriteAllText(ProfilesPath, JsonSerializer.Serialize(profiles, JsonOptions));
    }
}
