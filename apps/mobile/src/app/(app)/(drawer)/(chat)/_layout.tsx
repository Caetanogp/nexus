import { Stack } from "expo-router";
import { DrawerCard } from "@/drawer-card";
import { DrawerStatusProvider } from "@/screen-keyboard";

/** Conversation changes are instant; the drawer supplies the navigation's movement, with the chat as a card on iOS. */
export default function ChatLayout() {
  return (
    <DrawerStatusProvider>
      <DrawerCard>
        <Stack screenOptions={{ headerShown: false, animation: "none" }} />
      </DrawerCard>
    </DrawerStatusProvider>
  );
}
