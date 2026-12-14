import { Redirect, router, useLocalSearchParams } from "expo-router";
import { useEffect, useState } from "react";
import { ActivityIndicator, Text } from "react-native";
import { connect, useAuth } from "@/auth";
import { keySignIn } from "@/debug-key-sign-in";
import { LargeTitle, Page, Section } from "@/list";
import { text, useTheme } from "@/theme";

/**
 * Debug builds only, for automated tests: `nexus://dev/key-sign-in?gateway=http://127.0.0.1:8080&key=<API key>` signs
 * in to a local test Gateway with a pre-issued API key, with no sign-in sheet. A production bundle has no `dev/` route.
 */
export default function KeySignIn() {
  const { gateway, key } = useLocalSearchParams<{ gateway?: string; key?: string }>();
  const { keepTestSignIn } = useAuth();
  const theme = useTheme();
  const [error, setError] = useState<string>();
  useEffect(() => {
    if (!keepTestSignIn) return;
    let active = true;
    setError(undefined);
    keySignIn({ gateway, key }, (base, apiKey) => connect(base, apiKey).me())
      .then(keepTestSignIn)
      .then(
        () => active && router.replace("/session/new"),
        (reason: unknown) => active && setError(reason instanceof Error ? reason.message : "The sign-in failed."),
      );
    return () => { active = false; };
  }, [gateway, key, keepTestSignIn]);
  if (!__DEV__ || !keepTestSignIn) return <Redirect href="/sign-in" />;
  return (
    <Page>
      <LargeTitle>Test sign-in</LargeTitle>
      <Section title="API key">
        <Text testID="key-sign-in-status" style={[text.body, { color: theme.foreground }]}>{error ?? "Signing in to the test Gateway…"}</Text>
        {error ? null : <ActivityIndicator color={theme.primary} />}
      </Section>
    </Page>
  );
}
