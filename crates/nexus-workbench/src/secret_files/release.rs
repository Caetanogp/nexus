//! The authenticated run talks directly to its file owner, including while Desktop is closed.
use super::{GrantId, Grants};
use crate::{app_socket::Grant, app_tools::RELEASE_TOOL_NAME};
use serde_json::{Value, json};

pub const OWNER_TOOLS: &str = "secret_owner";
pub const CAPABILITIES: &str = "nexus/secretCapabilities";

pub fn owner_reply(files: Option<&Grants>, caller: &Grant, message: &Value, changed: impl FnOnce()) -> Value {
    let id = &message["id"];
    if message["method"] == CAPABILITIES {
        return json!({"jsonrpc":"2.0","id":id,"result":{"release":files.is_some()}});
    }
    let result = match files {
        Some(files) if message["method"] == "tools/call" && message["params"]["name"] == RELEASE_TOOL_NAME => {
            release(files, caller, &message["params"]["arguments"], changed)
        }
        _ => Err("This runner cannot release secrets.".into()),
    };
    let (text, failed) = match result {
        Ok(0) => ("No active secret matched in this run. No files were deleted.", false),
        Ok(_) => (
            "Matching secret files for this run were deleted or were already gone.",
            false,
        ),
        Err(ref error) => (error.as_str(), true),
    };
    json!({"jsonrpc":"2.0","id":id,"result":{"isError":failed,"content":[{"type":"text","text":text}]}})
}

fn release(files: &Grants, caller: &Grant, args: &Value, changed: impl FnOnce()) -> Result<usize, String> {
    const INVALID: &str = "Pass exactly one grant_id or all: true.";
    let args = args.as_object().filter(|args| args.len() == 1).ok_or(INVALID)?;
    let id = if args.get("all") == Some(&Value::Bool(true)) {
        None
    } else {
        let raw = args
            .get("grant_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or(INVALID)?;
        Some(GrantId(raw.into()))
    };
    let result = files.release(caller, id.as_ref());
    changed();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_secret_requires_an_explicit_target_and_checks_the_caller() {
        let dir = tempfile::tempdir().expect("folder");
        let files = Grants::default();
        let caller = Grant {
            thread: "a".into(),
            scope: "org".into(),
            sign_in: "person".into(),
            run: "run".into(),
        };
        let other = Grant {
            thread: "b".into(),
            ..caller.clone()
        };
        let issue = |owner: &Grant| {
            files
                .issue(dir.path(), owner, "key", "fixture", false)
                .expect("delivery")
        };
        let first = issue(&caller);
        let second = issue(&caller);
        let foreign = issue(&other);
        let call = |args: Value| {
            owner_reply(
                Some(&files),
                &caller,
                &json!({"id":5,"method":"tools/call","params":{"name":"release_secret","arguments":args}}),
                || {},
            )
        };
        for args in [
            Value::Null,
            json!({}),
            json!({"all":false}),
            json!({"all":"true"}),
            json!({"grant_id":""}),
            json!({"grant_id":first.id,"all":true}),
            json!({"all":true,"thread":"b"}),
        ] {
            assert_eq!(call(args)["result"]["isError"], true);
            assert!(first.path.exists() && second.path.exists());
        }
        let previous = issue(&Grant {
            run: "previous".into(),
            ..caller.clone()
        });
        let failed = issue(&caller);
        std::fs::remove_file(&failed.path).expect("remove fixture");
        std::fs::create_dir(&failed.path).expect("block removal");
        assert_eq!(call(json!({"grant_id":failed.id}))["result"]["isError"], true);
        std::fs::remove_dir(&failed.path).expect("unblock");
        std::fs::write(&failed.path, "fixture").expect("restore");
        assert_eq!(call(json!({"grant_id":failed.id}))["result"]["isError"], false);
        assert!(!failed.path.exists());
        let id = json!({"grant_id":format!(" {} ",first.id.0)});
        let released = call(id.clone());
        assert_eq!(released["result"]["isError"], false);
        assert!(!first.path.exists());
        let repeated = call(id);
        assert_eq!(repeated["result"]["isError"], false);
        assert_ne!(repeated["result"]["content"], released["result"]["content"]);
        assert!(second.path.exists());
        for id in [&foreign.id, &GrantId("unknown".into())] {
            let unmatched = call(json!({"grant_id":id}));
            assert_eq!(unmatched["result"], repeated["result"]);
            assert!(second.path.exists());
        }
        assert!(foreign.path.exists());
        assert!(previous.path.exists());
        for _ in 0..2 {
            assert_eq!(call(json!({"all":true}))["result"]["isError"], false);
            assert!(!second.path.exists());
            assert!(foreign.path.exists());
            assert!(previous.path.exists());
        }
    }
}
