import { Linking } from "react-native";
import type { Compatibility } from "@/api";
import { OPENSECOND_DOWNLOAD_URL } from "@/config";
import { Banner } from "@/features/chat/Banners";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { Button } from "@/ui";

/**
 * Said on Home only when this app and your server no longer work together: which of the two to update. Nothing is
 * blocked, and being merely older or newer says nothing.
 */
export function UpdateNotice({ compatibility }: { compatibility: Compatibility }) {
  const { colors } = useTheme();
  if (compatibility === "ok") return null;
  if (compatibility === "client_too_old") {
    return (
      <Banner
        icon="refresh"
        color={colors.needsYou}
        title="Update required"
        detail="Your server needs a newer version of this app. Update it where you installed it; some things may not work until then."
      />
    );
  }
  return (
    <Banner
      icon="refresh"
      color={colors.needsYou}
      title="Update required"
      detail="This app needs a newer OpenSecond on your computer. Some things may not work until you update it there."
      action={
        <Button
          label="Download"
          variant="plain"
          onPress={() => inBackground(Linking.openURL(OPENSECOND_DOWNLOAD_URL), "UpdateNotice: download")}
        />
      }
    />
  );
}
