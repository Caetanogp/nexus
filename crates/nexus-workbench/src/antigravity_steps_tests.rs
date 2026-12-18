use super::*;
use rusqlite::Connection;

/// A folder of its own per test (tests run in parallel), removed when the value drops.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        let dir = std::env::temp_dir().join(format!("nexus-agy-steps-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 0x80 {
        out.push((value as u8 & 0x7f) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// One protobuf field. A message keeps its fields in order, repeated ones included.
enum F {
    Int(u64, u64),
    Bytes(u64, Vec<u8>),
    Fixed32(u64),
}

fn text(field: u64, text: &str) -> F {
    F::Bytes(field, text.as_bytes().to_vec())
}

fn msg(field: u64, fields: Vec<F>) -> F {
    F::Bytes(field, encode(&fields))
}

fn encode(fields: &[F]) -> Vec<u8> {
    let mut out = Vec::new();
    for field in fields {
        match field {
            F::Int(number, value) => {
                varint(number << 3, &mut out);
                varint(*value, &mut out);
            }
            F::Bytes(number, bytes) => {
                varint((number << 3) | 2, &mut out);
                varint(bytes.len() as u64, &mut out);
                out.extend(bytes);
            }
            F::Fixed32(number) => {
                varint((number << 3) | 5, &mut out);
                out.extend(7u32.to_le_bytes());
            }
        }
    }
    out
}

/// The metadata every step carries: its time (5.1), the call a result answers (5.4) and fields this reader skips.
fn metadata(seconds: u64, call: Option<&str>) -> F {
    let mut fields = vec![
        msg(1, vec![F::Int(1, seconds), F::Int(2, 250_000_000)]),
        msg(20, vec![text(1, "trajectory"), F::Int(2, 9)]),
        F::Fixed32(9),
    ];
    if let Some(call) = call {
        fields.push(msg(4, vec![text(1, call), text(2, "run_command"), text(3, "{}")]));
    }
    msg(5, fields)
}

/// A step's payload: its type (1), status (4) and metadata (5) around `body`, as agy lays it out.
fn step(kind: u64, status: u64, seconds: u64, call: Option<&str>, body: Vec<F>) -> Vec<u8> {
    let mut fields = vec![F::Int(1, kind), F::Int(4, status), metadata(seconds, call)];
    fields.extend(body);
    encode(&fields)
}

/// A conversation database with agy's `steps` table and these (idx, step_type, status, payload) rows.
fn conversation(dir: &TempDir, rows: &[(i64, i64, i64, Option<Vec<u8>>)]) -> PathBuf {
    let path = dir.0.join("conversations");
    std::fs::create_dir_all(&path).expect("dir");
    let path = path.join("0b9c8a1e-6f4d-4b2a-9c3e-1d2f3a4b5c6d.db");
    let db = Connection::open(&path).expect("open");
    db.execute_batch(
        "CREATE TABLE `steps` (`idx` integer,`step_type` integer NOT NULL DEFAULT 0,`status` integer NOT NULL \
         DEFAULT 0,`has_subtrajectory` numeric NOT NULL DEFAULT false,`metadata` blob,`error_details` blob,\
         `permissions` blob,`task_details` blob,`render_info` blob,`step_payload` blob,`step_format` integer NOT NULL \
         DEFAULT 0,PRIMARY KEY (`idx`));",
    )
    .expect("table");
    for (idx, kind, status, payload) in rows {
        db.execute(
            "INSERT INTO steps (idx, step_type, status, step_payload) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![idx, kind, status, payload],
        )
        .expect("row");
    }
    path
}

fn prompt(seconds: u64, words: &str) -> Vec<u8> {
    step(
        14,
        3,
        seconds,
        None,
        vec![msg(
            19,
            vec![text(2, words), msg(12, vec![msg(12, vec![text(1, "file:///work")])])],
        )],
    )
}

fn reply(seconds: u64, words: &str, calls: Vec<F>) -> Vec<u8> {
    let mut body = vec![text(1, words), text(3, "thinking it over"), text(8, words)];
    body.extend(calls);
    step(15, 3, seconds, None, vec![msg(20, body)])
}

fn call(id: &str, name: &str, input: &str) -> F {
    msg(7, vec![text(1, id), text(2, name), text(3, input)])
}

#[test]
fn a_turn_reads_as_its_prompt_reply_calls_results_and_compaction() {
    let dir = TempDir::new();
    let failed = step(
        132,
        7,
        103,
        Some("call_2"),
        vec![
            msg(31, vec![text(2, "exit status 1"), text(3, "detail")]),
            msg(140, vec![]),
        ],
    );
    let path = conversation(
        &dir,
        &[
            (0, 14, 3, Some(prompt(100, "list the files"))),
            (
                1,
                15,
                3,
                Some(reply(
                    101,
                    "Listing them.",
                    vec![
                        call("call_1", "run_command", r#"{"CommandLine":"ls"}"#),
                        call("call_2", "read_file", "{}"),
                    ],
                )),
            ),
            (
                2,
                132,
                3,
                Some(step(132, 3, 102, Some("call_1"), vec![msg(140, vec![])])),
            ),
            (3, 132, 7, Some(failed)),
            (
                4,
                132,
                6,
                Some(step(132, 6, 104, Some("call_3"), vec![msg(148, vec![])])),
            ),
            (5, 15, 3, Some(reply(105, "Done.", vec![]))),
            (
                6,
                23,
                3,
                Some(step(23, 3, 106, None, vec![msg(30, vec![text(5, "summary")])])),
            ),
            // A task notice: agy's own, not shown.
            (7, 101, 3, Some(step(101, 3, 107, None, vec![msg(114, vec![])]))),
        ],
    );
    let steps = read(&path, 0, false).expect("read");
    let bodies: Vec<(i64, Status, Body)> = steps.iter().map(|s| (s.idx, s.status, s.body.clone())).collect();
    assert_eq!(
        bodies,
        vec![
            (
                0,
                Status::Done,
                Body::Prompt {
                    text: "list the files".into()
                }
            ),
            (
                1,
                Status::Done,
                Body::Reply {
                    text: "Listing them.".into(),
                    thinking: "thinking it over".into(),
                    calls: vec![
                        Call {
                            id: "call_1".into(),
                            name: "run_command".into(),
                            input: r#"{"CommandLine":"ls"}"#.into()
                        },
                        Call {
                            id: "call_2".into(),
                            name: "read_file".into(),
                            input: "{}".into()
                        },
                    ],
                }
            ),
            (
                2,
                Status::Done,
                Body::ToolResult {
                    call: "call_1".into(),
                    error: None
                }
            ),
            (
                3,
                Status::Failed,
                Body::ToolResult {
                    call: "call_2".into(),
                    error: Some("exit status 1".into())
                }
            ),
            (
                4,
                Status::Background,
                Body::ToolResult {
                    call: "call_3".into(),
                    error: None
                }
            ),
            (
                5,
                Status::Done,
                Body::Reply {
                    text: "Done.".into(),
                    thinking: "thinking it over".into(),
                    calls: vec![]
                }
            ),
            (6, Status::Done, Body::Compacted),
            (7, Status::Done, Body::Other),
        ]
    );
    assert_eq!(steps[0].at_ms, Some(100_250), "5.1, seconds and nanoseconds");
    assert_eq!(read(&path, 5, false).expect("read").len(), 3, "from an idx on");
}

#[test]
fn reading_stops_before_a_step_agy_is_still_writing() {
    let dir = TempDir::new();
    let path = conversation(
        &dir,
        &[
            (0, 14, 3, Some(prompt(100, "go"))),
            // Generating: its text may still change.
            (1, 15, 1, Some(reply(101, "Half an ans", vec![]))),
            (2, 132, 3, Some(step(132, 3, 102, Some("call_1"), vec![]))),
        ],
    );
    let settled: Vec<i64> = read(&path, 0, false).expect("read").iter().map(|s| s.idx).collect();
    assert_eq!(settled, vec![0]);
    // The run ended: the step reads as it stands.
    let everything: Vec<i64> = read(&path, 0, true).expect("read").iter().map(|s| s.idx).collect();
    assert_eq!(everything, vec![0, 1, 2]);
}

#[test]
fn a_step_off_the_known_layout_reads_as_other() {
    let dir = TempDir::new();
    let mut cut = prompt(100, "a prompt cut short");
    cut.truncate(cut.len() - 3);
    let path = conversation(
        &dir,
        &[
            // 19 as a varint, not a message.
            (0, 14, 3, Some(encode(&[F::Int(19, 1)]))),
            (1, 14, 3, Some(cut)),
            // A result that names no call.
            (2, 132, 3, Some(step(132, 3, 102, None, vec![]))),
            // A call with no name.
            (
                3,
                15,
                3,
                Some(step(
                    15,
                    3,
                    103,
                    None,
                    vec![msg(20, vec![msg(7, vec![text(1, "call_1")])])],
                )),
            ),
            (4, 14, 3, None),
            (5, 14, 3, Some(prompt(105, "still read"))),
        ],
    );
    let bodies: Vec<Body> = read(&path, 0, false)
        .expect("read")
        .into_iter()
        .map(|s| s.body)
        .collect();
    let mut expected = vec![Body::Other; 5];
    expected.push(Body::Prompt {
        text: "still read".into(),
    });
    assert_eq!(bodies, expected);
}

#[test]
fn a_file_without_steps_is_an_error() {
    let dir = TempDir::new();
    let path = dir.0.join("empty.db");
    Connection::open(&path)
        .expect("open")
        .execute_batch("CREATE TABLE other (x)")
        .expect("table");
    assert!(read(&path, 0, false).is_err());
    assert!(read(&dir.0.join("missing.db"), 0, false).is_err());
}

#[test]
fn a_results_output_file_is_beside_its_conversation_in_the_profile() {
    let database = Path::new("/home/p/.gemini/antigravity-cli/conversations/0b9c8a1e-6f4d-4b2a-9c3e-1d2f3a4b5c6d.db");
    assert_eq!(
        output_file(database, 12),
        Some(PathBuf::from(
            "/home/p/.gemini/antigravity-cli/brain/0b9c8a1e-6f4d-4b2a-9c3e-1d2f3a4b5c6d/.system_generated/steps/12/output.txt"
        ))
    );
}
