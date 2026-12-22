import { View } from "react-native";
import type { CloudVmSnapshot } from "@/api";
import { useTheme } from "@/theme";
import { Button, Card, Chip, Text } from "@/ui";
import { canSleepCloudVm, canWakeCloudVm, vmStatusDisplay } from "./cloudVmModel";

export interface CloudVmCardProps {
  vm: CloudVmSnapshot;
  busy?: boolean;
  onWake: (id: string) => void;
  onSleep: (id: string) => void;
  onOpenScreen: (vm: CloudVmSnapshot) => void;
}

export function CloudVmCard({ vm, busy = false, onWake, onSleep, onOpenScreen }: CloudVmCardProps) {
  const { spacing } = useTheme();
  const status = vmStatusDisplay(vm.state);

  return (
    <Card>
      <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: spacing.sm }}>
        <View style={{ flex: 1 }}>
          <Text variant="headline">{vm.hostname}</Text>
          <Text variant="caption" tone="secondary">
            {`${vm.encryptionMode.replace(/_/g, " ")} · ${vm.activeViewers === 1 ? "1 viewer" : `${vm.activeViewers} viewers`}`}
          </Text>
        </View>
        <Chip label={status.label} tone={status.tone} />
      </View>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
        {vm.zeroOpenPorts ? <Chip label="Zero open ports" tone="muted" icon="shield-checkmark-outline" /> : null}
        {vm.displayBind ? <Chip label={vm.displayBind} tone="muted" /> : null}
      </View>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.sm }}>
        {canWakeCloudVm(vm.state) ? (
          <Button label="Wake" icon="play-circle-outline" variant="secondary" disabled={busy} onPress={() => onWake(vm.id)} />
        ) : null}
        {canSleepCloudVm(vm.state) ? (
          <Button label="Sleep" icon="moon-outline" variant="secondary" disabled={busy} onPress={() => onSleep(vm.id)} />
        ) : null}
        {vm.hasDisplay ? <Button label="Live Screen" icon="desktop-outline" disabled={busy} onPress={() => onOpenScreen(vm)} /> : null}
      </View>
    </Card>
  );
}
