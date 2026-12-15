use std::collections::BTreeMap;

use super::*;
use serde_json::{Value, json};
use std::time::Instant;

/// The cases both CLIs read.
const FIXTURE: &str = include_str!("../../../apps/cli/tests/fixtures/interfaces/antigravity-usage.json");

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("antigravity-usage.json")
}

/// A folder of its own per test (tests run in parallel), removed when the value drops.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("nexus-agy-usage-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        TempDir(dir)
    }

    fn join(&self, name: impl AsRef<Path>) -> PathBuf {
        self.0.join(name)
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

/// A protobuf message to encode: varints, nested messages, and the text and fixed-size fields the reader must
/// skip without reading.
enum Node {
    Varint(u64),
    Message(BTreeMap<u64, Node>),
    Text(&'static str),
    Fixed32(u32),
}

fn encode(message: &BTreeMap<u64, Node>) -> Vec<u8> {
    let mut out = Vec::new();
    for (field, node) in message {
        match node {
            Node::Varint(value) => {
                varint(field << 3, &mut out);
                varint(*value, &mut out);
            }
            Node::Message(inner) => {
                let bytes = encode(inner);
                varint((field << 3) | 2, &mut out);
                varint(bytes.len() as u64, &mut out);
                out.extend(bytes);
            }
            Node::Text(text) => {
                varint((field << 3) | 2, &mut out);
                varint(text.len() as u64, &mut out);
                out.extend(text.as_bytes());
            }
            Node::Fixed32(value) => {
                varint((field << 3) | 5, &mut out);
                out.extend(value.to_le_bytes());
            }
        }
    }
    out
}

fn message(node: &mut Node) -> &mut BTreeMap<u64, Node> {
    match node {
        Node::Message(inner) => inner,
        _ => panic!("not a message"),
    }
}

/// A row's `fields` (paths such as `"1.4.3"`) as protobuf bytes, with text at 2 and 1.3, and, when the row has a
/// `retry_infos` (1.17), text at 1.17.1.5 and a fixed32 at 1.17.3: all of them the reader must skip.
fn row_bytes(fields: &serde_json::Map<String, Value>) -> Vec<u8> {
    let mut root = Node::Message(BTreeMap::new());
    for (path, value) in fields {
        let numbers: Vec<u64> = path.split('.').map(|n| n.parse().expect("field number")).collect();
        let (leaf, parents) = numbers.split_last().expect("a path");
        let mut at = &mut root;
        for parent in parents {
            at = message(at)
                .entry(*parent)
                .or_insert_with(|| Node::Message(BTreeMap::new()));
        }
        message(at).insert(*leaf, Node::Varint(value.as_u64().expect("a count")));
    }
    let top = message(&mut root);
    top.insert(2, Node::Text("the person's prompt"));
    let step = message(top.entry(1).or_insert_with(|| Node::Message(BTreeMap::new())));
    step.insert(3, Node::Text("the model's answer"));
    if let Some(copies) = step.get_mut(&17) {
        let copies = message(copies);
        copies.insert(3, Node::Fixed32(7));
        copies.insert(
            1,
            Node::Message(BTreeMap::from([(5, Node::Text("gemini-3.8-flash-high"))])),
        );
    }
    encode(message(&mut root))
}

/// A conversation file with `rows` (idx, data) in insertion order, as `agy` lays it out.
fn conversation(path: &Path, rows: &[(i64, Vec<u8>)]) {
    let db = Connection::open(path).expect("open");
    db.execute_batch("CREATE TABLE gen_metadata (idx INTEGER, data BLOB, size INTEGER)")
        .expect("table");
    for (idx, data) in rows {
        db.execute(
            "INSERT INTO gen_metadata (idx, data, size) VALUES (?1, ?2, ?3)",
            rusqlite::params![idx, data, data.len() as i64],
        )
        .expect("row");
    }
}

fn usage_row(input: u64, output: u64) -> Vec<u8> {
    let fields = json!({ "1.4.2": input, "1.4.3": output });
    row_bytes(fields.as_object().expect("fields"))
}

fn record(idx: i64, input: u64, output: u64) -> Record {
    Record {
        idx,
        input_tokens: input,
        output_tokens: output,
        cache_read_tokens: 0,
        cache_creation_tokens: 0,
    }
}

#[test]
fn every_fixture_case_reads_as_it_expects() {
    let dir = TempDir::new();
    let fixture = fixture();
    let cases = fixture["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for (n, case) in cases.iter().enumerate() {
        let name = case["name"].as_str().expect("name");
        let rows: Vec<(i64, Vec<u8>)> = case["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| {
                let data = match row.get("hex").and_then(Value::as_str) {
                    Some(hex) => (0..hex.len())
                        .step_by(2)
                        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex"))
                        .collect(),
                    None => row_bytes(row["fields"].as_object().expect("fields")),
                };
                (row["idx"].as_i64().expect("idx"), data)
            })
            .collect();
        let path = dir.join(format!("{n}.db"));
        conversation(&path, &rows);
        let read = read(&path, case["baseline"].as_i64());
        let expect = &case["expect"];
        let wanted = match expect["usage"].as_str() {
            Some("known") => Usage::Known(
                expect["records"]
                    .as_array()
                    .expect("records")
                    .iter()
                    .map(|record| Record {
                        idx: record["idx"].as_i64().expect("idx"),
                        input_tokens: record["input_tokens"].as_u64().expect("input"),
                        output_tokens: record["output_tokens"].as_u64().expect("output"),
                        cache_read_tokens: record["cache_read_tokens"].as_u64().expect("cache read"),
                        cache_creation_tokens: record["cache_creation_tokens"].as_u64().expect("cache write"),
                    })
                    .collect(),
            ),
            Some("unknown") => Usage::Unknown(expect["reason"].as_str().expect("reason").to_string()),
            other => panic!("{name}: usage {other:?}"),
        };
        assert_eq!(read, wanted, "{name}");
    }
}

#[test]
fn walker_skips_every_other_field_and_refuses_malformed_bytes() {
    let fields = json!({
        "1.4.1": 312, "1.4.2": 5, "1.4.3": 6, "1.4.4": 7, "1.4.5": 8, "1.4.9": 4, "1.4.10": 2,
        "1.17.2.2": 99, "1.17.2.3": 98,
    });
    let row = decode(&row_bytes(fields.as_object().expect("fields"))).expect("decodes");
    assert_eq!(
        row,
        Row {
            usage: Counts {
                input: Some(5),
                output: Some(6),
                cache_write: Some(7),
                cache_read: Some(8),
                thinking: Some(4),
                response: Some(2),
            },
        }
    );
    // Empty data: no counts, and nothing malformed.
    assert_eq!(decode(&[]), Ok(Row::default()));
    for bad in [
        // A length past the end.
        &[0x12, 0x05, b'a'][..],
        // A varint that never ends.
        &[0x08, 0xff, 0xff][..],
        // A varint past 64 bits.
        &[0x08, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01][..],
        // Field number 0.
        &[0x00, 0x01][..],
        // A group (wire type 3).
        &[0x1b][..],
        // Field 1 as a varint, not a message.
        &[0x08, 0x01][..],
        // 1.4 as a varint.
        &[0x0a, 0x02, 0x20, 0x01][..],
        // 1.4.2 as a length-delimited field.
        &[0x0a, 0x04, 0x22, 0x02, 0x12, 0x00][..],
        // The fixture's malformed row.
        &[0xff, 0xff, 0xff, 0xff][..],
        // 1.4.2 twice in one message.
        &[0x0a, 0x06, 0x22, 0x04, 0x10, 0x07, 0x10, 0x08][..],
        // 1.4 twice, each with a 1.4.2.
        &[0x0a, 0x08, 0x22, 0x02, 0x10, 0x07, 0x22, 0x02, 0x10, 0x08][..],
        // 1.4.5 (cache reads) twice in one message.
        &[0x0a, 0x06, 0x22, 0x04, 0x28, 0x07, 0x28, 0x08][..],
    ] {
        assert_eq!(decode(bad), Err(Malformed), "{bad:?}");
    }
    // The same counts once each decode: above, only the repetition was malformed.
    assert_eq!(
        decode(&[0x0a, 0x04, 0x22, 0x02, 0x10, 0x07]).map(|row| row.usage.input),
        Ok(Some(7))
    );
    // retry_infos (1.17) is skipped whole: two entries, each with its own usage, decode to nothing.
    assert_eq!(
        decode(&[
            0x0a, 0x0b, 0x8a, 0x01, 0x08, 0x12, 0x02, 0x18, 0x01, 0x12, 0x02, 0x18, 0x01,
        ]),
        Ok(Row::default())
    );
    // So does a 1.17 that is not even a message.
    assert_eq!(decode(&[0x0a, 0x03, 0x88, 0x01, 0x05]), Ok(Row::default()));
}

#[test]
fn output_is_checked_against_thinking_plus_response_only_when_both_are_there() {
    let dir = TempDir::new();
    for (n, (fields, wanted)) in [
        (
            json!({ "1.4.2": 5, "1.4.3": 6, "1.4.9": 4, "1.4.10": 2 }),
            Usage::Known(vec![record(0, 5, 6)]),
        ),
        (
            json!({ "1.4.2": 5, "1.4.3": 6, "1.4.9": 4, "1.4.10": 3 }),
            Usage::unknown("row 0's output count is not its thinking plus response counts"),
        ),
        (
            json!({ "1.4.2": 5, "1.4.3": 6, "1.4.9": 9 }),
            Usage::Known(vec![record(0, 5, 6)]),
        ),
        (
            json!({ "1.4.2": 5, "1.4.3": 6, "1.4.10": 9 }),
            Usage::Known(vec![record(0, 5, 6)]),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let path = dir.join(format!("{n}.db"));
        conversation(&path, &[(0, row_bytes(fields.as_object().expect("fields")))]);
        assert_eq!(read(&path, Some(-1)), wanted, "{fields}");
    }
}

#[test]
fn files_that_cannot_be_read_as_agys_make_usage_unknown() {
    let dir = TempDir::new();
    let unknown = |path: &Path| read(path, Some(-1));
    assert_eq!(
        unknown(&dir.join("missing.db")),
        Usage::unknown("the conversation file could not be opened")
    );

    let empty = dir.join("empty.db");
    std::fs::write(&empty, b"").expect("empty");
    assert_eq!(
        unknown(&empty),
        Usage::unknown("the conversation file has no gen_metadata table")
    );

    let other = dir.join("other.db");
    Connection::open(&other)
        .expect("open")
        .execute_batch("CREATE TABLE gen_metadata (idx INTEGER, data BLOB)")
        .expect("table");
    assert_eq!(
        unknown(&other),
        Usage::unknown("gen_metadata's columns are not the known ones")
    );

    let text = dir.join("text.db");
    std::fs::write(&text, b"not a database at all, just text").expect("text");
    assert!(matches!(unknown(&text), Usage::Unknown(_)));

    let garbled = dir.join("garbled.db");
    conversation(&garbled, &[(0, usage_row(1, 2)), (1, vec![0xff, 0xff])]);
    assert_eq!(unknown(&garbled), Usage::unknown("row 1 could not be decoded"));

    let repeated = dir.join("repeated.db");
    conversation(&repeated, &[(0, usage_row(1, 2)), (0, usage_row(3, 4))]);
    assert_eq!(
        unknown(&repeated),
        Usage::unknown("the conversation's rows are not in increasing idx order")
    );
    // Written out of order: caught even when an index on idx would hand the rows back sorted.
    let backwards = dir.join("backwards.db");
    conversation(&backwards, &[(1, usage_row(1, 2)), (0, usage_row(3, 4))]);
    Connection::open(&backwards)
        .expect("open")
        .execute_batch("CREATE INDEX by_idx ON gen_metadata (idx)")
        .expect("index");
    assert_eq!(
        unknown(&backwards),
        Usage::unknown("the conversation's rows are not in increasing idx order")
    );

    let no_idx = dir.join("no-idx.db");
    conversation(&no_idx, &[(0, usage_row(1, 2))]);
    Connection::open(&no_idx)
        .expect("open")
        .execute(
            "INSERT INTO gen_metadata (idx, data, size) VALUES (NULL, ?1, 1)",
            [usage_row(3, 4)],
        )
        .expect("row");
    assert_eq!(
        unknown(&no_idx),
        Usage::unknown("the conversation file could not be read")
    );

    let not_a_blob = dir.join("not-a-blob.db");
    conversation(&not_a_blob, &[]);
    Connection::open(&not_a_blob)
        .expect("open")
        .execute_batch("INSERT INTO gen_metadata (idx, data, size) VALUES (0, 'text', 4)")
        .expect("row");
    assert_eq!(unknown(&not_a_blob), Usage::unknown("row 0 could not be decoded"));
}

#[test]
fn busy_file_makes_usage_unknown_after_the_busy_timeout() {
    let dir = TempDir::new();
    let path = dir.join("busy.db");
    conversation(&path, &[(0, usage_row(1, 2))]);
    let writer = Connection::open(&path).expect("open");
    writer.execute_batch("BEGIN EXCLUSIVE").expect("lock");
    let started = Instant::now();
    assert_eq!(
        read(&path, Some(-1)),
        Usage::unknown("the conversation file could not be read")
    );
    assert!(started.elapsed() >= BUSY_TIMEOUT, "{:?}", started.elapsed());
    writer.execute_batch("ROLLBACK").expect("unlock");
    assert_eq!(read(&path, Some(-1)), Usage::Known(vec![record(0, 1, 2)]));
}

#[test]
fn baseline_is_minus_one_for_a_file_the_run_created_and_the_highest_idx_for_one_it_resumed() {
    let temp = TempDir::new();
    let dir = temp.join("conversations");
    let ids = [
        "11111111-1111-4111-8111-111111111111",
        "22222222-2222-4222-8222-222222222222",
        "33333333-3333-4333-8333-333333333333",
        "44444444-4444-4444-8444-444444444444",
    ];
    // No folder yet: whatever the run writes is new.
    let first = Before::take(Some(dir.clone()), None, false);
    assert_eq!(first.baseline(ids[0]), Some(-1));

    std::fs::create_dir_all(&dir).expect("dir");
    // Written oldest first, each with its index + 1 rows; the times step so the order is clear.
    for (n, id) in ids.iter().enumerate() {
        let rows: Vec<(i64, Vec<u8>)> = (0..=n as i64).map(|idx| (idx, usage_row(1, 2))).collect();
        conversation(&file_of(&dir, id), &rows);
        let at = std::time::SystemTime::now() - Duration::from_secs(100 - n as u64);
        std::fs::File::options()
            .write(true)
            .open(file_of(&dir, id))
            .and_then(|file| file.set_modified(at))
            .expect("time");
    }
    let new = Before::take(Some(dir.clone()), None, false);
    assert_eq!(new.baseline("55555555-5555-4555-8555-555555555555"), Some(-1));
    // A file there before a new run: not created by it, and its rows before the run were not read.
    assert_eq!(new.baseline(ids[3]), None);

    let named = Before::take(Some(dir.clone()), Some(ids[1]), false);
    assert_eq!(named.baseline(ids[1]), Some(1));
    assert_eq!(named.baseline(ids[2]), None);

    // `--continue`: the three changed last, never the oldest.
    let continued = Before::take(Some(dir.clone()), None, true);
    assert_eq!(continued.baseline(ids[0]), None);
    assert_eq!(continued.baseline(ids[1]), Some(1));
    assert_eq!(continued.baseline(ids[2]), Some(2));
    assert_eq!(continued.baseline(ids[3]), Some(3));

    // A name there before the run counts as there, even when it is not a file: never taken for one the run made.
    let odd = "66666666-6666-4666-8666-666666666666";
    std::fs::create_dir_all(file_of(&dir, odd)).expect("dir");
    assert_eq!(Before::take(Some(dir.clone()), None, false).baseline(odd), None);

    // No profile folder: nothing is known.
    assert_eq!(Before::take(None, None, false).baseline(ids[0]), None);
}
