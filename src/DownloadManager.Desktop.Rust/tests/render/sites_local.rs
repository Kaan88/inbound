//! Alternative B, mockup-alt-b.html: renderSitesShell and renderTransfersBar.
use super::*;

const DOWNLOADS: &str = r"C:\Users\me\Downloads";
const PICTURES: &str = r"C:\Users\me\Pictures";
const DOCUMENTS: &str = r"C:\Users\me\Documents";
const HOME: &str = "/home/ubuntu";
const ORACLE: &str = "oracle.example.net";
const NOTES: &str = "notes.example.org";

fn local_remotes() -> Value {
    let mut list = remotes();
    let sites = &mut list["sites"];
    sites[0]["host"] = json!(ORACLE);
    sites[0]["lastFolder"] = json!(HOME);
    sites[0]["remoteFolder"] = json!(HOME);
    sites[0]["localFolder"] = json!(DOWNLOADS);
    sites[0]["sort"] = json!("modified");
    sites[0]["sortDescending"] = json!(true);
    sites[1]["localFolder"] = json!(PICTURES);
    sites[2]["localFolder"] = json!(DOCUMENTS);
    sites[2]["host"] = json!(NOTES);
    sites[2]["url"] = json!("https://notes.example.org/dav");
    sites[3]["signedIn"] = json!(false);
    list
}

fn batches() -> Value {
    // The HTML gives two actual Done rows despite the static "Done (6)" chip.
    let done = SIZE * 425 / 1000;
    let speed = 13_002_342;
    json!({"transfers":[
        {"id":"backup","siteId":"oracle","siteName":"oracle","direction":"download",
         "remoteFolder":HOME,"localFolder":DOWNLOADS,"state":"running","files":1,
         "filesRunning":1,"picked":[BACKUP],"pickedCount":1,"bytes":SIZE,"bytesDone":done,
         "speed":speed,"secondsLeft":662,
         "moving":[{"path":BACKUP,"size":SIZE,"bytesDone":done,"speed":speed}]},
        {"id":"upload","siteId":"oracle","siteName":"oracle","direction":"upload",
         "remoteFolder":HOME,"localFolder":DOCUMENTS,"state":"running","conflict":"skip",
         "files":2,"filesRunning":1,"pickedCount":2,"bytes":441344,"bytesDone":353075,
         "speed":3250586,"secondsLeft":1},
        {"id":"photos","siteId":"minipc","siteName":"minipc","direction":"download",
         "localFolder":PICTURES,"state":"paused","waitsForSchedule":true,"files":1204,
         "picked":["photos"],"pickedCount":1,"bytes":3435973837_i64},
        {"id":"copy","siteId":"oracle","siteName":"oracle","direction":"between",
         "targetSiteId":"minipc","targetSiteName":"minipc","state":"paused","bytes":671088640},
        {"id":"release","siteId":"oracle","siteName":"oracle","direction":"upload",
         "remoteFolder":HOME,"localFolder":DOCUMENTS,"state":"failed","files":1,"filesFailed":1,
         "bytes":1153434,"picked":["release-notes.zip"],"pickedCount":1,
         "firstFailedPath":"release-notes.zip","problem":"hostKeyChanged",
         "firstFailedError":"The server's key is not the one you trusted."},
        {"id":"config","siteId":"oracle","siteName":"oracle","direction":"download",
         "remoteFolder":HOME,"localFolder":DOWNLOADS,"state":"done","files":1,"filesDone":1,
         "bytes":1229,"bytesDone":1229,"picked":["wireguard.conf"],"pickedCount":1},
        {"id":"docs","siteId":"notes","siteName":"notes","direction":"download",
         "remoteFolder":"/docs","localFolder":DOCUMENTS,"state":"done","pickedCount":3,
         "files":3,"filesDone":2,"filesSkipped":1,"bytes":222298112,"bytesDone":222298112,
         "message":"1 skipped (already there)"}
    ]})
}

fn local_workspace() -> Desktop {
    let jobs = super::super::common_rows(&main_jobs());
    let Update::Ready {
        mut hello,
        snapshot,
    } = ready(&jobs)
    else {
        unreachable!()
    };
    // Local listings are injected below. No live Host or directory enumeration.
    hello["hostKind"] = json!("windows");
    hello["managed"] = json!(false);
    let caps = hello["capabilities"].as_array_mut().unwrap();
    caps.extend([
        json!("folderPicker"),
        json!("sitesDeleteFiles"),
        json!("sitesReviewGuard"),
        json!("sitesRemoteCopy"),
    ]);
    let mut ui = Desktop::default();
    ui.dark = true;
    ui.apply(Update::Ready { hello, snapshot });
    super::super::workspace(&mut ui, &jobs);
    history(&mut ui, &jobs[0]);
    ui.select(jobs[0]["id"].as_str().unwrap());
    ui.broadcast("sites.listResult", local_remotes());
    ui
}

pub(super) fn panes(truncated: bool) -> Desktop {
    let mut ui = local_workspace();
    ui.command("nav:remote:oracle");
    ui.broadcast("sites.listResult", local_remotes());
    ui.broadcast("sites.browseResult", json!({
        "ok":true,"path":HOME,"offset":0,"total":4,"listing":"ubuntu",
        "items":[
            {"name":"AdGuardHome","isFolder":true},
            {"name":BACKUP,"isFolder":false,"size":SIZE,"modified":"2026-12-12T02:14:00Z","here":"olderHere"},
            {"name":"wireguard.conf","size":1229,"modified":"2026-12-05T02:11:00Z","here":"same"},
            {"name":"notes.txt","size":4096,"here":"notHere"}
        ]
    }));
    ui.broadcast("sites.transfer.listResult", batches());
    ui.set_sites_local_listing(&json!({
        "ok":true,"path":DOWNLOADS,"parent":r"C:\Users\me","truncated":truncated,
        "freeBytes":(117.1 * GB) as i64,"totalBytes":(900. * GB) as i64,
        "folders":[{"name":"Torrents","path":r"C:\Users\me\Downloads\Torrents"}],
        "files":[
            {"name":"logo-pack.zip","size":441344,"path":r"C:\Users\me\Downloads\logo-pack.zip"},
            {"name":BACKUP,"path":format!(r"{DOWNLOADS}\{BACKUP}"),"size":17287243366_i64,
             "modified":"2026-12-05T02:11:00Z"},
            {"name":"wireguard.conf","size":1229,"path":r"C:\Users\me\Downloads\wireguard.conf",
             "modified":"2026-12-05T02:11:00Z"}
        ]
    }));
    ui.command("sites.two");
    ui
}

#[test]
fn local_home() {
    let mut ui = local_workspace();
    ui.command("nav:sites-home");
    ui.broadcast("sites.status", json!({"enabled":true,"rclone":"running"}));
    ui.broadcast("sites.listResult", local_remotes());
    ui.broadcast("sites.transfer.listResult", batches());
    Canvas::new(1.).capture(&mut ui, "sites-home");
}

#[test]
fn local_panes_and_expanded_backup() {
    let mut ui = panes(false);
    let mut canvas = Canvas::new(1.);
    canvas.capture(&mut ui, "sites-twopane");
    for filter in ["diff", "newer"] {
        ui.command(&format!("sites.filter:{filter}"));
        canvas.capture_dialog(&mut ui, &format!("sites-twopane--{filter}"));
    }
    ui.command("sites.filter:all");
    ui.command("sites.transfers");
    let list = batches();
    ui.broadcast("sites.transfer.listResult", list.clone());
    canvas.draw(&mut ui);
    let collapsed = canvas.bitmap.pixels.clone();
    ui.command("sites.batch:get:backup");
    ui.broadcast(
        "sites.transfer.result",
        json!({
            "ok":true,"transfer":list["transfers"][0],
            "items":[{"path":BACKUP,"size":SIZE,"state":"running"}]
        }),
    );
    canvas.capture(&mut ui, "sites-transfers");
    assert!(canvas.bitmap.pixels != collapsed, "missing backup detail");
    ui.command("sites.batch:get:backup");
    canvas.draw(&mut ui);
    assert!(canvas.bitmap.pixels == collapsed, "backup did not collapse");
    for tab in ["failed", "done"] {
        ui.command(&format!("sites.tab:{tab}"));
        canvas.capture(&mut ui, &format!("sites-transfers--{tab}"));
    }
}

#[test]
fn local_backup_reviews() {
    let mut canvas = Canvas::new(1.);
    let mut ui = panes(true);
    ui.command("sites.pick:1");
    ui.command("sites.download");
    canvas.draw(&mut ui);
    ui.command("sites.replace");
    canvas.capture_dialog(&mut ui, "sites-conflict");

    let mut ui = panes(false);
    ui.command("sites.pick:1");
    ui.command("sites.delete");
    canvas.draw(&mut ui);
    ui.broadcast(
        "sites.countResult",
        json!({
            "ok":true,"missing":0,"files":1,"folders":0,"bytes":SIZE
        }),
    );
    canvas.capture_dialog(&mut ui, "confirm-remote-delete");
}

#[test]
fn local_trust_reviews() {
    let mut canvas = Canvas::new(1.);
    for (remote, problem, reply, body, scene) in [
        (
            "oracle",
            "hostKeyNotAccepted",
            "sites.probeResult",
            ssh_probe(),
            "sites-ssh-key",
        ),
        (
            "notes",
            "certificateNotTrusted",
            "sites.certificateResult",
            json!({
                "ok":true,"trustedBySite":false,"certificate":{
                    "subject":"CN=notes.example.org","issuer":"CN=notes.example.org",
                    "selfSigned":true,"names":[NOTES],"trustedBySystem":false,
                    "notBefore":"2026-03-02T00:00:00Z","notAfter":"2027-03-02T00:00:00Z",
                    "fingerprint":"9F:3A:C1:7B:52:E8:04:D6:AA:1C:90:3E:BB:67:F2:15:48:0D:E3:A9:76:21:5C:8F:D0:B4:39:EE:12:6A:C7:5B"
                }
            }),
            "sites-tls",
        ),
    ] {
        let mut ui = panes(false);
        if remote == "oracle" {
            ui.command("sites.refresh");
        } else {
            ui.command("sites.open:notes");
            ui.broadcast("sites.listResult", local_remotes());
        }
        ui.broadcast("sites.browseResult", json!({"ok":false,"problem":problem}));
        canvas.draw(&mut ui);
        ui.broadcast(reply, body);
        canvas.capture_dialog(&mut ui, scene);
    }
}

#[test]
fn local_add_remote() {
    let mut ui = panes(false);
    let mut canvas = Canvas::new(1.);
    ui.command("sites.add");
    canvas.draw(&mut ui);
    let mut catalog = kinds();
    let entries = catalog["kinds"].as_array_mut().unwrap();
    // The reference puts the three browser providers before a combined bucket tile.
    entries.retain(|kind| kind["kind"] != "b2");
    let mut bucket = entries.remove(entries.iter().position(|k| k["kind"] == "s3").unwrap());
    bucket["title"] = json!("S3 or B2");
    entries.push(bucket);
    ui.broadcast("sites.kindsResult", catalog);
    canvas.capture_dialog(&mut ui, "sites-add");
    ui.command("sites.kind:0");
    ui.command("sites.choice:3");
    ui.command("sites.advanced");
    for (key, value) in [
        ("name", "oracle"),
        ("host", ORACLE),
        ("user", "ubuntu"),
        ("authMethod", "key"),
        ("key", r"C:\Users\me\.ssh\id_ed25519"),
        ("keyPassphrase", "xxxxxxxxxx"),
        ("localFolder", DOWNLOADS),
        ("remoteFolder", HOME),
    ] {
        ui.set_sites_field(key, value);
    }
    ui.command("sites.test");
    canvas.draw(&mut ui);
    ui.broadcast("sites.result", json!({"ok":true,"itemCount":6}));
    canvas.capture(&mut ui, "sites-add-form");
}
