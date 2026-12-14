# Shared memory

Shared memory is off by default.
When enabled, local Claude Code, Codex, and Nexus agent sessions can read Shared and repository notes.
A repository note follows the repository across worktrees.
Shared includes notes agents save for every project, and notes you add or import for every project.
With shared memory on, Nexus tells agents to use its `remember`, `recall`, `edit` and `forget` tools by default for memory requests.

Each project shares notes by default.
In a project that shares, `remember` saves for all your projects, and its sessions read shared, personal and this repository's notes.
A project set to "This repository only" saves to its repository and does not read other projects' shared notes.
An agent can pass scope `repository` to keep one note to its repository.
The result of `remember` says where the note went.
A review worktree keeps notes to its repository when shared memory is on for the project.
In Desktop, right-click a project in the Code sidebar to change its memory setting.
Choose "Memory: Off" to turn off shared memory for that project's sessions. You can still see its saved notes in Settings.
In the CLI, set it per repository with `nexus memory sharing`.
A `nexus mcp` server uses the project's memory setting. Outside a Nexus launch, it uses the CLI choice.
Codex MCP servers configured only per project need `NEXUS_MEMORY_SHARING` in `env_vars` or can share notes when the project is Off.
If Nexus cannot read the choice, agents keep notes in the repository.
Use Move to… on the Shared memory page in Settings, or run `nexus memory move`.

The startup index lists repository notes first, then agent notes under Shared, then personal notes under Shared.
Each group starts with the newest notes. Agent notes under Shared have a limit of 40.
It can show fewer than 100 notes when it reaches the byte limit.
The default limit is 16 KiB. Codex CLI batch launchers have a smaller budget.
Each entry gives an ID, a label, a name, and a one-line description.
Call `recall` with an ID to read one note in full.
A text query searches all visible notes, including notes outside the index.
It returns up to 10 full notes, up to 50 more summaries, and the total number of matches.
When an ID belongs to a note the session can't see, the answer says where that note is kept.
Call `recall` before reading native memory or before writing code, docs, or a pull request when a listed note matches.

Claude Code imports memory from its worktree profiles. Codex imports profile instructions and the saved memory handbook.
Choose a repository to import its local Codex notes from `.codex/memory/project`.
Native export writes on request.
In Desktop, choose a repository to exchange only its notes with the selected checkout.
Claude Code uses that checkout's project memory. Codex uses `.codex/memory/project`.
All notes and Shared exchange notes that apply to every project with the agent's global profile.
CLI Codex export writes to global profile instructions. Codex reads that file in every session.

In Desktop, open Settings › This computer › Shared memory.
Select All notes to see every note, or Shared to see notes that apply to every project.
Select a repository to see its notes. Import and export use the selected repository or the Shared notes.
Use Forget all to clear Shared and repository notes on this computer.
The CLI and Desktop use the same switch. CLI commands use the current directory unless you pass `--repo <path>`.

```sh
nexus memory enable
nexus memory import claude
nexus memory import codex
nexus memory list
nexus memory list --all
nexus memory add "A note for all projects"
nexus memory add "A note for this repository" --repo .
nexus memory edit <id> "Updated note"
nexus memory move <id> --to all
nexus memory copy <id> --to ../other-repo
nexus memory sharing repository
nexus memory sharing off
nexus memory forget <id>
nexus memory export markdown --output shared-memory.md
nexus memory export claude
nexus memory disable --export shared-memory.md
```

To turn off shared memory and keep the entries in Nexus, run `nexus memory disable --skip-export`.
