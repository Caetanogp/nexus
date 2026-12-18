use super::*;
use crate::{Input, codex, driver::Start};

#[tokio::test(start_paused = true)]
async fn a_childs_first_scoped_item_exposes_its_interrupt_target_after_a_spend_trip() {
    for (method, params) in [
        ("item/started", json!({"item":{"type":"agentMessage","id":"answer"}})),
        ("item/agentMessage/delta", json!({"itemId":"answer","delta":"Child"})),
    ] {
        let (wb, _, _) = fixture_for(SessionAgent::Codex);
        let mut driver = codex::Driver::new(&Start {
            mode: crate::event::PermissionMode::Default,
            model: None,
            effort: None,
            fast: false,
            native_id: "native",
            resume: false,
            fork: false,
            cwd: "/fixture",
            rewind: None,
            rewind_required: false,
            on_subscription: false,
            instructions: None,
            prompt: None,
            name: None,
        });
        driver.open();
        driver.read(r#"{"id":2,"result":{"thread":{"id":"native"}}}"#);
        driver.read(r#"{"method":"turn/started","params":{"threadId":"native","turn":{"id":"lead"}}}"#);
        let (mut live, mut input) = crate::test_live::test_live(driver);
        Arc::get_mut(&mut live).expect("unregistered producer").agent = SessionAgent::Codex;
        wb.inner
            .live
            .lock()
            .expect("live registry")
            .insert("side".into(), live.clone());
        wb.begin_own_turn("side", &live).expect("person turn");
        {
            let mut state = live.state();
            state.turns.front_mut().expect("person turn").person = true;
            state.spawned = true;
            state.capabilities = Some(crate::event::AgentCapabilities {
                stop: vec!["agent".into()],
                ..Default::default()
            });
        }
        let mut descendant = wb.reader().thread("side").expect("store read").expect("session");
        descendant.summary.id = "descendant".into();
        descendant.summary.parent_thread_id = Some("side".into());
        wb.store().insert_thread(&descendant).expect("spend tree descendant");
        wb.inner.config.lock().expect("config").orchestration.crew_spend_usd = Some(1.0);

        let read = |line: serde_json::Value| {
            wb.outs("side", &live, live.read_output(Some(&line.to_string())))
                .expect("handle Codex notification");
        };
        read(
            json!({"method":"item/started","params":{"threadId":"native","turnId":"lead","item":{
                "type":"subAgentActivity","id":"call","kind":"started","agentThreadId":"child","agentPath":"/root/scan"
            }}}),
        );
        assert!(live.state().book.running_agents(true).is_empty());
        wb.count_call("side", &live, "fixture-model", &Usage::default());
        assert!(wb.tripped("side"));
        assert!(input.try_recv().is_err());

        let mut params = params;
        params["threadId"] = json!("child");
        params["turnId"] = json!("child-turn");
        read(json!({"method":method,"params":params}));
        let request = tokio::time::timeout(std::time::Duration::from_secs(1), input.recv())
            .await
            .expect("spend trip requests a stop");
        let Some(Input::Line(request)) = request else {
            panic!("expected native stop request");
        };
        let request: serde_json::Value = serde_json::from_str(&request).expect("native request");
        assert_eq!(request["method"], "turn/interrupt");
        assert_eq!(request["params"], json!({"threadId":"child","turnId":"child-turn"}));
        assert!(live.state().turns.front().is_some_and(|turn| turn.person));

        read(json!({"id":request["id"],"result":{}}));
    }
}
