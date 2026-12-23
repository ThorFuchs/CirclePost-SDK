//! Two devices in the real network of this computer, over multicast DNS.

use std::collections::BTreeSet;
use std::time::Duration;

use circlepost_lan::{LanCarrier, LanEvent};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

fn tags(tags: &[&str]) -> BTreeSet<String> {
    tags.iter().map(|t| format!("{t}-{}", std::process::id())).collect()
}

async fn next(events: &mut Receiver<LanEvent>) -> LanEvent {
    timeout(Duration::from_secs(20), events.recv()).await.expect("an event in time").unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn devices_find_each_other_and_notice_changed_tags() {
    let mut devices = [LanCarrier::new().unwrap(), LanCarrier::new().unwrap()];
    // The smaller name connects: b leaves and comes back, so a has to notice.
    devices.sort_by(|(x, _), (y, _)| x.name().cmp(y.name()));
    let [(a, mut a_events), (b, mut b_events)] = devices;
    let is_b = LanEvent::Connected { peer: b.name().into() };
    a.set_tags(tags(&["one"])).unwrap();
    b.set_tags(tags(&["two"])).unwrap();
    assert!(timeout(Duration::from_secs(3), a_events.recv()).await.is_err(), "no shared attempt");

    b.set_tags(tags(&["two", "one"])).unwrap();
    assert_eq!(next(&mut a_events).await, is_b);
    assert_eq!(next(&mut b_events).await, LanEvent::Connected { peer: a.name().into() });
    a.send(b"envelope").unwrap();
    assert_eq!(next(&mut b_events).await, LanEvent::Envelope { envelope: b"envelope".into(), peer: a.name().into() });

    let gone = LanEvent::Disconnected { peer: b.name().into() };
    b.set_tags(BTreeSet::new()).unwrap();
    assert_eq!(next(&mut a_events).await, gone);
    b.set_tags(tags(&["one"])).unwrap();
    assert_eq!(next(&mut a_events).await, is_b);
    b.close().await;
    assert_eq!(next(&mut a_events).await, gone);
    a.close().await;
}
