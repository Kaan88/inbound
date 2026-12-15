using DownloadManager.Server;
using System.Security.Cryptography;
using TestServer;

// Only the private stdin pipe carries a password. Stdout is a readiness barrier.
Environment.SetEnvironmentVariable("INBOUND_UPDATE_CHECK", "false");
var password = await Console.In.ReadLineAsync();
if (!Guid.TryParseExact(password, "N", out _)) return 1;
var work = Directory.CreateTempSubdirectory("inbound-pair-");
try
{
    var options = new ServerOptions
    {
        DataDirectory = Path.Combine(work.FullName, "state"),
        Roots = [work.CreateSubdirectory("downloads").FullName],
        Urls = ["http://127.0.0.1:0"],
        SignInRequired = true,
        Password = new SecretValue(password),
    };
    await using var http = await TestServerHost.StartAsync();
    var source = new Uri(new Uri(http.BaseAddress), "/file/paired.bin?size=262144&seed=18");
    if (!source.IsLoopback) return 1;
    var revoke = false;
    var first = true;
    while (true)
    {
        await using var server = await ServerApp.StartAsync(options, logToConsole: false);
        var address = server.Addresses.Single();
        if (address.Host != "127.0.0.1" || address.Scheme != "http") return 1;
        if (revoke && server.Auth.Pairing.RevokeAll() != 1) return 1;
        Console.WriteLine(address.AbsoluteUri);
        if (first) Console.WriteLine(source.AbsoluteUri);
        first = false;
        var command = await Console.In.ReadLineAsync();
        if (command is null) return 0;
        if (command is not ("restart" or "revoke")) return 1;
        revoke = command == "revoke";
        if (revoke)
        {
            var bytes = await File.ReadAllBytesAsync(Path.Combine(options.Roots.Single(), "paired.bin"));
            if (!SHA256.HashData(bytes).SequenceEqual(SHA256.HashData(TestContent.Generate(18, 262144))))
                return 1;
        }
        options = options with { Urls = [address.GetLeftPart(UriPartial.Authority)] };
    }
}
finally
{
    work.Delete(recursive: true);
}
