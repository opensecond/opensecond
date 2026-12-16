import { useSignIn, useSignUp, useSSO } from "@clerk/expo";
import * as WebBrowser from "expo-web-browser";
import { useEffect, useRef, useState } from "react";
import { Platform, StyleSheet, View } from "react-native";
import { accountConfig } from "@/config/account";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { Button, Card, Icon, Section, Segmented, Text, TextField } from "@/ui";
import {
  codeSentMessage,
  isPlausibleEmail,
  resendEmailCode,
  signInWithPasskey,
  startEmailCode,
  verifyEmailCode,
  type AuthMode,
  type CodeSentReason,
} from "./emailCodeFlow";
import {
  ENVIRONMENT_SETUP_SIGN_IN_MESSAGE,
  ENVIRONMENT_SETUP_SIGN_IN_TITLE,
  LITE_START_SIGN_IN_MESSAGE,
  LITE_START_SIGN_IN_TITLE,
  SKIP_TO_PAIR_LABEL,
  SKIP_TO_PAIR_SUBTITLE,
} from "./onboardingGate";
import { SocialSignInButtons } from "./SocialSignInButtons";
import { createSsoCoordinator, type SocialStrategy } from "./ssoFlow";

WebBrowser.maybeCompleteAuthSession();

const modeOptions: readonly { value: AuthMode; label: string }[] = [
  { value: "signIn", label: "Sign in" },
  { value: "signUp", label: "Create account" },
];

export interface AccountSignInProps {
  reason?: "setupEnvironment" | "startLite";
  onSkipToPair?: () => void;
}

/**
 * Signing in to or creating an opensecond.ai account: Apple, Google, or GitHub SSO, a code Clerk emails (automatically
 * switching between sign-in and sign-up when needed), or a passkey when the build has them. Clerk's own screens aren't
 * used; these are the app's. Your account lets you set up your environment, list your devices, and connect this phone to
 * your Home with no pairing code.
 */
export function AccountSignIn({ reason, onSkipToPair }: AccountSignInProps = {}) {
  const { colors, spacing } = useTheme();
  const { signIn, fetchStatus: signInFetchStatus } = useSignIn();
  const { signUp, fetchStatus: signUpFetchStatus } = useSignUp();
  const { startSSOFlow } = useSSO();
  const ssoCoordinatorRef = useRef(createSsoCoordinator());
  const mountedRef = useRef(true);
  const [mode, setMode] = useState<AuthMode>("signIn");
  const [email, setEmail] = useState("");
  const [code, setCode] = useState("");
  const [sent, setSent] = useState<{ flow: AuthMode; reason: CodeSentReason; email: string } | null>(null);
  const [resent, setResent] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [activeProvider, setActiveProvider] = useState<SocialStrategy | null>(null);
  const [error, setError] = useState<string | null>(null);
  const busy = submitting || activeProvider !== null || signInFetchStatus === "fetching" || signUpFetchStatus === "fetching";
  const emailReady = isPlausibleEmail(email);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    if (Platform.OS !== "android") return;
    inBackground(WebBrowser.warmUpAsync(), "AccountSignIn: warmUpAsync");
    return () => {
      inBackground(WebBrowser.coolDownAsync(), "AccountSignIn: coolDownAsync");
    };
  }, []);

  const switchMode = (next: AuthMode) => {
    setMode(next);
    setError(null);
  };

  const startSocial = async (strategy: SocialStrategy) => {
    if (submitting || ssoCoordinatorRef.current.active !== null) return;
    setActiveProvider(strategy);
    setError(null);
    const outcome = await ssoCoordinatorRef.current.run(strategy, startSSOFlow);
    if (!mountedRef.current || outcome.kind === "busy") return;
    setActiveProvider(null);
    if (outcome.kind === "error") setError(outcome.message);
  };

  const sendCode = async () => {
    if (submitting || activeProvider !== null || !emailReady) return;
    setSubmitting(true);
    setError(null);
    setResent(false);
    try {
      const outcome = await startEmailCode({ signIn, signUp }, mode, email);
      if (!mountedRef.current) return;
      if (outcome.kind === "codeSent") {
        setSent({ flow: outcome.flow, reason: outcome.reason, email: outcome.email });
      } else if (outcome.kind === "error") {
        setError(outcome.message);
      }
    } finally {
      if (mountedRef.current) setSubmitting(false);
    }
  };

  const verify = async () => {
    if (submitting || activeProvider !== null || !sent || code.trim() === "") return;
    setSubmitting(true);
    setError(null);
    try {
      const outcome = await verifyEmailCode({ signIn, signUp }, sent.flow, code);
      if (mountedRef.current && !outcome.ok) setError(outcome.message);
    } finally {
      if (mountedRef.current) setSubmitting(false);
    }
  };

  const resend = async () => {
    if (submitting || activeProvider !== null || !sent) return;
    setSubmitting(true);
    setError(null);
    setResent(false);
    try {
      const outcome = await resendEmailCode({ signIn, signUp }, sent.flow, sent.email);
      if (!mountedRef.current) return;
      if (outcome.ok) setResent(true);
      else setError(outcome.message);
    } finally {
      if (mountedRef.current) setSubmitting(false);
    }
  };

  const passkey = async () => {
    if (submitting || activeProvider !== null) return;
    setSubmitting(true);
    setError(null);
    try {
      const outcome = await signInWithPasskey(signIn);
      if (mountedRef.current && !outcome.ok) setError(outcome.message);
    } finally {
      if (mountedRef.current) setSubmitting(false);
    }
  };

  const startOver = () => {
    inBackground(signIn.reset(), "AccountSignIn: reset signIn");
    inBackground(signUp.reset(), "AccountSignIn: reset signUp");
    setSent(null);
    setCode("");
    setResent(false);
    setError(null);
  };

  const sectionTitle = sent
    ? sent.flow === "signUp"
      ? "Verify your email"
      : "Enter your sign-in code"
    : mode === "signIn"
      ? "Sign in to your account"
      : "Create your account";

  return (
    <>
      {reason === "setupEnvironment" && sent === null ? (
        <Card accent={colors.accent}>
          <View style={[styles.bannerHeader, { gap: spacing.sm }]}>
            <Icon name="cloud-outline" size={20} color={colors.accent} weight="duotone" />
            <Text variant="headline" style={styles.bannerTitle}>
              {ENVIRONMENT_SETUP_SIGN_IN_TITLE}
            </Text>
          </View>
          <Text variant="callout">{ENVIRONMENT_SETUP_SIGN_IN_MESSAGE}</Text>
        </Card>
      ) : null}
      {reason === "startLite" && sent === null ? (
        <Card accent={colors.accent}>
          <View style={[styles.bannerHeader, { gap: spacing.sm }]}>
            <Icon name="sparkles-outline" size={20} color={colors.accent} weight="duotone" />
            <Text variant="headline" style={styles.bannerTitle}>
              {LITE_START_SIGN_IN_TITLE}
            </Text>
          </View>
          <Text variant="callout">{LITE_START_SIGN_IN_MESSAGE}</Text>
        </Card>
      ) : null}
      <Section
        title={sectionTitle}
        footer="Your account lets you start in Ember Lite, lists your devices on each phone or computer you sign in on, and connects this phone to your Home with no pairing code. A self-hosted computer without an account still pairs with a code from it."
      >
        <View key="form" style={{ padding: spacing.lg, gap: spacing.md }}>
          {sent ? (
            <>
              <Text variant="callout">{codeSentMessage(sent.reason, sent.email)}</Text>
              {resent ? (
                <Text variant="footnote" tone="secondary">
                  A new code was sent.
                </Text>
              ) : null}
              <TextField
                value={code}
                onChangeText={setCode}
                placeholder="123456"
                keyboardType="number-pad"
                autoComplete="one-time-code"
                textContentType="oneTimeCode"
                returnKeyType="go"
                onSubmitEditing={() => {
                  if (code.trim() !== "" && !busy) inBackground(verify(), "AccountSignIn: verify");
                }}
                accessibilityLabel="The code from the email"
              />
              <Button
                label={sent.flow === "signUp" ? "Create account" : "Sign in"}
                onPress={() => inBackground(verify(), "AccountSignIn: verify")}
                disabled={code.trim() === "" || busy}
                loading={busy}
                block
              />
              <Button
                label="Send a new code"
                variant="plain"
                disabled={busy}
                onPress={() => inBackground(resend(), "AccountSignIn: resend")}
              />
              <Button label="Use another email" variant="plain" disabled={busy} onPress={startOver} />
            </>
          ) : (
            <>
              <SocialSignInButtons
                activeProvider={activeProvider}
                disabled={busy}
                onSelect={(strategy) => inBackground(startSocial(strategy), "AccountSignIn: sso")}
              />
              <View style={[styles.dividerRow, { gap: spacing.sm }]}>
                <View style={[styles.dividerLine, { backgroundColor: colors.border }]} />
                <Text variant="footnote" tone="secondary">
                  or continue with email
                </Text>
                <View style={[styles.dividerLine, { backgroundColor: colors.border }]} />
              </View>
              <Segmented
                options={modeOptions}
                value={mode}
                onChange={switchMode}
                accessibilityLabel="Sign in or create account"
                disabled={busy}
              />
              <TextField
                value={email}
                onChangeText={setEmail}
                placeholder="you@example.com"
                keyboardType="email-address"
                autoCapitalize="none"
                autoCorrect={false}
                autoComplete="email"
                textContentType="emailAddress"
                returnKeyType="send"
                onSubmitEditing={() => {
                  if (emailReady && !busy) inBackground(sendCode(), "AccountSignIn: send code");
                }}
                accessibilityLabel="Your account's email"
              />
              <Button
                label={mode === "signIn" ? "Email me a code" : "Send verification code"}
                onPress={() => inBackground(sendCode(), "AccountSignIn: send code")}
                disabled={!emailReady || busy}
                loading={submitting}
                block
              />
              {accountConfig?.passkeys && mode === "signIn" ? (
                <Button
                  label="Sign in with a passkey"
                  icon="finger-print-outline"
                  variant="secondary"
                  onPress={() => inBackground(passkey(), "AccountSignIn: passkey")}
                  disabled={busy}
                  block
                />
              ) : null}
            </>
          )}
          {error ? (
            <Text variant="callout" tone="danger" accessibilityLiveRegion="polite">
              {error}
            </Text>
          ) : null}
        </View>
      </Section>
      {onSkipToPair ? (
        <Card>
          <Text variant="callout" tone="secondary">
            {SKIP_TO_PAIR_SUBTITLE}
          </Text>
          <Button label={SKIP_TO_PAIR_LABEL} icon="qr-code-outline" variant="secondary" onPress={onSkipToPair} disabled={busy} block />
        </Card>
      ) : null}
    </>
  );
}

const styles = StyleSheet.create({
  bannerHeader: { flexDirection: "row", alignItems: "center" },
  bannerTitle: { flex: 1 },
  dividerRow: { flexDirection: "row", alignItems: "center" },
  dividerLine: { flex: 1, height: StyleSheet.hairlineWidth },
});
