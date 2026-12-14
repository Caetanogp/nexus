//! The shared handshake fixture (`packages/kit/src/link/handshake-v1.fixture.json`): fixed device keys and
//! ephemerals, the prologue, both Noise messages, `h`, both `auth` messages and a few transport messages. The phone's
//! implementation replays it. This test makes it again and checks the committed file; `NEXUS_LINK_WRITE_FIXTURE=1`
//! writes it.

use nexus_link::auth::{self, Binding, Side};
use nexus_link::frame;
use nexus_link::message::{Auth, Command, CommandState, Hello, Message};
use nexus_link::noise::{Handshake, Role, Transport};
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use serde_json::{Value, json};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

struct Device {
    id: &'static str,
    seed: [u8; 32],
    ephemeral: [u8; 32],
}

impl Device {
    fn pair(&self) -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&self.seed).expect("seed")
    }

    fn json(&self) -> Value {
        let ephemeral_public = curve25519_dalek::montgomery::MontgomeryPoint::mul_base_clamped(self.ephemeral);
        json!({
            "deviceId": self.id,
            "signingSeed": hex(&self.seed),
            "signingKey": auth::b64(self.pair().public_key().as_ref()),
            "ephemeralSecret": hex(&self.ephemeral),
            "ephemeralPublic": hex(ephemeral_public.as_bytes()),
        })
    }
}

fn sealed(transport: &mut Transport, from: &str, message: &Message) -> Value {
    let text = serde_json::to_string(message).expect("json");
    let plains = frame::split(text.as_bytes()).expect("frame");
    assert_eq!(plains.len(), 1, "the fixture's messages fit one chunk");
    let ciphertext = transport.encrypt(&plains[0]).expect("seal");
    json!({"from": from, "json": text, "plaintext": hex(&plains[0]), "ciphertext": hex(&ciphertext)})
}

fn fixture() -> Value {
    let binding = Binding {
        gateway_origin: "https://gateway.example".into(),
        tenant_id: "org_fixture".into(),
        person_id: "person_fixture".into(),
        computer_id: "6f1c2a8e-3b4d-4e5f-8a9b-0c1d2e3f4a5b".into(),
    };
    let phone = Device {
        id: "dev_phone_fixture",
        seed: [0x11; 32],
        ephemeral: [0x21; 32],
    };
    let computer = Device {
        id: "dev_computer_fixture",
        seed: [0x12; 32],
        ephemeral: [0x22; 32],
    };
    let prologue = binding.prologue();
    let mut initiator = Handshake::with_fixed_ephemeral(Role::Initiator, &prologue, phone.ephemeral);
    let mut responder = Handshake::with_fixed_ephemeral(Role::Responder, &prologue, computer.ephemeral);
    let one = initiator.write_message(&[]).expect("message 1");
    responder.read_message(&one).expect("read 1");
    let two = responder.write_message(&[]).expect("message 2");
    initiator.read_message(&two).expect("read 2");
    let hash = initiator.hash();
    assert_eq!(hash, responder.hash());
    let mut phone_side = initiator.split().expect("split");
    let mut computer_side = responder.split().expect("split");

    let signed = |side: Side, device: &Device| {
        let bytes = auth::auth_message(side, &hash);
        let signature = auth::b64(device.pair().sign(&bytes).as_ref());
        (bytes, signature)
    };
    let (computer_bytes, computer_sig) = signed(Side::Computer, &computer);
    let (phone_bytes, phone_sig) = signed(Side::Phone, &phone);
    let computer_auth = Message::Auth(Auth {
        device: computer.id.into(),
        computer: Some(binding.computer_id.clone()),
        sig: computer_sig,
        ..Auth::default()
    });
    let phone_auth = Message::Auth(Auth {
        device: phone.id.into(),
        computer: None,
        sig: phone_sig,
        ..Auth::default()
    });
    let auth_json = |transport: &mut Transport, from: &str, bytes: &[u8], message: &Message| {
        let mut value = sealed(transport, from, message);
        value["signedBytes"] = json!(hex(bytes));
        value
    };
    let computer_auth = auth_json(&mut computer_side, "computer", &computer_bytes, &computer_auth);
    let phone_auth = auth_json(&mut phone_side, "phone", &phone_bytes, &phone_auth);

    let transport = vec![
        sealed(
            &mut computer_side,
            "computer",
            &Message::Hello(Hello {
                name: "Fixture Mac".into(),
                generation: 7,
                capabilities: vec!["changes".into(), "projects".into(), "settings".into(), "start".into()],
                direct: vec!["ws://192.168.1.20:49152/v1/link".into()],
                server_time: "2026-12-04T10:00:00.000Z".into(),
                ..Hello::default()
            }),
        ),
        sealed(&mut phone_side, "phone", &Message::Ping { t: 1_796_400_000_000 }),
        sealed(&mut computer_side, "computer", &Message::Pong { t: 1_796_400_000_000 }),
        sealed(
            &mut phone_side,
            "phone",
            &Message::Command(Command {
                id: "0193a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".into(),
                thread_id: "0193a1b2-c3d4-7e5f-8a9b-1c1d2e3f4a5b".into(),
                action: json!({"kind": "send", "text": "Run the tests."}),
            }),
        ),
        sealed(
            &mut computer_side,
            "computer",
            &Message::CommandState(CommandState {
                id: "0193a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".into(),
                state: "claimed".into(),
                reason: None,
            }),
        ),
    ];
    json!({
        "description": "Device link v1 handshake fixture. Noise_NN_25519_ChaChaPoly_SHA256 with fixed ephemerals, then each side's auth over the handshake hash. Transport messages are numbered per direction from 0, auth first. Hex is lowercase; signatures and keys are standard base64 with padding. Made by crates/nexus-link/tests/fixture.rs.",
        "protocol": nexus_link::noise::PROTOCOL,
        "binding": {
            "gatewayOrigin": binding.gateway_origin,
            "tenantId": binding.tenant_id,
            "personId": binding.person_id,
            "computerId": binding.computer_id,
        },
        "prologue": hex(&prologue),
        "phone": phone.json(),
        "computer": computer.json(),
        "handshake": {"message1": hex(&one), "message2": hex(&two), "hash": hex(&hash)},
        "auth": {"computer": computer_auth, "phone": phone_auth},
        "transport": transport,
    })
}

#[test]
fn the_shared_fixture_is_the_one_this_code_makes() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/kit/src/link/handshake-v1.fixture.json");
    let made = format!("{}\n", serde_json::to_string_pretty(&fixture()).expect("json"));
    if std::env::var_os("NEXUS_LINK_WRITE_FIXTURE").is_some_and(|value| value == "1") {
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        std::fs::write(&path, &made).expect("write");
    }
    let committed = std::fs::read_to_string(&path).expect("the committed fixture");
    assert_eq!(committed, made, "run with NEXUS_LINK_WRITE_FIXTURE=1 to write it again");
}
