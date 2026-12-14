# Gateway API contract

Client developers can read the full public contract at [GET /v1/openapi.json](https://api.nexus.inc/v1/openapi.json).

Stable operations follow the [deprecation policy](DEPRECATION.md).
Beta operations carry `x-internal-stability: beta`.
They can change or go away after a changelog entry and at least 30 days' notice.

## Refresh the MCP contract

`nexus-client` embeds only the operations in [mcp-tools.json](../../crates/nexus-client/contract/mcp-tools.json).
The generated subset includes their referenced components and records the Gateway's API version.

Run these commands from the repository root when the Gateway serves the contract revision you want.

```sh
(
  set -e
  contract_dir=crates/nexus-client/contract
  source=$(mktemp)
  subset=$(mktemp "$contract_dir/mcp-contract.XXXXXX")
  trap 'rm -f "$source" "$subset"' EXIT
  curl -fsSL https://api.nexus.inc/v1/openapi.json -o "$source"
  python3 "$contract_dir/generate-mcp-contract.py" "$source" > "$subset"
  mv "$subset" "$contract_dir/mcp-contract.json"
)
```

## Refresh cloud start refusal codes

Workbench generates its refusal enum from the cloud start contract subset.
Run this command with a full Gateway OpenAPI JSON file.

```sh
python3 crates/nexus-client/contract/generate-mcp-contract.py --cloud-start-refusals path/to/openapi.json \
  > crates/nexus-workbench/contract/cloud-start-refusals.json
```
