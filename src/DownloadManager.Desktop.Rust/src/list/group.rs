use serde_json::Value;

// The pipe sends membership and jobs, not a computed DownloadGroupSummary.
// Both views consume the same snapshot; the shared vectors exercise the C# contract too.
pub(crate) struct Summary {
    pub state: &'static str,
    pub completed: usize,
    pub received: i64,
    pub total: Option<i64>,
    pub rate: f64,
    pub progress: Option<f64>,
    pub eta: Option<f64>,
}

pub(crate) fn summarize<'a>(jobs: impl Iterator<Item = &'a Value>, count: usize) -> Summary {
    let mut rank = 6;
    let mut received = 0i64;
    let mut total = Some(0i64);
    let mut rate = 0f64;
    let mut completed = 0;
    let mut seen = 0;
    for job in jobs {
        seen += 1;
        received =
            received.saturating_add(job["receivedBytes"].as_i64().unwrap_or_default().max(0));
        total = total
            .zip(job["totalBytes"].as_i64().filter(|v| *v >= 0))
            .map(|(a, b)| a.saturating_add(b));
        let state = job["state"].as_str().unwrap_or_default().trim();
        rank = rank.min(
            if ["downloading", "connecting", "verifying", "retryWaiting"]
                .iter()
                .any(|s| state.eq_ignore_ascii_case(s))
            {
                rate = (rate + super::num(job, "bytesPerSecond")).min(f64::MAX);
                0
            } else if state.eq_ignore_ascii_case("failed") {
                1
            } else if state.eq_ignore_ascii_case("paused") {
                2
            } else if state.eq_ignore_ascii_case("cancelled") {
                4
            } else if state.eq_ignore_ascii_case("completed") {
                completed += 1;
                5
            } else {
                3
            },
        );
    }
    // A pending group member must not make a partial snapshot look settled.
    if seen != count {
        rank = rank.min(3);
    }
    if seen == 0 || seen != count {
        total = None;
    }
    let state = [
        "active",
        "failed",
        "paused",
        "queued",
        "cancelled",
        "completed",
        "empty",
    ][rank];
    let progress = total.map(|n| {
        if n == 0 {
            f64::from(completed == count)
        } else {
            (received as f64 / n as f64).min(1.)
        }
    });
    let eta = total.filter(|_| rate > 0.).map(|n| {
        let seconds = (n - received).max(0) as f64 / rate;
        let max = i64::MAX as f64 / 10_000_000.;
        if seconds >= max - 1. { max } else { seconds }
    });
    Summary {
        state,
        completed,
        received,
        total,
        rate,
        progress,
        eta,
    }
}

#[test]
fn group_summary_matches_contract_vectors() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../../tests/DownloadManager.Core.Tests/group-summary.json"
    ))
    .unwrap();
    for case in cases.as_array().unwrap() {
        let jobs = case["jobs"].as_array().unwrap();
        let s = summarize(jobs.iter(), jobs.len());
        assert_eq!(
            serde_json::json!([
                s.state,
                s.completed,
                s.received,
                s.total,
                s.rate,
                s.progress,
                s.eta
            ]),
            case["expected"]
        );
    }
    let missing = summarize(
        [&serde_json::json!({"state":"completed","totalBytes":0})].into_iter(),
        2,
    );
    assert_eq!(missing.state, "queued");
    assert!(missing.total.is_none() && missing.progress.is_none() && missing.eta.is_none());
}
