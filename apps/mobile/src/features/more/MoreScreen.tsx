import { useAccountAuth } from "@/account/accountStatus";
import { OWNER } from "@/api";
import { accountConfig } from "@/config/account";
import { statusText } from "@/features/browser/browser";
import { useBrowserDevice } from "@/features/browser/browserDevice";
import { todayLists } from "@/features/tasks/model";
import type { TabScreenProps } from "@/navigation/types";
import { useActions } from "@/state/hooks";
import { useOpenSecondState } from "@/state/queries";
import { ListRow, Screen, Section } from "@/ui";

/**
 * The daily tools beside the home list: Today, your tasks, your diary, OpenSecond's browser and the rooms, then Settings (where devices, connections,
 * agents and approvals, and what your ember knows about you live) and the opensecond.ai account in builds that have it.
 */
export function MoreScreen({ navigation }: TabScreenProps<"More">) {
  const accountAuth = useAccountAuth();
  const state = useOpenSecondState();
  const gone = useActions((s) => s.gone);
  // What the Today page lists, each list counted under its own name.
  const lists = todayLists(state.data, gone);
  const todayLine =
    lists.decide.length + lists.ranked.length === 0
      ? "What to decide today, then OpenSecond's ranked list"
      : `${lists.decide.length} to decide today · ${lists.ranked.length} ranked`;
  const device = useBrowserDevice();
  const browser = state.data?.browser;
  // Handed to you, it says so as the browser page does (asked to take over, you're driving, your other device).
  const browserLine =
    browser?.control === OWNER
      ? statusText(browser, device)
      : browser?.driver != null
        ? "OpenSecond is using it now"
        : "Watch it, or take it over";
  return (
    <Screen scroll>
      <Section>
        <ListRow
          key="today"
          icon="today-outline"
          iconWeight="duotone"
          title="Today"
          subtitle={todayLine}
          onPress={() => navigation.navigate("Today")}
        />
        <ListRow
          key="tasks"
          icon="checkbox-outline"
          iconWeight="duotone"
          title="Tasks"
          subtitle="Your projects and their tasks"
          onPress={() => navigation.navigate("TaskList")}
        />
        <ListRow
          key="diary"
          icon="book-outline"
          iconWeight="duotone"
          title="Diary"
          subtitle="Your quick notes by day, and a few lines from Ember each evening"
          onPress={() => navigation.navigate("Diary")}
        />
      </Section>
      <Section>
        <ListRow
          key="browser"
          icon="globe-outline"
          iconWeight="duotone"
          title="OpenSecond's browser"
          subtitle={browserLine}
          onPress={() => navigation.navigate("Browser")}
        />
        <ListRow
          key="apps"
          icon="grid-outline"
          iconWeight="duotone"
          title="Apps"
          subtitle="Every app account, by Space or by app, and what stays on your computer"
          onPress={() => navigation.navigate("Apps")}
        />
        <ListRow
          key="rooms"
          icon="albums-outline"
          iconWeight="duotone"
          title="Channels"
          subtitle="Your channels, threads and agents"
          onPress={() => navigation.navigate("Rooms")}
        />
      </Section>
      <Section>
        <ListRow
          key="settings"
          icon="settings-outline"
          iconWeight="duotone"
          title="Settings"
          subtitle="Devices, connections, agents & approvals, memory, and the rest"
          onPress={() => navigation.navigate("Settings")}
        />
        {accountConfig ? (
          <ListRow
            key="account"
            icon="person-circle-outline"
            iconWeight="duotone"
            title="Account"
            subtitle={
              accountAuth.isSignedIn
                ? "Your opensecond.ai account and the devices it finds"
                : "Sign in to start with Ember Lite or find your devices"
            }
            onPress={() => navigation.navigate("Account")}
          />
        ) : null}
      </Section>
    </Screen>
  );
}
