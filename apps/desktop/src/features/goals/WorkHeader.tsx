import type { ReactNode } from "react";
import { WarmTabs } from "@/design-system/warm/Warm.tsx";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import "./work.css";

export type WorkTab = "goals" | "people" | "review" | "memory";

const ROUTE_OF = {
  goals: { kind: "goals" },
  people: { kind: "people" },
  review: { kind: "report" },
  memory: { kind: "memory" },
} as const;

/**
 * Work's own header (W3): its mark and name, the Goals | People | Review | Memory tabs, and the open page's one action
 * (New goal, Add person, Search notes, Search memory) beside the Morning / Evening switch.
 */
export function WorkHeader({ active, action }: { active: WorkTab; action?: ReactNode }) {
  const store = useWorkspaceStoreApi();
  return (
    <WarmPageHeader
      testId="work-header"
      icon="target"
      title="Work"
      tabs={
        <WarmTabs<WorkTab>
          label="Work"
          testId="work-tab"
          value={active}
          options={[
            { id: "goals", label: "Goals" },
            { id: "people", label: "People" },
            { id: "review", label: "Review" },
            { id: "memory", label: "Memory" },
          ]}
          onChange={(tab) => {
            if (tab !== active) store.getState().navigate(ROUTE_OF[tab]);
          }}
        />
      }
      actions={action}
    />
  );
}
