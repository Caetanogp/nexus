"""A sandbox's profile: its folders, and what it takes from the person's own app.

A sandbox runs the desktop app with its own XDG folders, so it shares no store, lock, socket or settings file with the
person's Nexus. HOME stays the person's: agents find their logins and the repositories where they are. From the
person's app a sandbox takes, by copy or by link, never by writing to it:

- the Nexus sign-in: the vault entry for the Gateway (`vault.json`, Linux keeps it as a 0600 JSON map);
- the plan accounts: each Claude or Codex account becomes a `.link` to the person's folder, so no login is copied;
- the account choices and this build's look (`settings.json` keys);
- the `nexus` CLI's config, so the CLI in the sandbox is signed in too.

It also pre-approves outside access for the `nexus CLI` client and for `nexus CLI in a session`, the client the CLI
names inside a session: a grant each with a token hash in the sandbox's data folder, and the tokens in the sandbox's
CLI folder. No consent prompt appears, and the person's CLI token is never touched.
"""

import hashlib
import json
import os
import re
import secrets
import shutil
import sqlite3
import time
import uuid

APP_ID = "xyz.nexus.desktop"
OWN_ID = "nexus-desktop-gpui"
DEFAULT_GATEWAY = "https://api.nexus.inc"
CLI_CLIENT = "nexus CLI"
# The client name the CLI asks with when it runs inside a session (`client_name` in apps/cli/src/sessions.rs).
SESSION_CLI_CLIENT = "nexus CLI in a session"
# The shared settings keys a sandbox copies: which plan account each agent uses, and the organization's accounts.
ACCOUNT_KEYS = ("chosenAccounts", "claudeAccount", "rotateAccounts", "rotateCodexAccounts", "orgAccounts")
NAME = re.compile(r"^[a-z0-9][a-z0-9-]{0,39}$")


class Fail(Exception):
    """A refusal the command line prints as is."""


def root():
    """Where sandboxes live: `$NEXUS_SANDBOX_HOME`, else `~/.local/share/nexus-sandboxes`."""
    return os.environ.get("NEXUS_SANDBOX_HOME") or os.path.expanduser("~/.local/share/nexus-sandboxes")


def check_name(name):
    if not NAME.match(name or ""):
        raise Fail(f"{name!r} is not a sandbox name: 1 to 40 of a-z, 0-9 and -, starting with a letter or digit.")
    return name


class Source:
    """The person's own app: where the sandbox copies from. Read only."""

    def __init__(self, home=None, env=None):
        env = os.environ if env is None else env
        home = home or os.path.expanduser("~")
        self.config = env.get("XDG_CONFIG_HOME") or os.path.join(home, ".config")
        self.data = env.get("XDG_DATA_HOME") or os.path.join(home, ".local", "share")
        self.cli_config = env.get("NEXUS_CONFIG") or os.path.join(home, ".nexus", "factory", "config.json")

    def vault(self):
        return os.path.join(self.config, APP_ID, "vault.json")

    def shared_settings(self):
        return os.path.join(self.config, APP_ID, "settings.json")

    def own_settings(self):
        return os.path.join(self.config, OWN_ID, "settings.json")

    def accounts(self):
        return os.path.join(self.data, APP_ID, "accounts")

    def own_data(self, name):
        return os.path.join(self.data, OWN_ID, name)


class Profile:
    """One sandbox's folders under `<root>/<name>`."""

    def __init__(self, name, base=None):
        self.name = check_name(name)
        self.dir = os.path.join(base or root(), name)

    def path(self, *parts):
        return os.path.join(self.dir, *parts)

    @property
    def xdg(self):
        return {
            "XDG_DATA_HOME": self.path("data"),
            "XDG_CONFIG_HOME": self.path("config"),
            "XDG_CACHE_HOME": self.path("cache"),
            "XDG_STATE_HOME": self.path("state"),
            "XDG_RUNTIME_DIR": self.path("run"),
        }

    def socket(self):
        """The app's outside-access socket in this sandbox."""
        return self.path("run", APP_ID, "sessions.sock")

    def cli_config(self):
        return self.path("cli", "config.json")

    def log(self):
        return self.path("logs", "session.log")

    def meta(self):
        return read_json(self.path("meta.json")) or {}

    def save_meta(self, meta):
        write_json(self.path("meta.json"), meta)

    def exists(self):
        return os.path.isdir(self.dir)

    def make(self):
        for folder in ("data", "config", "cache", "state", "cli", "logs", "shots"):
            os.makedirs(self.path(folder), exist_ok=True)
        for private in ("run", "cli", os.path.join("config", APP_ID)):
            os.makedirs(self.path(private), exist_ok=True)
            os.chmod(self.path(private), 0o700)

    def cli_env(self):
        """What points the `nexus` CLI at this sandbox: its own config and the sandbox app's socket."""
        return {"NEXUS_CONFIG": self.cli_config(), "NEXUS_DESKTOP_SOCKET": self.socket(), "NEXUS_SANDBOX": self.name}


def read_json(path):
    try:
        with open(path, encoding="utf-8") as file:
            return json.load(file)
    except (OSError, ValueError):
        return None


def write_json(path, value, private=False):
    """Writes through a temporary file and a rename; `private` makes it 0600 from the start."""
    os.makedirs(os.path.dirname(path), exist_ok=True)
    temporary = f"{path}.{os.getpid()}.tmp"
    descriptor = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600 if private else 0o644)
    with os.fdopen(descriptor, "w", encoding="utf-8") as file:
        json.dump(value, file, indent=2)
    os.replace(temporary, path)


def gateway(source):
    """The Gateway the person's app signs in to: this build's `gatewayUrl`, else Nexus's own."""
    own = read_json(source.own_settings()) or {}
    return (os.environ.get("NEXUS_URL") or own.get("gatewayUrl") or DEFAULT_GATEWAY).rstrip("/")


def import_sign_in(profile, source):
    """Copies the vault entry for the person's Gateway. False when the person is not signed in."""
    url = gateway(source)
    vault = read_json(source.vault()) or {}
    token = vault.get(url)
    if not token:
        return False
    write_json(profile.path("config", APP_ID, "vault.json"), {url: token}, private=True)
    return True


def import_accounts(profile, source):
    """Links each of the person's plan accounts into the sandbox, keeping its id. Answers the ids linked."""
    linked = []
    accounts = source.accounts()
    if not os.path.isdir(accounts):
        return linked
    for agent in sorted(os.listdir(accounts)):
        folder = os.path.join(accounts, agent)
        if not os.path.isdir(folder):
            continue
        target = profile.path("data", APP_ID, "accounts", agent)
        os.makedirs(target, exist_ok=True)
        for entry in sorted(os.listdir(folder)):
            here = os.path.join(folder, entry)
            if entry.endswith(".link") and os.path.isfile(here):
                with open(here, encoding="utf-8") as file:
                    points_to = file.read().strip()
                account = entry[: -len(".link")]
            elif os.path.isdir(here) and entry.startswith("a_"):
                points_to, account = here, entry
            else:
                continue
            with open(os.path.join(target, f"{account}.link"), "w", encoding="utf-8") as file:
                file.write(points_to)
            linked.append(f"{agent}/{account}")
    return linked


# This build's own files a sandbox copies once: its settings (look, Gateway) and where projects run (this computer or
# Cloud), so the sandbox opens as the person's app does.
OWN_FILES = (("config", "settings.json"), ("data", "projects-mode.json"))


def import_settings(profile, source):
    """The account choices into the shared settings, outside access on, and this build's own files as they are."""
    person = read_json(source.shared_settings()) or {}
    shared_path = profile.path("config", APP_ID, "settings.json")
    shared = read_json(shared_path) or {}
    for key in ACCOUNT_KEYS:
        if key in person:
            shared[key] = person[key]
    shared["outsideAccess"] = True
    write_json(shared_path, shared)
    for kind, name in OWN_FILES:
        mine = source.own_settings() if kind == "config" else source.own_data(name)
        here = profile.path(kind, OWN_ID, name)
        if not os.path.exists(here) and os.path.exists(mine):
            os.makedirs(os.path.dirname(here), exist_ok=True)
            shutil.copyfile(mine, here)


def import_cli(profile, source):
    """The CLI's own config (its Gateway sign-in), so `nexus` in the sandbox works without a login."""
    if os.path.exists(source.cli_config) and not os.path.exists(profile.cli_config()):
        config = read_json(source.cli_config)
        if config is not None:
            write_json(profile.cli_config(), config, private=True)


def grant_cli(profile, now=None):
    """Pre-approves outside access with act scope for the `nexus CLI` client, and for the client the CLI names when it
    runs in a session, so a session's agent can run `nexus sessions` in the sandbox. Keeps a grant already made.
    Answers the `nexus CLI` token. Sandbox only: the person's app still asks the person for each client."""
    tokens_path = profile.path("cli", "desktop-access.json")
    grants_path = profile.path("data", APP_ID, "outside-access.json")
    tokens = dict((read_json(tokens_path) or {}).get("tokens") or {})
    grants = (read_json(grants_path) or {}).get("grants") or []
    for client in (CLI_CLIENT, SESSION_CLI_CLIENT):
        token = tokens.get(client)
        digest = hashlib.sha256(token.encode()).hexdigest() if token else None
        if token and any(grant.get("tokenHash") == digest for grant in grants):
            continue
        token = "nxo_" + secrets.token_urlsafe(32)
        grants = [grant for grant in grants if grant.get("client") != client]
        grants.append({
            "id": uuid.uuid4().hex,
            "client": client,
            "scope": "act",
            "tokenHash": hashlib.sha256(token.encode()).hexdigest(),
            "createdAt": int(now if now is not None else time.time()),
        })
        tokens[client] = token
    write_json(grants_path, {"grants": grants}, private=True)
    write_json(tokens_path, {"tokens": tokens}, private=True)
    return tokens[CLI_CLIENT]


def prepare(profile, source, sign_in=True):
    """Makes the folders and imports what the sandbox takes from the person's app. Answers a summary."""
    profile.make()
    summary = {"signedIn": False, "accounts": []}
    if sign_in:
        summary["signedIn"] = import_sign_in(profile, source)
        summary["accounts"] = import_accounts(profile, source)
        import_cli(profile, source)
    import_settings(profile, source)
    grant_cli(profile)
    return summary


ENV_KEY = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")


def parse_env(pairs):
    """`KEY=VALUE` texts from `up --env` as a map. A later pair for the same key wins."""
    env = {}
    for pair in pairs:
        key, sep, value = pair.partition("=")
        if not sep or not ENV_KEY.match(key):
            raise Fail(f"--env {pair}: give KEY=VALUE, such as NEXUS_OPEN_PAGE=code/new.")
        env[key] = value
    return env


def saved_token(profile):
    return ((read_json(profile.path("cli", "desktop-access.json")) or {}).get("tokens") or {}).get(CLI_CLIENT)


def trust_project(profile, project_id, now=None):
    """Trusts a project in the sandbox's store, as the person's "Trust project" does. Sessions need it to message
    each other or start subsessions there. The app reads trust from the store on each check, so it applies at once."""
    store = profile.path("data", APP_ID, "workbench.sqlite3")
    if not os.path.exists(store):
        raise Fail(f"no store at {store}: the app has not started in this sandbox.")
    stamp = int((now or time.time()) * 1000)
    with sqlite3.connect(store, timeout=10) as db:
        db.execute("create table if not exists project_claude_trust (project_id text primary key, "
                   "trusted integer not null, answered_at integer not null)")
        db.execute("insert into project_claude_trust (project_id, trusted, answered_at) values (?, 1, ?) "
                   "on conflict (project_id) do update set trusted = 1, answered_at = excluded.answered_at",
                   (project_id, stamp))


def marks(profile):
    """What the environment of every process the sandbox started holds: its own runtime and data folders."""
    return {f"XDG_RUNTIME_DIR={profile.path('run')}".encode(), f"XDG_DATA_HOME={profile.path('data')}".encode()}


def started_by(environ, profile_marks):
    """Whether a process's environment (`/proc/<pid>/environ`) shows the sandbox started it."""
    return any(entry in profile_marks for entry in environ.split(b"\0"))
