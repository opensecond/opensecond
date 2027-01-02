# Desktop startup and first chat checks

## Windows reports that the local server exited before it was ready

The desktop launcher used to leave the colon after a drive letter unescaped.
That produced a different SQLite URL from the one the Rust server builds for the
same file. The launcher now encodes the colon as `%3A` and passes the same URL to
both the server and the pairing command. The database stays in its original folder.

1. Start the desktop app on Windows with a standard drive-letter path. Repeat with a folder containing spaces and accented characters.
2. Check that the local server reaches ready and that pairing succeeds.
3. Restart the app. Check that the same conversations are present. Do not delete the database to troubleshoot startup.

## A chat looks connected but fails to answer

The model picker chooses an AI provider. **Runs on** chooses the computer that
executes the request. Main stays on the server until you explicitly choose a
paired computer. It ignores project and space defaults. Background events,
configured agent rooms and family rooms retain their existing routing rules.

1. Pair a computer and check its sign-in under **Settings → Models**.
2. Open Main and choose Codex. Under **Runs on**, select the paired computer and a working folder intended for Main. The computer receives chat context when answering.
3. Reopen the picker to verify the selection persisted. If the computer is offline, messages should wait for it.
4. Send a short greeting. If Codex rejects the model, check the model list in Codex with the same account. When adding the provider, enter an available model ID first under **Models**. A successful sign-in does not guarantee access to every suggested model.
5. To test an error, simulate a rejected device change in a movable room. The user should see the error and the last saved device.

## Keep provider tools separate from OpenSecond connections

A Codex sign-in alone is enough for chat. Connect mail separately in OpenSecond
with the provider's own authorization flow or your own client credentials.
Codex sessions launched by this runner disable ChatGPT apps, plugins and MCP
servers from the account and working folder. This applies to resumed sessions
too. The room's OpenSecond MCP endpoint uses the session's scoped token.
An Outlook account linked in both places therefore has one route through
OpenSecond. No mailbox discovery or email address matching is needed.

Restart the runner after updating it to close any old provider processes.
Existing conversation history can contain material retrieved before the update.
The change leaves that history and the standalone Codex configuration intact.
It does not sandbox arbitrary shell commands or third-party agent services.

For a regression check, configure a dummy mail MCP server in a test Codex home.
Check that a new and resumed OpenSecond chat cannot call it. Confirm that the
standalone CLI still lists it and that the room's own tools remain available.

## Google rejects a custom OAuth client

The server uses different return addresses for its built-in Google credentials
and for a client supplied through **Use your own OAuth client**.

1. Open the connection dialog and expand the custom client fields.
2. Register the Home's public base URL followed by `/api/connections/oauth/callback` in the provider's authorized redirect URIs. For a local Home at `http://127.0.0.1:18990`, the full address is `http://127.0.0.1:18990/api/connections/oauth/callback`.
3. Keep the built-in Google client's existing redirect if that flow is also used. It defaults to `/gmail/callback` and can be configured separately.
4. Start a new sign-in and compare the requested redirect with the registered one, including the port and any trailing slash. Keep secrets and sign-in links out of issue reports.

## Gmail sign-in succeeds but sync fails

If Google reports a 403 saying the Gmail API is disabled, open the OAuth
client's project in [Google Cloud](https://console.cloud.google.com/apis/library/gmail.googleapis.com).
Verify the project number in the error, enable the Gmail API, and let the
existing connection retry. Check for a successful sync before starting a new
authorization.

An interrupted sign-in can leave a setup entry with no Google authorization.
The mail poller only checks connected entries. If Google rejects a refresh
for an account that was previously connected, sign in again from that entry
in Connections.

## Microsoft sign-in for Outlook

In **Settings → Email accounts → Add Outlook**, a new connection asks Microsoft for the signed-in user's
profile and basic mail properties. Full message and attachment access, sending, calendar read or edit,
and renewal after expiry are separate choices. Without renewal, a valid token can still be used until
expiry. Signing in again keeps the existing scopes. To retire older grants, revoke the old consent
with Microsoft and reconnect with the desired choices.

### Configure once for a desktop release

The publisher registers a Microsoft application supporting the intended account types. For a local
Home use a public mobile/desktop client, delegated Microsoft Graph permissions and the exact loopback
callback, normally `http://127.0.0.1:18990/api/connections/oauth/callback`. See Microsoft's
[loopback registration guidance](https://learn.microsoft.com/en-us/entra/identity-platform/reply-url#localhost-exceptions).
The broker uses authorization code with PKCE. Never distribute a client secret with the app.

Set `OPENSECOND_MICROSOFT_CLIENT_ID` when building the server to include a public client ID.
The server also accepts this variable at launch to override the compiled ID for loopback Homes.
Leave both unset for builds without a publisher registration. A Home operator can instead configure
`microsoft-client-id` in the server secrets directory and, for a confidential server client only,
`microsoft-client-secret`. Home-specific files take precedence over the public desktop default.
A remote Home must supply its own registered client and callback.

**Use your own OAuth client** overrides those defaults for a new connection. A public desktop
client only needs its ID. Switching a default registration does not transfer existing Microsoft
grants. If no applicable client is configured, sign-in stops before a browser opens.

## Automated checks

After installing dependencies as described in [CONTRIBUTING.md](../CONTRIBUTING.md), run these commands from the repository root.

```sh
pnpm --filter @opensecond/desktop exec vitest run electron/sidecarAndIpc.test.ts src/features/providers/modelPicker.test.tsx src/features/providers/wave3Compute.test.tsx src/features/connections/ConnectionsPage.test.tsx
pnpm --filter @opensecond/desktop run typecheck
cargo test --locked -p opensecond-server --lib gmail_polling
```
