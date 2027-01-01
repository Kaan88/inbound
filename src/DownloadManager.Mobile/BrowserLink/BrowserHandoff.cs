using DownloadManager.Contracts;
using DownloadManager.Mobile.Links;

namespace DownloadManager.Mobile.BrowserLink;

/// <summary>What the paired browser sent, as a download of this phone's own Host.</summary>
public static class BrowserHandoff
{
    public const string Owner = "inbound-edge-link";

    /// <summary>
    /// The add command, or null with the reason. Only what a download needs is taken over: of the headers just Cookie, and
    /// never a folder, a queue or a package, which are the phone's to choose.
    /// </summary>
    public static AddJobRequest? ToAdd(HandoffRequest handoff, out string error)
    {
        error = "";
        if (string.IsNullOrWhiteSpace(handoff.RequestId) || handoff.RequestId.Length > 64) { error = "The request has no id."; return null; }
        if (LinkRules.Normalize(handoff.Url) is not { } url) { error = "Only HTTP and HTTPS addresses can be downloaded."; return null; }
        try
        {
            var cookie = handoff.Headers?.FirstOrDefault(h => h.Key.Equals("Cookie", StringComparison.OrdinalIgnoreCase)).Value;
            var headers = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            if (CapturedDownload.Header(cookie, 32768) is { } value) headers["Cookie"] = value;
            var name = CapturedDownload.SafeFileName(handoff.SuggestedFileName);
            var type = CapturedDownload.Header(handoff.MimeType, 512);
            return new AddJobRequest
            {
                Url = url,
                FinalUrl = LinkRules.Normalize(handoff.FinalUrl),
                // Without a name the Host asks the site for it.
                FileName = name.Length == 0 ? null : name,
                StartMode = StartModes.StartNow,
                Source = "app",
                ClientRequestId = handoff.RequestId,
                OwnerExtensionId = Owner,
                Headers = headers,
                Referrer = CapturedDownload.SafeReferrer(null, url, handoff.Referrer),
                PageUrl = LinkRules.Normalize(handoff.PageUrl),
                UserAgent = CapturedDownload.Header(handoff.UserAgent, 4096),
                ContentType = type,
                Description = type,
            };
        }
        catch (ArgumentException)
        {
            error = "The browser's request data is invalid or too large.";
            return null;
        }
    }
}
