#![cfg(windows)]

use inbound_desktop::list::{self, List, ProviderLayout};
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

fn render(list: &mut List, jobs: &[Value]) -> HashMap<String, Rect> {
    let mut bitmap = Bitmap::new(1400, 420);
    let mut gfx = Gfx::new();
    let mut hits = HashMap::new();
    list::draw(
        &mut Painter::new(&mut bitmap, &mut gfx, 1.),
        Rect::new(0., 0., 1400., 420.),
        list,
        jobs,
        true,
        &mut |rect, key| {
            hits.insert(key.to_owned(), rect);
        },
    );
    hits
}

#[test]
fn reopen_restores_rendered_columns_and_expansions_but_not_selection() {
    let jobs = [
        json!({"id":"a","fileName":"part10"}),
        json!({"id":"b","fileName":"part2"}),
        json!({"id":"t","fileName":"files","torrent":{"hasMetadata":true,"fileCount":2}}),
    ];
    let groups = vec![json!({"id":"p","name":"Pair","jobIds":["a","b"]})];
    let mut list = List::default();
    list.groups = groups.clone();
    assert!(list.activate("expand:p", &jobs, false, false));
    assert!(list.activate("row:b", &jobs, false, false));
    assert!(list.activate("sort:name", &jobs, false, false));
    list.toggle_column("q");
    render(&mut list, &jobs);
    assert!(list.drag_thumb("list:resize:size", 22., 0.));

    list.torrents = true;
    assert!(list.activate("torrent-expand:t", &jobs, false, false));
    assert!(list.activate("sort:up", &jobs, false, false));
    list.toggle_column("peers");
    assert!(list.resize_key("sort:size", -1));

    list.torrents = false;
    list.provider_view = true;
    assert!(list.activate("sort:status", &jobs, false, false));
    assert!(list.resize_key("sort:size", 1));
    let mut provider = ProviderLayout::default();
    provider.toggle(1);
    assert!(provider.resize(3, 1200., 17.));
    provider.sort = Some((3, true));

    // Exercise both independent table payloads across a JSON boundary.
    let bytes = serde_json::to_vec(&json!({
        "table":list.layout(), "providerTable":provider.layout()
    }))
    .unwrap();
    let saved: Value = serde_json::from_slice(&bytes).unwrap();
    let mut table = ProviderLayout::default();
    assert!(table.restore_layout(&saved["providerTable"]));
    assert_eq!(table.sort, Some((3, true)));
    assert!(!table.visible(1));
    assert_eq!(table.widths(1200.)[3], 91.);

    let mut reopened = List::default();
    assert!(reopened.restore_layout(&saved["table"]));
    reopened.reconcile(&jobs);
    reopened.groups = groups;
    reopened.reconcile(&jobs);
    assert!(reopened.selected.is_empty() && reopened.focus.is_none());
    let hits = render(&mut reopened, &jobs);
    assert!(!hits.contains_key("sort:q"));
    assert!(hits.contains_key("row:a") && hits.contains_key("row:b"));
    assert_eq!((reopened.sort, reopened.descending), (Some("name"), false));
    let size_width =
        |hits: &HashMap<String, Rect>| hits["sort:size"].w + hits["list:resize:size"].w;
    assert_eq!(size_width(&hits), 100.);

    reopened.torrents = true;
    reopened.reconcile_filtered(&jobs, &jobs[2..]);
    let hits = render(&mut reopened, &jobs[2..]);
    assert_eq!(size_width(&hits), 68.);
    assert!(!hits.contains_key("sort:peers"));
    assert_eq!((reopened.sort, reopened.descending), (Some("up"), true));
    assert_eq!(reopened.torrent_reads(&jobs[2..]), ["t"]);

    reopened.torrents = false;
    reopened.provider_view = true;
    reopened.reconcile(&jobs);
    assert_eq!(size_width(&render(&mut reopened, &jobs)), 88.);
    assert_eq!(
        (reopened.sort, reopened.descending),
        (Some("status"), false)
    );
    reopened.reset_columns();
    reopened.provider_view = false;
    reopened.reconcile(&jobs);
    assert_eq!(size_width(&render(&mut reopened, &jobs)), 100.);
}

#[test]
fn live_resort_keeps_ctrl_selection_and_shift_anchor_by_id() {
    let mut list = List::default();
    list.provider = vec![json!({"id":"remote","state":"waiting","provider":"torbox"})];
    let mut jobs = vec![
        json!({"id":"a","fileName":"part10"}),
        json!({"id":"b","fileName":"part2"}),
        json!({"id":"c","fileName":"part3"}),
    ];
    assert!(list.activate("sort:name", &jobs, false, false));
    let hits = render(&mut list, &jobs);
    assert!(hits["provider:remote"].y < hits["row:b"].y);
    assert!(hits["row:b"].y < hits["row:c"].y && hits["row:c"].y < hits["row:a"].y);
    assert!(list.activate("row:a", &jobs, false, false));
    assert!(list.activate("row:b", &jobs, true, false));

    jobs[1]["fileName"] = json!("part12");
    jobs.reverse();
    jobs.push(json!({"id":"d","fileName":"part11"}));
    list.reconcile(&jobs);
    assert_eq!(list.selected, HashSet::from(["a".into(), "b".into()]));
    assert_eq!(list.focus.as_deref(), Some("b"));
    // Current range is a,d,b. The old first-row anchor would select c,a.
    assert!(list.activate("row:a", &jobs, false, true));
    assert_eq!(
        list.selected,
        HashSet::from(["a".into(), "b".into(), "d".into()])
    );
    jobs.retain(|j| j["id"] != "a");
    list.reconcile(&jobs);
    assert!(list.focus.is_none());
    assert_eq!(list.selected, HashSet::from(["b".into(), "d".into()]));
    list.select_all(&jobs);
    assert_eq!(
        list.selected,
        HashSet::from(["b".into(), "c".into(), "d".into()])
    );
}
