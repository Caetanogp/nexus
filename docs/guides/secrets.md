# Sharing secrets with coding agents

Use this guide to share a credential with a coding agent in Nexus Desktop and remove its file later.
Only share a credential if you trust the agent and the computer that runs it.

## Answer a request

Ask the agent to use `request_secret`. Never paste a secret into chat.
Keep Desktop open to answer requests for both local and remote sessions.

For a cloud machine, Desktop sends the value through Nexus Gateway.
For a paired server, connect over SSH to share, list or revoke secrets.
The Gateway relay blocks these actions on paired servers.

1. Check the card that replaces the message box. It shows the agent, the secret name and why the agent needs it.
2. Select **Decline** to refuse the request. Nexus creates no file.
3. To approve instead, paste the value into the masked field and select **Provide**.

The agent waits up to 10 minutes for your answer.
Nexus writes the value to a temporary file on the computer that runs the agent.
The tool returns the file path and a grant ID. The agent can run commands that read the file.

Other processes under the same operating system account may also read the file.
Ask the agent to avoid printing the value. Command output can expose it.

## Check or remove a secret

While a secret is active, select the key icon in the session header to open **Active secrets**.
Check the time left under each name.
Select **Revoke** to remove one file.
When several secrets appear, select **Revoke all** to remove all the listed files.
If removal fails, retry from the same menu.

![Active secrets shows 15 minutes left for STAGING_API_KEY and DATABASE_URL, a Revoke button for each and Revoke all.](../assets/active-secrets.png)

The agent can call `release_secret` with the grant ID when it finishes using the file.
Otherwise, Nexus removes the file 15 minutes after creation or when the run ends, whichever comes first.
Ordinary turns in the same run do not remove the file or reset the timer.
Reconnecting Desktop to the same running service preserves the original timer.
Pressing Esc interrupts the current turn and can leave the file active.
To end the run, select **Stop agent** from the session title menu.
After a restart, the agent must ask again.

Deleting the file cannot erase copies that commands already made or invalidate the credential.
To disable the credential itself, revoke or rotate it with the service that issued it.
