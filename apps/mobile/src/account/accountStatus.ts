import { createContext, useContext } from "react";

/** Account sign-in state visible to screens without importing `@clerk/expo` (stays false in Clerk-off builds). */
export interface AccountAuthState {
  isLoaded: boolean;
  isSignedIn: boolean;
  getToken: () => Promise<string | null>;
}

const noToken = async (): Promise<string | null> => null;

export const AccountAuthContext = createContext<AccountAuthState>({
  isLoaded: true,
  isSignedIn: false,
  getToken: noToken,
});

let registeredTokenGetter: (() => Promise<string | null>) | null = null;
let registeredDirectoryTokenGetter: (() => Promise<string | null>) | null = null;

/** Registers the active account Bearer token getter (used only by ClerkAccountProvider when Clerk is enabled). */
export function registerAccountTokenGetter(getter: (() => Promise<string | null>) | null): void {
  registeredTokenGetter = getter;
}

/** Registers the directory-template Bearer token getter (used only by ClerkAccountProvider when Clerk is enabled). */
export function registerDirectoryTokenGetter(getter: (() => Promise<string | null>) | null): void {
  registeredDirectoryTokenGetter = getter;
}

/** Reads the current account Bearer JWT for stateless Ember Lite requests; null when signed out or Clerk is off. */
export async function getAccountBearerToken(): Promise<string | null> {
  if (!registeredTokenGetter) return null;
  try {
    const token = await registeredTokenGetter();
    return token && token.trim() !== "" ? token : null;
  } catch {
    return null;
  }
}

/** Reads a directory-template Bearer JWT for background regional gateway resolution; null when signed out or Clerk is off. */
export async function getDirectoryBearerToken(): Promise<string | null> {
  if (!registeredDirectoryTokenGetter) return null;
  try {
    const token = await registeredDirectoryTokenGetter();
    return token && token.trim() !== "" ? token : null;
  } catch {
    return null;
  }
}

/** Reads whether the user is signed in to an opensecond.ai account; always signed out in builds without the account. */
export function useAccountAuth(): AccountAuthState {
  return useContext(AccountAuthContext);
}
