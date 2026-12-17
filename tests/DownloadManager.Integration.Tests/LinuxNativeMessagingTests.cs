using System.Text.Json.Nodes;
using DownloadManager.Contracts;
using DownloadManager.Host;

namespace DownloadManager.Integration.Tests;

public sealed class LinuxNativeMessagingTests : IDisposable
{
    private readonly string _home = Directory.CreateTempSubdirectory("inbound-browser-").FullName;
    private string Data => Path.Combine(_home, "data");
    private string Launcher => Path.Combine(Data, "bin", LinuxNativeMessaging.LauncherName);

    public void Dispose() => Directory.Delete(_home, recursive: true);

    private string Manifest(string relative)
    {
        var folder = Directory.CreateDirectory(Path.Combine(_home, relative, "NativeMessagingHosts"));
        var path = Path.Combine(folder.FullName, BrowserBridge.NativeHostName + ".json");
        Directory.CreateDirectory(Path.GetDirectoryName(Launcher)!);
        if (!File.Exists(Launcher)) File.WriteAllText(Launcher, "#!/bin/sh\nexit 0\n");
        if (!OperatingSystem.IsWindows())
            File.SetUnixFileMode(Launcher, UnixFileMode.UserRead | UnixFileMode.UserExecute);
        var manifest = new JsonObject
        {
            ["name"] = BrowserBridge.NativeHostName,
            ["type"] = "stdio",
            ["description"] = "Test bridge",
            ["path"] = Launcher,
            ["allowed_origins"] = new JsonArray(BrowserBridge.StoreExtensionOrigin, BrowserBridge.EdgeStoreExtensionOrigin),
        };
        File.WriteAllText(path, manifest.ToJsonString());
        return path;
    }

    [Theory]
    [InlineData(false, ".config/google-chrome", ".config/chromium", ".config/microsoft-edge")]
    [InlineData(true, "Library/Application Support/Google/Chrome", "Library/Application Support/Chromium", "Library/Application Support/Microsoft Edge")]
    public void ReadsCurrentManifestsByFamily(bool mac, string chrome, string chromium, string edge)
    {
        NativeHostRegistrationState Read() => LinuxNativeMessaging.Read(Data, _home, "relative", mac);
        Assert.Equal(new NativeHostRegistrationState(default, default, NativeHostKeyState.Absent), Read());
        var chromePath = Manifest(chrome);
        Assert.Equal(new NativeHostRegistrationState(NativeHostKeyState.Usable, NativeHostKeyState.Absent, NativeHostKeyState.Absent), Read());
        File.WriteAllText(chromePath, "{");
        Manifest(edge);
        Assert.Equal(new NativeHostRegistrationState(NativeHostKeyState.Broken, NativeHostKeyState.Usable, NativeHostKeyState.Absent), Read());
        Manifest(chromium);
        Assert.Equal(NativeHostKeyState.Broken, Read().Chrome);
        File.Delete(chromePath);
        Assert.Equal(NativeHostKeyState.Broken, Read().Chrome);
        Manifest(chrome);
        Assert.Equal("on", Read().IntegrationText(true));
        File.Delete(Launcher);
        Assert.Equal(new NativeHostRegistrationState(NativeHostKeyState.Broken, NativeHostKeyState.Broken, NativeHostKeyState.Absent), Read());
    }

    [Fact]
    public void HonorsAbsoluteConfigOverrideAndRejectsWrongTargetOrMissingOrigin()
    {
        var config = Path.Combine(_home, "custom");
        NativeHostRegistrationState Read() => LinuxNativeMessaging.Read(Data, _home, config, mac: false);
        Manifest(".config/google-chrome");
        Assert.False(Read().IsRegistered);
        var path = Manifest("custom/microsoft-edge-beta");
        Assert.True(Read().EdgeUsable);
        var manifest = JsonNode.Parse(File.ReadAllText(path))!;
        manifest["path"] = path;
        File.WriteAllText(path, manifest.ToJsonString());
        Assert.Equal(NativeHostKeyState.Broken, Read().Edge);
        manifest["path"] = Launcher;
        manifest["allowed_origins"] = new JsonArray(BrowserBridge.StoreExtensionOrigin);
        File.WriteAllText(path, manifest.ToJsonString());
        Assert.Equal(NativeHostKeyState.Broken, Read().Edge);
    }

    [Theory]
    [InlineData(false, ".mozilla/native-messaging-hosts")]
    [InlineData(true, "Library/Application Support/Mozilla/NativeMessagingHosts")]
    public void FirefoxAloneUsesItsOwnAllowList(bool mac, string folder)
    {
        var original = Manifest("scratch");
        var dir = Directory.CreateDirectory(Path.Combine(_home, folder));
        var path = Path.Combine(dir.FullName, Path.GetFileName(original));
        NativeHostRegistrationState Read() => LinuxNativeMessaging.Read(Data, _home, null, mac);
        File.Copy(original, path);
        Assert.False(Read().IsRegistered);
        var manifest = JsonNode.Parse(File.ReadAllText(path))!;
        manifest["allowed_extensions"] = new JsonArray(BrowserBridge.FirefoxExtensionId);
        manifest.AsObject().Remove("allowed_origins");
        File.WriteAllText(path, manifest.ToJsonString());
        Assert.Equal("on", Read().IntegrationText(true));
        Assert.True(Read().IsRegistered);
        manifest["allowed_extensions"] = new JsonArray("another-addon");
        File.WriteAllText(path, manifest.ToJsonString());
        Assert.Equal(NativeHostKeyState.Broken, Read().Firefox);
        Manifest(mac ? "Library/Application Support/Microsoft Edge" : ".config/microsoft-edge");
        Assert.Contains("can't reach Inbound in Firefox", Read().IntegrationText(true));
        Assert.DoesNotContain("Chrome", Read().IntegrationText(true));
    }

    [Fact]
    public void UnixLauncherMustBeExecutable()
    {
        if (OperatingSystem.IsWindows()) return;
        Manifest(".config/chromium");
        File.SetUnixFileMode(Launcher, UnixFileMode.UserRead);
        Assert.Equal(NativeHostKeyState.Broken, LinuxNativeMessaging.Read(Data, _home, null, mac: false).Chrome);
    }
}
