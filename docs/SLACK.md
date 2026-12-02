# Approvals in Slack

When a task asks to run a command that needs an OK, Sidefleet can post it to a Slack channel with
**Approve** and **Deny** buttons. Pressing one decides it, just like pressing it on the page.

There's no shared Sidefleet app to install. You make a small Slack app in your own workspace from
the manifest below, and paste two values from it into Sidefleet.

## Set it up

1. In Sidefleet, open **Chat apps**, pick **Slack** and press **Connect Slack**.
2. Open [Slack's app page](https://api.slack.com/apps?new_app=1), choose **From an app manifest**,
   pick your workspace and paste the manifest. The Chat apps page shows it with your control
   plane's address already filled in.
3. Install the app to your workspace and pick the channel approval requests should go to.
4. Copy the **Webhook URL** (under **Incoming Webhooks**) and the **Signing secret** (under
   **Basic Information**, **App Credentials**), and paste both into Sidefleet.
5. Press **Save and send a test**. A message saying Sidefleet is connected shows up in the
   channel.

The manifest, with `https://app.sidefleet.xyz` replaced by your control plane's address:

```yaml
display_information:
  name: Sidefleet
  description: Approve or deny the commands your coding agents ask to run.
features:
  bot_user:
    display_name: Sidefleet
    always_online: false
oauth_config:
  scopes:
    bot:
      - incoming-webhook
settings:
  incoming_webhooks:
    incoming_webhooks_enabled: true
  interactivity:
    is_enabled: true
    request_url: "https://app.sidefleet.xyz/v1/slack/actions"
  org_deploy_enabled: false
  socket_mode_enabled: false
  token_rotation_enabled: false
```

It turns on incoming webhooks (how Sidefleet posts to the channel) and interactivity (how Slack
sends a button press back to `/v1/slack/actions`), and asks for one bot scope, `incoming-webhook`.

Slack has to reach that address from the internet to deliver button presses. The hosted control
plane is reachable. A self-hosted one behind Tailscale or a home router isn't, unless you give it a
public address (Tailscale Funnel, Cloudflare Tunnel).

## Who can approve

**Anyone in the channel can approve or deny as you.** A press counts exactly as if you had pressed
it on the page through this connection: the same org, the same rights, the same checks.

- An "Ask me" request can be decided by the person whose task it is, so it works if that's you.
- A request a policy holds can be decided by org owners and the agent's owner. If you're neither,
  pressing the button says so and the request keeps waiting.

Use a channel only approvers are in. Sidefleet can't tell Slack users apart yet. The Slack message
names who pressed, and the audit log records the decision as yours, made with an API key (the
connection).

The connection gets "Run tasks and approve commands" access, since approving needs it. Its key is
never shown and Slack never uses it: the connection only posts to Slack and takes signed presses.
Turning it off, or disconnecting it, makes the buttons already in the channel stop working.

## What is and isn't sent

Sent to the channel:

- A request to run a command: the task's title, the repo, the whole command (every line), how
  long it waits, and Approve, Deny and Open task. A command too long to show (over 2,500
  characters) has no Approve button: approve it on the page. For a tool whose input is more than
  a command, such as a file write, the message shows the file and says the rest isn't shown.
- When a request is decided somewhere else, one line saying who decided it and where
  (`Approved by dana on the page: psql ...`). When it's decided in Slack, the message with the
  buttons is replaced with who pressed which.
- The test message.

Not sent: finished, failed or signed-out tasks, pull requests, the agent's replies, and changed
files. Those updates are written for an assistant to act on, so Slack doesn't get them.

## How a press is checked

Slack signs every press with the app's signing secret. Sidefleet takes a press only when:

- the button names a live Slack connection whose user is still in its org, and carries the tag
  Sidefleet put on it, made with a key only the server has (so ids seen elsewhere can't be turned
  into a button),
- `X-Slack-Signature` matches the HMAC-SHA256 of `v0:<timestamp>:<body>` under that connection's
  signing secret, compared in constant time,
- and `X-Slack-Request-Timestamp` is within 5 minutes of now.

Anything else gets the same bare `401`. The signing secret is stored as given, like the other
connections' secrets, and is never shown again. To change it, paste a new one.
