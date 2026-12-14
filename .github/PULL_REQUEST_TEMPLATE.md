## What and why

<!-- What does this change do, and why? Link the issue: Closes #123 -->

## How I tested it

<!-- The commands you ran and the steps you took. For a UI change, add a screenshot or a short video. -->

## Look here first

<!-- The riskiest part of the change, and anything you are unsure about. -->

## Checklist

- [ ] Every commit has a `Signed-off-by` line (`git commit -s`). This certifies the
  [Developer Certificate of Origin](https://developercertificate.org/), version 1.1.
- [ ] `cargo fmt --all -- --check` passes, and I ran the checks in
  [CONTRIBUTING.md](https://github.com/nexus-xyz/nexus/blob/main/CONTRIBUTING.md#tests-and-checks) for the parts I changed.
- [ ] I added or updated tests. A fix has a test that fails without it. If I could not test it, I say why above.
- [ ] I updated the docs if behavior changed.
- [ ] I read the whole diff, including code that a coding agent wrote, and I can explain it.
