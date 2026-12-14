/**
 * The sign-in screen's terms agreement (App Review 1.2): the person ticks a box before any sign-in button works.
 * Passive "By continuing, you agree" text is not enough for an app with AI and shared content.
 */

/** What the checkbox says. The screen draws "Customer Terms" and "Privacy Policy" as links. */
export const TERMS_AGREEMENT = "I agree to the Customer Terms and Privacy Policy. Nexus has no tolerance for objectionable content or abusive users.";

/** Whether a sign-in button is off: until the person agrees, and while another sign-in runs. */
export const signInDisabled = (agreed: boolean, running: boolean) => !agreed || running;
