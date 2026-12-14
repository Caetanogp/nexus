//! The parse of a macOS `KERN_PROCARGS2` answer. Plain code, so its tests run on every platform.

/// The environment part of a `KERN_PROCARGS2` answer, as `NAME=value` entries each ended by a NUL. The answer is
/// `argc` (a native-endian int), the executable's path, NUL padding, `argc` arguments, then the environment, which
/// ends at an empty entry or at the end of the answer. Empty for an answer too short to hold `argc`.
pub(crate) fn env_block(answer: &[u8]) -> Vec<u8> {
    let Some((argc, rest)) = answer.split_first_chunk::<4>() else {
        return Vec::new();
    };
    let argc = usize::try_from(i32::from_ne_bytes(*argc)).unwrap_or(0);
    // The executable's path, then the padding after it.
    let Some(path_end) = rest.iter().position(|byte| *byte == 0) else {
        return Vec::new();
    };
    let mut at = path_end;
    while rest.get(at) == Some(&0) {
        at += 1;
    }
    let mut entries = rest[at..].split(|byte| *byte == 0);
    for _ in 0..argc {
        if entries.next().is_none() {
            return Vec::new();
        }
    }
    let mut block = Vec::new();
    for entry in entries.take_while(|entry| !entry.is_empty()) {
        block.extend_from_slice(entry);
        block.push(0);
    }
    block
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(path: &str, args: &[&str], env: &[&str]) -> Vec<u8> {
        let mut out = i32::try_from(args.len()).unwrap_or(0).to_ne_bytes().to_vec();
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&[0, 0, 0]);
        for part in args.iter().chain(env) {
            out.extend_from_slice(part.as_bytes());
            out.push(0);
        }
        out.extend_from_slice(&[0, 0]);
        out
    }

    #[test]
    fn reads_the_environment_after_the_arguments() {
        let raw = answer(
            "/usr/bin/node",
            &["node", "server.js", "A=not-env"],
            &["NEXUS_RUN=a.1", "HOME=/h"],
        );
        assert_eq!(env_block(&raw), b"NEXUS_RUN=a.1\0HOME=/h\0".to_vec());
        assert_eq!(crate::environ::value_of(&env_block(&raw), "A"), None);
    }

    #[test]
    fn a_short_or_cut_answer_has_no_environment() {
        assert!(env_block(b"").is_empty());
        assert!(env_block(&[1, 0, 0]).is_empty());
        assert!(env_block(&answer("/bin/sh", &[], &[])).is_empty());
        let mut cut = 5i32.to_ne_bytes().to_vec();
        cut.extend_from_slice(b"/bin/sh\0sh\0");
        assert!(env_block(&cut).is_empty());
    }
}
