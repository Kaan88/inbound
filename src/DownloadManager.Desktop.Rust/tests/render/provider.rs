use super::*;

const DEST: &str = r"C:\Users\me\Downloads\Torrents";
const STEEL: &str = "tears-of-steel-4k-blender-foundation";
const UBUNTU: &str = "ubuntu-25.10-desktop-amd64.iso";

fn client() -> Desktop {
    client_with_settings(|_| {})
}

fn client_with_settings(configure: impl FnOnce(&mut Value)) -> Desktop {
    let jobs = main_jobs();
    let Update::Ready {
        mut hello,
        mut snapshot,
    } = ready(&jobs)
    else {
        unreachable!()
    };
    hello["capabilities"] = json!(["remote", "torrents", "archives", "programSettings"]);
    snapshot["settings"]["torrentsEnabled"] = json!(true);
    snapshot["settings"]["lastDestinationDirectory"] = json!(DEST);
    configure(&mut snapshot["settings"]);
    let mut ui = Desktop::default();
    ui.dark = true;
    ui.apply(Update::Ready { hello, snapshot });
    ui.select(jobs[1]["id"].as_str().unwrap());
    workspace(&mut ui, &jobs);
    history(&mut ui, &jobs[1]);
    http_details(&mut ui, &jobs[1]);
    ui
}

fn files(entries: &[(&str, f64)]) -> Vec<Value> {
    entries
        .iter()
        .enumerate()
        .map(|(i, (path, size))| {
            json!({"fileId":i.to_string(),"relativePath":path,"size":size.round() as u64,
                "selectable":true,"infected":false})
        })
        .collect()
}

fn steel_files() -> Vec<Value> {
    torrent_files()["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            json!({"fileId":f["index"].to_string(),"relativePath":f["path"],"size":f["size"],
                "selectable":true,"infected":false})
        })
        .collect()
}

// Both entry points check the account before requesting items or hosters.
fn open_torbox(ui: &mut Desktop, command: &str) {
    ui.command(command);
    ui.broadcast(
        "remote.account.result",
        json!({"ok":true,"accounts":[{"provider":"torbox","providerName":"TorBox",
            "hasKey":true,"keyUnreadable":false,"plan":"Pro","premium":true,
            "capabilities":["account","catalog","torrents","webDownloads","usenet","cacheCheck","hosterList"],
            "itemKinds":["torrents","webdl","usenet"]}]}),
    );
}

fn catalog(ui: &mut Desktop) {
    let arch = "archlinux-2026.12.01-x86_64.iso";
    let blender = "blender-4.5.3-linux-x64.tar.xz";
    let office = "LibreOffice_25.8.3_Win_x86-64 (installer + help pack)";
    let item = |id: usize, name: &str, size: f64, date: &str, expires: &str, files: Vec<Value>| {
        json!({"provider":"torbox","itemId":id.to_string(),"name":name,"size":size.round() as u64,
            "kind":match id {6 | 7 => "webdl", 8 => "usenet", _ => "torrents"},
            "stage":"ready","progress":1.0,"cached":matches!(id,2..=5 | 7),
            "createdAt":format!("2026-{date}T15:00:00Z"),"expiresAt":format!("{expires}T15:00:00Z"),
            "fileCount":if id==3 {26} else {files.len()},"files":files})
    };
    let torrents = [
        item(1, STEEL, 18.4 * GB, "12-07", "2026-12-29", steel_files()),
        item(
            2,
            "Big.Buck.Bunny.2008.2160p.Blender.Foundation",
            9.6 * GB,
            "12-07",
            "2027-01-12",
            files(&[
                ("big_buck_bunny_2160p.mkv", 9.5 * GB),
                ("big_buck_bunny.srt", 98. * 1024.),
                ("LICENSE.txt", 2048.),
            ]),
        ),
        item(
            3,
            "prelinger-archives-sample-collection (Internet Archive)",
            38.2 * GB,
            "11-21",
            "2027-01-03",
            files(&[
                ("prelinger_0001.mp4", 1.9 * GB),
                ("prelinger_0002.mp4", 1.4 * GB),
                ("prelinger_0003.mp4", 2.2 * GB),
                ("prelinger_metadata.xml", 4. * MB),
                ("prelinger_thumbs.zip", 310. * MB),
            ]),
        ),
        item(
            4,
            arch,
            1.43 * GB,
            "12-01",
            "2027-01-05",
            files(&[(arch, 1.43 * GB)]),
        ),
        item(
            5,
            "fedora-workstation-live-42 (mirror set)",
            2.6 * GB,
            "11-28",
            "2026-12-31",
            files(&[
                ("Fedora-Workstation-Live-x86_64-42.iso", 2.6 * GB),
                ("Fedora-Workstation-42-CHECKSUM", 1024.),
            ]),
        ),
    ];
    let web = [
        item(
            6,
            office,
            0.5 * GB,
            "11-19",
            "2026-12-21",
            files(&[
                ("LibreOffice_25.8.3_Win_x86-64.msi", 0.35 * GB),
                (
                    "LibreOffice_25.8.3_Win_x86-64_helppack_en-US.msi",
                    0.15 * GB,
                ),
            ]),
        ),
        item(
            7,
            blender,
            0.34 * GB,
            "11-15",
            "2026-12-24",
            files(&[(blender, 0.34 * GB)]),
        ),
    ];
    let usenet = [item(
        8,
        "debian-13.2.0-amd64-netinst.nzb",
        784. * MB,
        "11-10",
        "2026-12-19",
        files(&[("debian-13.2.0-amd64-netinst.iso", 784. * MB)]),
    )];
    let linked = |item: &Value, state: &str, status: &str| {
        json!({"id":format!("10000000-0000-4000-8000-00000000000{}",item["itemId"].as_str().unwrap()),
            "provider":"torbox","providerName":"TorBox","name":item["name"],"itemId":item["itemId"],
            "kind":item["kind"],"state":state,"stage":"ready","status":status,"destination":DEST})
    };
    ui.broadcast(
        "remote.listResult",
        json!({"ok":true,"jobs":[
            linked(&torrents[0],"localStarted","Downloading locally"),
            linked(&torrents[3],"waiting","Cached on TorBox"),
            linked(&web[0],"waiting","Downloads no longer on list")
        ]}),
    );
    let page =
        |items: &[Value]| json!({"ok":true,"items":items,"offset":0,"limit":50,"hasMore":false});
    open_torbox(ui, "torbox");
    ui.broadcast("remote.item.result", page(&torrents));
    ui.broadcast(
        "folders.spaceResult",
        json!({"ok":true,"folders":[{"path":DEST,"freeBytes":(117.1*GB) as u64,
            "totalBytes":(929.1*GB) as u64,"insideContainer":false}]}),
    );
    // Visit every tab before capturing so all three counts come from loaded pages.
    ui.command("provider.tab:1");
    ui.broadcast("remote.item.result", page(&web));
    ui.command("provider.tab:2");
    ui.broadcast("remote.item.result", page(&usenet));
    ui.command("provider.tab:0");
    ui.command("provider.row:2");
    ui.command("provider.tick:4");
    ui.command("provider.hosters");
    ui.broadcast("remote.hostersResult", hosters());
    ui.command("provider.close");
}

// The shell Inspector crop overlaps the catalog's expiry column. Compare only
// the 360-DIP TorBox detail pane, inset 14 DIPs from the workspace edge.
// At this fixture's width the workspace starts at y=89 and the detail header
// at y=89+95. The filter buttons above it change even if selection is stable.
fn catalog_detail(canvas: &Canvas) -> Vec<u8> {
    let stride = canvas.bitmap.width as usize * 4;
    let px = |dip: f32| (dip * canvas.scale) as usize;
    let right = stride - px(14.) * 4;
    let left = right - px(360.) * 4;
    canvas
        .bitmap
        .pixels
        .chunks_exact(stride)
        .take(px(BOUNDS.h - 50.))
        .skip(px(89. + 95.))
        .flat_map(|row| row[left..right].iter().copied())
        .collect()
}

#[test]
fn catalog_tabs_filters_and_file_selection() {
    let mut ui = client();
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    catalog(&mut ui);
    canvas.capture_dialog(&mut ui, "torbox-full");
    let original = canvas.dialog_content();
    let selection = catalog_detail(&canvas);
    ui.command("provider.all");
    canvas.draw(&mut ui);
    assert!(selection != catalog_detail(&canvas), "thumbnail stayed off");
    ui.command("provider.tick:4");
    ui.command("provider.tab:1");
    canvas.capture_dialog(&mut ui, "torbox-full--web");
    ui.command("provider.tab:2");
    canvas.capture_dialog(&mut ui, "torbox-full--usenet");
    ui.command("provider.tab:0");
    canvas.draw(&mut ui);
    assert!(original == canvas.dialog_content());
    assert!(selection == catalog_detail(&canvas), "lost file choices");
    ui.command("provider.filter:1");
    canvas.capture_dialog(&mut ui, "torbox-full--cached");
    assert!(
        original != canvas.dialog_content(),
        "uncached row still visible"
    );
    assert!(
        selection == catalog_detail(&canvas),
        "cached item deselected"
    );
    ui.command("provider.all");
    canvas.draw(&mut ui);
    assert!(
        selection != catalog_detail(&canvas),
        "cached thumbnail stayed off"
    );
    ui.command("provider.tick:4");
    canvas.draw(&mut ui);
    assert!(
        selection == catalog_detail(&canvas),
        "cached choice not restored"
    );
    ui.command("provider.filter:2");
    canvas.capture_dialog(&mut ui, "torbox-full--onlist");
    assert!(
        selection != catalog_detail(&canvas),
        "unlinked item retained"
    );
    let linked = canvas.dialog_content();
    ui.broadcast("remote.listResult", json!({"ok":true,"jobs":[]}));
    canvas.draw(&mut ui);
    assert!(linked != canvas.dialog_content(), "stale On list rows");
}

fn hosters() -> Value {
    let mut hosts: Vec<_> = [
        ("123Pan", false, 5, 500., 0.),
        ("1Fichier", true, 50, 9.8 * 1024., 200.),
        ("Dropbox", true, 100, 9.8 * 1024., 0.),
        ("MediaFire", true, 100, 9.8 * 1024., 20.),
        ("Mega", true, 20, 2048., 0.),
    ]
    .into_iter()
    .map(|(name, up, links, daily, limit)| {
        json!({"name":name,"available":up,"dailyLinkLimit":links,"dailyLinksUsed":0,
            "dailyBandwidthLimit":(daily*GB) as u64,"dailyBandwidthUsed":0,
            "perLinkSizeLimit":(limit*GB) as u64})
    })
    .collect();
    // The reference names five hosts; the title counts the entire scrollable list.
    hosts.extend((6..=171).map(|i| json!({"name":format!("Host {i}"),"available":i<=156})));
    json!({"ok":true,"provider":"torbox","hosters":hosts})
}

#[test]
fn hoster_filter_and_reload_preserve_catalog() {
    let mut ui = client();
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    let shell = canvas.dialog_content();
    open_torbox(&mut ui, "torbox-hosters");
    ui.broadcast("remote.hostersResult", hosters());
    canvas.draw(&mut ui);
    assert!(shell != canvas.dialog_content());
    ui.command("provider.close");
    canvas.draw(&mut ui);
    assert!(shell == canvas.dialog_content());

    catalog(&mut ui);
    canvas.draw(&mut ui);
    let catalog = canvas.dialog_content();
    ui.command("provider.hosters");
    ui.broadcast("remote.hostersResult", hosters());
    canvas.capture_dialog(&mut ui, "torbox-hosters");
    let all = canvas.dialog_content();
    ui.command("provider.down");
    canvas.draw(&mut ui);
    let down = canvas.dialog_content();
    assert!(down != all);
    ui.command("provider.reload");
    ui.broadcast(
        "remote.hostersResult",
        json!({"ok":true,"provider":"torbox","hosters":[{"name":"123Pan","available":true}]}),
    );
    canvas.draw(&mut ui);
    assert!(
        down != canvas.dialog_content(),
        "recovered hosts still down"
    );
    ui.command("provider.close");
    canvas.draw(&mut ui);
    assert!(
        catalog == canvas.dialog_content(),
        "lost underlying catalog"
    );
}

#[test]
fn container_packages_skip_unsupported_entries() {
    let mut ui = client_with_settings(|settings| {
        settings["defaultDownloadDirectory"] = json!(r"C:\Users\me\Downloads");
        settings["favoriteFolders"] = json!([{"name":"Downloads","path":r"C:\Users\me\Downloads"}]);
    });
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    ui.intake(
        "container-import",
        r"C:\Users\me\Downloads\documentation-mirrors.dlc",
    );
    // Host rejects direct ordinary links; use selectable unresolved entries.
    // Fedora follows the mockup's TorBox hoster chip (magnet is a distinct kind).
    // Keep the displayed 15:09 without expiring on the capture machine's date.
    ui.broadcast(
        "remote.container.previewResult",
        json!({"ok":true,"format":"dlc","previewId":"50000000-0000-4000-8000-000000000001",
            "canCombinePackages":true,"canSendToJd":true,"expiresAt":"9999-12-31T15:09:00Z","packages":[
                {"index":0,"name":"Linux install media","entryCount":3},
                {"index":1,"name":"Open data","entryCount":2}
            ],"entries":[
                {"entryId":1,"packageIndex":0,"displayName":"debian-13.2.0-amd64-netinst.iso",
                    "kind":"undetermined","size":(784.*MB) as u64,"canAdd":true},
                {"entryId":2,"packageIndex":0,"displayName":"fedora-workstation-live-42","kind":"hosterLink","canAdd":true},
                {"entryId":3,"packageIndex":0,"displayName":"archive.org/download/ubuntu-iso-mirror","kind":"folderLink","canAdd":true},
                {"entryId":4,"packageIndex":1,"displayName":"open-images-v7-validation.tar.gz",
                    "kind":"undetermined","size":(12.6*GB) as u64,"canAdd":true},
                {"entryId":5,"packageIndex":1,"displayName":"census-microdata-2025-protected.zip","kind":"undetermined","canAdd":true},
                {"entryId":6,"displayName":"ftp-legacy-share-entry","kind":"unsupported","canAdd":false,
                    "reason":"This app can't use this."}
            ]}),
    );
    ui.command("intake.favorite");
    ui.command("intake.all");
    canvas.capture_dialog(&mut ui, "container-import");
    let selected = canvas.dialog_content();
    ui.command("intake.package");
    canvas.draw(&mut ui);
    assert!(
        selected != canvas.dialog_content(),
        "package checkbox did not toggle"
    );
    ui.command("intake.package");
    ui.command("intake.row.2.0");
    canvas.draw(&mut ui);
    assert!(
        selected == canvas.dialog_content(),
        "unsupported row toggled"
    );
    ui.command("intake.group.0");
    canvas.draw(&mut ui);
    assert!(
        selected != canvas.dialog_content(),
        "package stayed selected"
    );
    ui.command("intake.group.0");
    canvas.draw(&mut ui);
    assert!(selected == canvas.dialog_content());
}

#[test]
fn mixed_torrent_routes_and_file_choices() {
    let mut ui = client();
    ui.apply(Update::Events(vec![
        json!({"type":"remote.changed","payload":{"change":"account","account":{
            "provider":"torbox","providerName":"TorBox","hasKey":true,
            "keyUnreadable":false,"capabilities":["torrents","cacheCheck"]
        }}}),
    ]));
    let jobs = main_jobs();
    ui.filter("tor");
    ui.select(jobs[0]["id"].as_str().unwrap());
    // Selection has no live transport in this fixture; replay the history below.
    ui.command("dismiss");
    history(&mut ui, &jobs[0]);
    ui.broadcast(
        "settings.changed",
        json!({"torrentsEnabled":true,"lastDestinationDirectory":DEST,
        "favoriteFolders":[{"path":DEST}],"queues":[{"id":1,"name":"Main queue"}]}),
    );
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    let hash = "847ade80641d57b5cd77da6640b90f14408aa7d8";
    let input = format!(
        "magnet:?xt=urn:btih:{hash}&dn={STEEL}\nC:\\Users\\me\\Downloads\\{UBUNTU}.torrent"
    );
    ui.intake("torrent-add", &input);
    ui.broadcast(
        "torrent.inspectResult",
        json!({"ok":true,"kind":"magnet","name":STEEL,"infoHash":hash}),
    );
    let bytes = (6.12 * GB) as u64;
    ui.broadcast(
        "torrent.inspectResult",
        json!({"ok":true,"kind":"torrentFile","name":UBUNTU,"totalBytes":bytes,
            "destination":DEST,"freeBytes":(117.1*GB) as u64,
            "files":[{"index":0,"path":UBUNTU,"size":bytes,"wanted":true,"priority":"normal"}]}),
    );
    ui.command("intake.expand.1");
    ui.command("intake.route.0");
    let files = steel_files();
    let ordered = [0, 1, 3, 5, 7, 2, 4, 6, 8].map(|i| files[i].clone());
    ui.broadcast(
        "remote.classifyResult",
        json!({"ok":true,"provider":"torbox","kind":"magnet","name":STEEL,
            "cached":true,"files":ordered}),
    );
    ui.command("intake.row.0.4");
    canvas.capture_dialog(&mut ui, "torrent-add");
    let mixed = canvas.dialog_content();
    ui.command("intake.row.0.0");
    canvas.draw(&mut ui);
    assert!(
        mixed != canvas.dialog_content(),
        "cached file stayed selected"
    );
    ui.command("intake.row.0.0");
    ui.command("intake.expand.0");
    canvas.draw(&mut ui);
    let collapsed = canvas.dialog_content();
    assert!(collapsed != mixed, "cached file tree stayed open");
    ui.command("intake.expand.1");
    canvas.draw(&mut ui);
    assert!(collapsed != canvas.dialog_content(), "local files missing");
    ui.command("intake.expand.1");
    ui.command("intake.expand.0");
    canvas.draw(&mut ui);
    assert!(mixed == canvas.dialog_content(), "lost mixed route choices");
}
