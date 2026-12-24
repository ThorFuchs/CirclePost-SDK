//! The code of the guides in docs/guides, against a local Delivery Service.
//! `docs/build.sh` compares every part between "guide:" lines with its page.
//! `scripts/guide-tests.sh` starts the service.

use std::sync::Arc;
use std::time::Duration;

use circlepost::mls::FormationStage;
use circlepost::{
    AuthorizationKeyStore, CircleMember, CirclePostClient, CircleStorage, CircleWatch, DeliveryOrigin, EventKind, FormationDeliveryDriver, FormationId,
    HttpTransport, InMemoryKeyStore, IntentState, LeaveOutcome, MemberCredential, MemberId, Phase, SendOutcome, WatchUpdate,
};
use circlepost_chat::{Carrier, FormationHub, Way};

type Outcome<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Moves the messages of the formation until both have reached a stage.
async fn until(hubs: [&mut FormationHub; 2], id: &str, engine: &circlepost::CircleEngine, stage: FormationStage) -> Outcome {
    let [a, b] = hubs;
    for _ in 0..200 {
        a.poll().await?;
        b.poll().await?;
        if engine.formation_status(id).await?.stage == stage {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never reached {stage:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a Delivery Service: scripts/guide-tests.sh"]
async fn first_circle() -> Outcome {
    let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is missing; run scripts/guide-tests.sh"));
    let server = env("CIRCLEPOST_S04_ORIGIN");
    let transport = HttpTransport::loopback(env("CIRCLEPOST_S04_PORT").parse()?)?;
    let dir = tempfile::tempdir()?;
    let meeting = dir.path().join("meeting");
    std::fs::create_dir(&meeting)?;

    let eva_keys: Arc<dyn AuthorizationKeyStore> = Arc::new(InMemoryKeyStore::default());
    let eva_engine = CircleStorage::open_engine(dir.path().join("eva")).await?;
    let mut eva = FormationHub::new(eva_engine.clone(), eva_keys.clone(), Carrier::open(Way::Directory(&meeting))?);

    let keys: Arc<dyn AuthorizationKeyStore> = Arc::new(InMemoryKeyStore::default());
    let directory = dir.path().join("anna");
    // guide: open
    let client = CirclePostClient::new(DeliveryOrigin::parse(&server)?, transport.clone());
    let engine = CircleStorage::open_engine(&directory).await?;
    let mut anna = FormationHub::new(engine.clone(), keys.clone(), Carrier::open(Way::Directory(&meeting))?);
    // guide: end

    // guide: create
    let circle = anna.create(&server, "Anna", vec!["Eva".into()]).await?.formation_id;
    let slots = engine.formation_status(&circle).await?.slots;
    let slot = slots.iter().find(|slot| !slot.own).expect("a place for Eva");
    let invitation = anna.invitation(&circle, &slot.slot_id).await?;
    // guide: end

    // guide: join
    let (joined, answer) = eva.accept_invitation(&invitation).await?;
    // guide: end

    // guide: answer
    anna.accept_answer(&circle, &answer).await?;
    // guide: end
    until([&mut anna, &mut eva], &joined.formation_id, &eva_engine, FormationStage::AwaitingConsent).await?;

    // guide: consent
    if eva_engine.formation_status(&joined.formation_id).await?.stage == FormationStage::AwaitingConsent {
        eva.consent(&joined.formation_id).await?;
    }
    // guide: end
    until([&mut anna, &mut eva], &circle, &engine, FormationStage::AllBound).await?;

    // guide: finalize
    if engine.formation_status(&circle).await?.stage == FormationStage::AllBound {
        anna.finalize(&circle).await?;
    }
    // guide: end
    until([&mut anna, &mut eva], &circle, &engine, FormationStage::ReadinessComplete).await?;
    until([&mut anna, &mut eva], &joined.formation_id, &eva_engine, FormationStage::ReadinessComplete).await?;

    let others = tokio::spawn({
        let (engine, client, keys, id) = (eva_engine.clone(), client.clone(), eva_keys.clone(), joined.formation_id.clone());
        async move { activate(engine, client, keys, id).await.map_err(|e| e.to_string()) }
    });
    activate(engine.clone(), client.clone(), keys.clone(), circle.clone()).await?;
    others.await??;
    let eva_member = CircleMember::open(eva_engine, client.clone(), FormationId::parse(&joined.formation_id)?, eva_keys).await?;

    // guide: member
    let member = CircleMember::open(engine, client, FormationId::parse(&circle)?, keys).await?;
    member.recover().await?;
    let session = member.session().await?;
    // guide: end

    // guide: send
    match session.send("Hello Eva", Some("message-1")).await? {
        SendOutcome::Accepted { sequence, .. } => println!("stored as number {sequence}"),
        SendOutcome::NotAccepted { .. } => println!("somebody else was faster: send it again"),
        SendOutcome::Pending { .. } => println!("no answer yet: call resume_pending() later"),
    }
    // guide: end
    assert!(matches!(session.intent_state("message-1").await?, IntentState::Accepted { .. }));

    let mut received = Vec::new();
    let mut store = |text: String| received.push(text);
    {
        let session = eva_member.session().await?;
        // guide: pull
        session.pull().await?;
        for event in session.events().await? {
            if let (EventKind::Application, Some(text)) = (event.kind, event.plaintext) {
                store(String::from_utf8_lossy(&text).into_owned());
            }
            session.acknowledge(event.sequence).await?;
        }
        // guide: end
        assert!(session.events().await?.is_empty());
    }
    assert_eq!(received, ["Hello Eva"]);

    // guide: state
    match session.intent_state("message-1").await? {
        IntentState::Accepted { .. } => println!("stored on the server"),
        IntentState::NotSent | IntentState::NotAccepted { .. } => println!("not sent: the person may send it again"),
        IntentState::Unresolved { .. } => println!("being sent: nobody knows yet"),
    }
    // guide: end

    // guide: resume
    if let Some(outcome) = session.resume_pending().await? {
        println!("the open message is settled: {outcome:?}");
    }
    // guide: end

    // guide: rotate
    let renewed = member.rotate_key().await?;
    // guide: end
    assert!(matches!(renewed.send("with a new key", None).await?, SendOutcome::Accepted { .. }));

    // guide: leave
    match member.leave().await? {
        LeaveOutcome::Left(receipt) => println!("closed at number {}", receipt.final_head),
        LeaveOutcome::Pending { .. } => println!("no answer yet: call leave() again"),
    }
    // guide: end

    let session = eva_member.session().await?;
    // guide: watch
    let mut watch = CircleWatch::new(session.clone());
    loop {
        match watch.next().await? {
            // Store what the event brings first, then acknowledge it.
            WatchUpdate::Event(event) => session.acknowledge(event.sequence).await?,
            WatchUpdate::Interrupted(error) => println!("offline: {error}"),
            WatchUpdate::Restored => println!("online again"),
            WatchUpdate::Closed { .. } => break,
        }
    }
    // guide: end
    assert_eq!(session.status().await?.phase, Phase::Closed);

    // guide: erase
    member.erase(false).await?;
    // guide: end
    assert!(member.session().await.is_err());
    Ok(())
}

async fn activate(
    engine: circlepost::CircleEngine,
    client: CirclePostClient,
    keys: Arc<dyn AuthorizationKeyStore>,
    circle: String,
) -> Outcome {
    // guide: activate
    let member_id = MemberId::parse(&engine.formation_status(&circle).await?.member_id)?;
    let key = keys.load(FormationId::parse(&circle)?, circlepost::AuthorizationKeySlot::Active)?.expect("the key that the hub saved");
    let driver = FormationDeliveryDriver::new(engine, client, MemberCredential::new(member_id, key));
    while driver.run(&circle).await?.status().stage != FormationStage::Activated {
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    // guide: end
    Ok(())
}
