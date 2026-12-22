import type { RootScreenProps } from "@/navigation/types";
import { SpaceTeammatesView } from "./SpaceTeammatesView";

/** Space-native Teammates screen opened from Settings. */
export function AgentsScreen({ navigation }: RootScreenProps<"Agents">) {
  return <SpaceTeammatesView navigation={navigation} />;
}
