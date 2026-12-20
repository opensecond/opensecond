import { useNavigation } from "@react-navigation/native";
import { useCallback } from "react";
import { Linking } from "react-native";
import { opensecondLink } from "./opensecondLink";

/** Opens a link from a message: OpenSecond's own in the app, anything else in its app or the browser. */
export function useOpenLink(): (url: string) => void {
  const navigation = useNavigation();
  return useCallback(
    (url: string) => {
      const link = opensecondLink(url);
      if (link === null) {
        void Linking.openURL(url).catch(() => undefined);
        return;
      }
      if (
        link.screen === "Browser" ||
        link.screen === "Approvals" ||
        link.screen === "Diary" ||
        link.screen === "QuickNote" ||
        link.screen === "Waiting" ||
        link.screen === "Apps"
      )
        navigation.navigate(link.screen);
      else if (link.screen === "ImportTeammate") navigation.navigate("ImportTeammate", { slug: link.slug });
      else if (link.screen === "Session") navigation.navigate("Session", { id: link.id });
      else navigation.navigate(link.screen, { id: link.id });
    },
    [navigation],
  );
}
