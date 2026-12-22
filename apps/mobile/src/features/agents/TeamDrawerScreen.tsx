import type { RootScreenProps } from "@/navigation/types";
import { SpaceTeammatesView } from "./SpaceTeammatesView";

/** Space-native Teammates screen opened from Home's team pill. */
export function TeamDrawerScreen({ navigation }: RootScreenProps<"TeamDrawer">) {
  return <SpaceTeammatesView navigation={navigation} />;
}
