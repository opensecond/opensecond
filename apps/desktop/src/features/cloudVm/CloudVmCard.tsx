import type { CloudVmSnapshot, CloudVmState } from "@/api/types.ts";
import { Badge, Button, Card, CardBody, Icon } from "@/design-system/index.ts";

export interface CloudVmCardProps {
  vm: CloudVmSnapshot;
  busy?: boolean;
  onWake: (id: string) => void;
  onSleep: (id: string, mode: "display" | "hibernate") => void;
  onOpenScreen: (vm: CloudVmSnapshot) => void;
}

function stateBadge(state: CloudVmState): { label: string; tone: "success" | "warn" | "neutral" | "danger" } {
  switch (state) {
    case "running":
      return { label: "Running", tone: "success" };
    case "display_asleep":
      return { label: "Idle", tone: "warn" };
    case "hibernating":
    case "hibernated":
      return { label: "Sleeping", tone: "neutral" };
    case "waking":
    case "provisioning":
      return { label: "Waking", tone: "warn" };
    case "stopping":
    case "destroyed":
      return { label: "Stopped", tone: "danger" };
  }
}

export function CloudVmCard({ vm, busy = false, onWake, onSleep, onOpenScreen }: CloudVmCardProps) {
  const badge = stateBadge(vm.state);
  const canWake = vm.state === "display_asleep" || vm.state === "hibernated" || vm.state === "hibernating";
  const canSleep = vm.state === "running" || vm.state === "display_asleep";

  return (
    <Card data-testid={`cloud-vm-card-${vm.id}`} className="border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]">
      <CardBody className="flex flex-wrap items-center justify-between gap-3 py-3">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <span className="font-mono text-list font-medium text-[var(--eh-text)]">{vm.hostname}</span>
            <Badge data-testid={`cloud-vm-state-${vm.id}`} tone={badge.tone} dot>
              {badge.label}
            </Badge>
            {vm.zeroOpenPorts && (
              <Badge tone="neutral">
                <span className="inline-flex items-center gap-1">
                  <Icon name="shield-check" className="h-3 w-3" />
                  <span>Zero open ports</span>
                </span>
              </Badge>
            )}
          </div>
          <div className="mt-1 flex flex-wrap items-center gap-2 text-caption text-[var(--eh-text-muted)]">
            <span>{vm.encryptionMode.replace(/_/g, " ")}</span>
            <span>·</span>
            <span>{vm.activeViewers === 1 ? "1 viewer" : `${vm.activeViewers} viewers`}</span>
            {vm.hasDisplay && vm.displayBind && (
              <>
                <span>·</span>
                <span className="font-mono">{vm.displayBind}</span>
              </>
            )}
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {canWake && (
            <Button
              size="sm"
              variant="secondary"
              data-testid={`cloud-vm-wake-${vm.id}`}
              disabled={busy}
              iconLeft={<Icon name="play" className="h-3.5 w-3.5" />}
              onClick={() => onWake(vm.id)}
            >
              Wake
            </Button>
          )}
          {canSleep && (
            <Button
              size="sm"
              variant="secondary"
              data-testid={`cloud-vm-sleep-${vm.id}`}
              disabled={busy}
              iconLeft={<Icon name="moon" className="h-3.5 w-3.5" />}
              onClick={() => onSleep(vm.id, "hibernate")}
            >
              Sleep
            </Button>
          )}
          {vm.hasDisplay && (
            <Button
              size="sm"
              variant="primary"
              data-testid={`cloud-vm-screen-${vm.id}`}
              disabled={busy}
              iconLeft={<Icon name="monitor" className="h-3.5 w-3.5" />}
              onClick={() => onOpenScreen(vm)}
            >
              Live Screen
            </Button>
          )}
        </div>
      </CardBody>
    </Card>
  );
}
