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
executes the request. Changing the provider alone cannot move a server-only chat
to a paired computer. Previously the picker discarded errors when the server
refused a change, so the old selection appeared to come back without explanation.

1. Pair a computer and check its sign-in under **Settings → Models**.
2. Open Main and inspect **Runs on**. When the server reports that this room cannot move, the picker should disable device selection and explain why.
3. Create a private channel in the personal space. Choose the signed-in provider and select the paired computer under **Runs on**. Reopen the picker to verify the selection persisted.
4. Send a short greeting. If Codex rejects the model, check the model list in Codex with the same account. When adding the provider, enter an available model ID first under **Models**. A successful sign-in does not guarantee access to every suggested model.
5. To test an error, simulate a rejected device change in a movable room. The user should see the error and the last saved device.

This change preserves the server's room restrictions. A separate improvement
would be to query the signed-in Codex account for supported models before
suggesting a default. A second improvement would be to check for the required
server executable before starting a server-only chat and offer a channel when
only a paired runner is available.

## Google rejects a custom OAuth client

The server uses different return addresses for its built-in Google credentials
and for a client supplied through **Use your own OAuth client**.

1. Open the connection dialog and expand the custom client fields.
2. Register the Home's public base URL followed by `/api/connections/oauth/callback` in the provider's authorized redirect URIs. For a local Home at `http://127.0.0.1:18990`, the full address is `http://127.0.0.1:18990/api/connections/oauth/callback`.
3. Keep the built-in Google client's existing redirect if that flow is also used. It defaults to `/gmail/callback` and can be configured separately.
4. Start a new sign-in and compare the requested redirect with the registered one, including the port and any trailing slash. Keep secrets and sign-in links out of issue reports.

## Automated checks

After installing dependencies as described in [CONTRIBUTING.md](../CONTRIBUTING.md), run these commands from the repository root.

```sh
pnpm --filter @opensecond/desktop exec vitest run electron/sidecarAndIpc.test.ts src/features/providers/modelPicker.test.tsx src/features/providers/wave3Compute.test.tsx src/features/connections/ConnectionsPage.test.tsx
pnpm --filter @opensecond/desktop run typecheck
```
