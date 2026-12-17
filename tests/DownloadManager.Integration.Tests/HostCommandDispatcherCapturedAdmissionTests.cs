using System.Text.Json;
using DownloadManager.Contracts;

namespace DownloadManager.Integration.Tests;

public sealed partial class HostCommandDispatcherTests
{
    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task RepeatedCapturedAdmissionAfterLostAckCreatesOneJob(bool scopedRemote)
    {
        var web = await WebAsync();
        var request = new AddJobRequest
        {
            Url = "https://203.0.113.10/capture.bin", FileName = "capture.bin",
            DestinationDirectory = Inside, Connections = 1, StartMode = StartModes.Later,
            Source = "app", ClientRequestId = Guid.NewGuid().ToString("N"), OwnerExtensionId = "capture-fixture",
        };
        var json = JsonSerializer.Serialize(request, IpcJson.Options);
        var wire = JsonSerializer.Deserialize<AddJobRequest>(json, IpcJson.Options)!;
        Assert.Equal("capture-fixture", wire.OwnerExtensionId);
        Assert.Equal(request.ClientRequestId, wire.ClientRequestId);
        var session = scopedRemote ? web.Session : web.Pipe;
        var first = (await AskAsync(web.Dispatcher, session, MessageTypes.JobAdd, wire)).GetPayload<AddJobResponse>();
        Assert.True(first.Accepted, first.Error); // caller loses this ACK and retries the same serialized payload
        var retry = JsonSerializer.Deserialize<AddJobRequest>(json, IpcJson.Options)!;
        var second = (await AskAsync(web.Dispatcher, session, MessageTypes.JobAdd, retry)).GetPayload<AddJobResponse>();
        Assert.True(second.Accepted, second.Error);
        Assert.Equal(first.Job!.Id, second.Job!.Id);
        Assert.Single(web.Service.GetSnapshot().Jobs);
    }
}
