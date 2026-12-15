using DownloadManager.Contracts;

namespace DownloadManager.Integration.Tests;

public sealed partial class HostCommandDispatcherTests
{
    [Theory]
    [InlineData("path")]
    [InlineData("name")]
    [InlineData("state")]
    [InlineData("missing")]
    [InlineData("deleteCompletedFiles")]
    public async Task GuardedRemoveChecksTheWholeSelectionBeforeDeletingAnything(string mismatch)
    {
        var first = FinishedJob(Inside, "first.bin");
        var second = mismatch == "state" ? SeededJob(Inside, "second.bin") : FinishedJob(Inside, "second.bin");
        if (mismatch == "state") File.WriteAllText(second.PartFilePath, "part");
        var service = await ServiceAsync(async store =>
        {
            await store.SaveAsync(first);
            await store.SaveAsync(second);
        });

        // Put the stale row last: a per-row check could delete the first file before refusing.
        var expectedJobs = new[]
        {
            new { jobId = first.Id, finalFilePath = first.FinalFilePath, fileName = first.FileName },
            new
            {
                jobId = second.Id,
                finalFilePath = mismatch == "path" ? Path.Combine(Inside, "old", second.FileName) : second.FinalFilePath,
                fileName = mismatch == "name" ? "old.bin" : second.FileName,
            },
        };
        var reply = await AskAsync(Dispatcher(service), Session(), MessageTypes.JobRemove, new
        {
            jobIds = new[] { first.Id, second.Id },
            expectedJobs = mismatch == "missing" ? expectedJobs[..1] : expectedJobs,
            completedOnly = mismatch is "state" or "deleteCompletedFiles",
            deleteFile = mismatch != "state",
        });

        Assert.Equal(MessageTypes.JobActionResult, reply.Type);
        Assert.False(reply.GetPayload<JobActionResponse>().Ok);
        Assert.NotNull(service.GetJob(first.Id));
        Assert.NotNull(service.GetJob(second.Id));
        Assert.Equal("done", File.ReadAllText(first.FinalFilePath));
        if (mismatch == "state") Assert.Equal("part", File.ReadAllText(second.PartFilePath));
        else Assert.Equal("done", File.ReadAllText(second.FinalFilePath));
    }

    [Theory]
    [InlineData(true, false)]
    [InlineData(false, true)]
    public async Task GuardedRemoveRemovesOnlyTheMatchingSelection(bool completedOnly, bool deleteFile)
    {
        var first = FinishedJob(Inside, "first.bin");
        var second = FinishedJob(Inside, "second.bin");
        var other = FinishedJob(Inside, "other.bin");
        var service = await ServiceAsync(async store =>
        {
            await store.SaveAsync(first);
            await store.SaveAsync(second);
            await store.SaveAsync(other);
        });

        var reply = await AskAsync(Dispatcher(service), Session(), MessageTypes.JobRemove, new
        {
            jobIds = new[] { first.Id, second.Id },
            expectedJobs = new[] { first, second }.Select(job => new
            {
                jobId = job.Id, finalFilePath = job.FinalFilePath, fileName = job.FileName,
            }).ToArray(),
            completedOnly,
            deleteFile,
        });

        var result = reply.GetPayload<JobActionResponse>();
        Assert.True(result.Ok, result.Error);
        Assert.Null(service.GetJob(first.Id));
        Assert.Null(service.GetJob(second.Id));
        foreach (var selected in new[] { first, second })
        {
            if (deleteFile) Assert.False(File.Exists(selected.FinalFilePath));
            else Assert.Equal("done", File.ReadAllText(selected.FinalFilePath));
        }
        Assert.NotNull(service.GetJob(other.Id));
        Assert.Equal("done", File.ReadAllText(other.FinalFilePath));
    }
}
