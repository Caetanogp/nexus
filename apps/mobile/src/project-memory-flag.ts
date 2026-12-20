/**
 * Project memory's build switch, off by default. A build turns it on with `EXPO_PUBLIC_NEXUS_PROJECT_MEMORY=on` (Metro
 * inlines the value at bundle time). Off, no route or row of project memory shows, and nothing is read or written under
 * its `memory:` keys.
 */
export const projectMemoryOn = (value: string | undefined): boolean => value === "on";

export const PROJECT_MEMORY = projectMemoryOn(process.env.EXPO_PUBLIC_NEXUS_PROJECT_MEMORY);
